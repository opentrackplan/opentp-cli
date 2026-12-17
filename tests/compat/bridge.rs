//! Test-only stdin bridge. Preserve the original Vitest inputs, TypeScript
//! compiler, fake trackers and assertion code while invoking native functions.
use opentp::{
    cli::{self, Options},
    diagnostics::Issue,
    diagnostics::Log,
    import,
    model::strings,
    validation::Validator,
};
use opentp::{
    config::plan::Plan,
    generators::{BUILTINS, Context, typescript},
    model::{Event, array, text},
    parser::Document,
    resolver::bases,
};
use serde_json::{Value, json};
use std::io;

fn reference_event(event: &Event) -> Value {
    let mut v = json!({});
    {
        v["filePath"] = json!(event.file);
        v["relativePath"] = json!(event.path);
        if let Some(ver) = event.doc.get("opentp") {
            v["opentp"] = ver.clone()
        }
    }
    if let Some(key) = event.raw().get("key") {
        v["key"] = key.clone()
    }
    {
        v["expectedKey"] = json!(event.expected);
        if let Some(e) = &event.key_error {
            v["keygenError"] = json!(e)
        }
    }
    v["taxonomy"] = event.taxonomy.clone();
    if let Some(l) = event.raw().get("lifecycle") {
        v["lifecycle"] = l.clone()
    }
    {
        if let Some(a) = event.raw().get("aliases") {
            v["aliases"] = a.clone()
        }
        v["ignore"] = json!(event.ignore());
    }
    if let Some(p) = event.raw().get("payload") {
        v["payload"] = p.clone()
    }
    {
        let issues = |list: &[Issue]| {
            Value::Array(
                list.iter()
                    .map(|e| json!({"path":e.path,"message":e.message}))
                    .collect(),
            )
        };
        v["fileIssues"] = issues(&event.walk.issues);
        v["schemaIssues"] = issues(&event.structure);
        v["checkRefs"] = json!(event.walk.checks);
        v["dictRefs"] = json!(event.walk.dicts);
    }
    v
}

fn fixture(input: &Value) -> Result<Value, String> {
    let path = std::path::Path::new(text(&input["root"]));
    let doc = Document {
        value: input["config"].clone(),
        root: None,
        merges: vec![],
    };
    let mut plan = Plan::from_documents(path, doc, input["settings"].clone(), None, None);
    let log = Log::new("fatal", false)?;
    plan.load(log)?;
    for (ev, over) in plan.events.iter_mut().zip(array(&input["events"])) {
        ev.doc["event"]["ignore"] = over["ignore"].clone()
    }
    let validator = Validator::new(&plan, &[], false);
    match text(&input["op"]) {
        "loadEvents" => {
            let events = plan.events.iter().map(reference_event).collect::<Vec<_>>();
            let issues = plan
                .event_errors
                .iter()
                .map(|e| json!({"file":e.event,"path":e.path,"message":e.message}))
                .collect::<Vec<_>>();
            Ok(json!({"events":events,"issues":issues}))
        }
        "validateEvents" => Ok(json!(validator.validate(&plan.events))),
        _ => {
            let results = validator.all();
            let (errors, warnings): (Vec<_>, Vec<_>) = results.iter().partition(|e| e.is_error());
            Ok(json!({"eventCount":plan.events.len(),"errors":errors,"warnings":warnings}))
        }
    }
}

fn call(input: Value) -> Result<Value, String> {
    let name = text(&input["name"]);
    use opentp::search;
    match text(&input["op"]) {
        "context" => {
            let options = Options::from_env(strings(&input["args"]).map(str::to_owned).collect())?;
            let mut plan = cli::open(&options, Log::new("fatal", false)?)?;
            plan.events
                .sort_by(|a, b| a.path.encode_utf16().cmp(b.path.encode_utf16()));
            let tracker = opentp::config::tracker::resolve(
                &plan.settings["tracker"],
                &plan.config,
                &plan.tracker_origin,
            );
            let events = plan.events.iter().map(reference_event).collect::<Vec<_>>();
            let effective = plan
                .events
                .iter()
                .map(|event| opentp::generators::payload(&plan, event))
                .collect::<Vec<_>>();
            let settings = plan.settings_path.as_ref().map(|_| &plan.settings);
            return Ok(json!([{
                "cliConfig": settings, "tracker": tracker.binding, "events": events,
                "dictionaries": plan.dicts.iter().collect::<Vec<_>>(), "config": plan.config,
                "options": {}
            }, effective]));
        }
        "yaml" => {
            return Ok(Value::String(opentp::parser::yaml::stringify(
                &input["value"],
            )));
        }
        "parse" => return Ok(opentp::parser::parse(text(&input["source"]))?.value),
        "index" | "tool" => return mcp(&input, &mut store(&input)),
        "normalizeText" => return Ok(json!(search::normalize(name))),
        "words" => return Ok(json!(search::words(name))),
        "trigrams" => return Ok(json!(search::trigrams(name))),
        "eventDocument" => {
            let e = &input["event"];
            return Ok(json!(search::document(
                text(&e["key"]),
                &e["taxonomy"],
                &e["payload"]
            )));
        }
        "search" => {
            return Ok(json!(
                search::TrigramIndex::new(strings(&input["documents"]))
                    .search(name, input["limit"].as_u64().unwrap() as usize)
            ));
        }
        "cliRange" => {
            return Ok(json!(opentp::migrate::cli_range(
                input["version"].as_str().unwrap_or(opentp::VERSION)
            )));
        }
        "migrate" => {
            return Ok(json!(opentp::migrate::migrate_reviewed(
                std::path::Path::new(text(&input["root"])),
                input["cliConfig"].as_str().map(std::path::Path::new),
                match text(&input["mode"]) {
                    "check" => opentp::migrate::Mode::Check,
                    "dry-run" => opentp::migrate::Mode::DryRun,
                    _ => opentp::migrate::Mode::Write,
                },
                input["acceptRequiredValues"] == true
            )));
        }
        "loadEvents" | "validateEvents" | "fixture" => return fixture(&input),
        "splitDocuments" => return Ok(json!(import::split(text(&input["source"])))),
        "planImport" => {
            let options = Options {
                command: cli::Command::Import,
                root: text(&input["root"]).into(),
                ..Default::default()
            };
            let plan = cli::open(&options, Log::new("fatal", false)?)?;
            return Ok(json!(import::propose(
                &plan,
                text(&input["source"]),
                input["force"] == true,
                &[]
            )?));
        }
        "registry" => return Ok(json!(BUILTINS)),
        "exportName" => return Ok(json!(typescript::export_name(name))),
        "propertyKey" => {
            return Ok(json!(typescript::property_key(
                name,
                input["literal"] == true
            )));
        }
        "generate" => (),
        op => return Err(format!("Unknown test operation {op}")),
    }
    let ctx = &input["context"];
    let config = Document {
        value: ctx["config"].clone(),
        root: None,
        merges: vec![],
    };
    let mut plan = Plan::from_documents(
        std::path::Path::new("."),
        config,
        ctx["cliConfig"].clone(),
        None,
        None,
    );
    plan.dicts = serde_json::from_value(ctx["dictionaries"].clone()).map_err(|e| e.to_string())?;
    plan.bases = bases(&plan.config, &plan.dicts);
    for e in array(&ctx["events"]) {
        plan.events.push(Event {
            path: text(&e["relativePath"]).into(),
            file: text(&e["filePath"]).into(),
            key: text(&e["key"]).into(),
            expected: None,
            key_error: None,
            doc: json!({"event":e,"opentp":e["opentp"]}),
            taxonomy: e["taxonomy"].clone(),
            structure: vec![],
            walk: Default::default(),
            resolved: Default::default(),
        })
    }
    let events: Vec<_> = plan.events.iter().collect();
    let context = Context {
        plan: &plan,
        events: &events,
        tracker: &ctx["tracker"],
        options: &ctx["options"],
    };
    context.generate(name).map(|result| json!(result))
}
fn main() {
    if std::env::args().nth(1).as_deref() == Some("--server") {
        use opentp::mcp::{Groups, Server};
        let args = std::env::args().collect::<Vec<_>>();
        let conn = store(&json!({"root":args[2]}));
        let groups = if args.len() > 3 {
            Groups::new(args[3..].iter().map(String::as_str))
        } else {
            Groups::all()
        };
        Server::new(conn, groups)
            .serve(
                io::stdin().lock(),
                io::stdout().lock(),
                Log::new("fatal", false).unwrap(),
            )
            .unwrap();
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--snapshots") {
        return snapshots();
    }
    let input = serde_json::from_reader(io::stdin().lock()).unwrap();
    let output = match call(input) {
        Ok(value) => json!({"result":value}),
        Err(error) => json!({"error":error}),
    };
    serde_json::to_writer(io::stdout().lock(), &output).unwrap();
}
fn store(input: &Value) -> opentp::mcp::Store {
    let options = Options {
        command: cli::Command::Mcp,
        root: text(&input["root"]).into(),
        cli_config: input["cliConfigPath"].as_str().map(Into::into),
        fail_on: strings(&input["failOn"]).map(str::to_owned).collect(),
        ..Default::default()
    };
    opentp::mcp::Store::new(&options)
}
fn mcp(input: &Value, store: &mut opentp::mcp::Store) -> Result<Value, String> {
    use opentp::{mcp::Groups, validation::draft};
    let snap = store.current()?;
    let p = &snap.plan;
    if input["op"] == "current" {
        return Ok(json!({
            "root":p.root,"keyChecks":p.pinned.is_none(),"keygen":p.keygen(),"eventsRoot":draft::prefix(p),
            "events":p.events.iter().map(reference_event).collect::<Vec<_>>(),
            "generation":snap.generation,
            "cli":{"config":p.settings,"application":{"planPlugins":[],"planWebhooks":p.plan_webhooks}}
        }));
    }
    if input["op"] == "index" {
        assert!(std::ptr::eq(snap.overlap(), snap.overlap()));
        return Ok(json!(snap.generation));
    }
    let groups = if input["groups"].is_array() {
        Groups::new(strings(&input["groups"]))
    } else {
        Groups::all()
    };
    snap.call(groups, text(&input["name"]), &input["args"])
}
fn snapshots() {
    use std::io::{BufRead, Write};
    let mut session = None;
    let mut stdout = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let input: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let reply = match mcp(&input, session.get_or_insert_with(|| store(&input))) {
            Ok(v) => json!({"result":v}),
            Err(e) => json!({"error":e}),
        };
        writeln!(stdout, "{reply}").unwrap();
        stdout.flush().unwrap();
    }
}
