//! Test-only stdin bridge. Preserve the original Vitest inputs, TypeScript
//! compiler, fake trackers and assertion code while invoking native functions.
use opentp::{
    checks::plugins::Plugins,
    cli::{self, Options},
    diagnostics::Log,
    generators::plugin_event,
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

fn fixture(input: &Value) -> Result<Value, String> {
    let path = std::path::Path::new(text(&input["root"]));
    let doc = Document {
        value: input["config"].clone(),
        root: None,
        merges: vec![],
    };
    let mut plugins = Plugins::default();
    for dir in strings(&input["rules"]) {
        plugins.load("validate", std::path::Path::new(dir))?
    }
    let mut plan = Plan::from_documents(path, doc, input["settings"].clone(), None, None, plugins);
    let log = Log::new("fatal", false)?;
    plan.load(log)?;
    for (ev, over) in plan.events.iter_mut().zip(array(&input["events"])) {
        ev.doc["event"]["ignore"] = over["ignore"].clone()
    }
    let validator = Validator::new(&plan, &[], false);
    match text(&input["op"]) {
        "loadEvents" => {
            let events = plan.events.iter().map(plugin_event).collect::<Vec<_>>();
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
            return Ok(json!(opentp::migrate::migrate(
                std::path::Path::new(text(&input["root"])),
                input["cliConfig"].as_str().map(std::path::Path::new),
                match text(&input["mode"]) {
                    "check" => opentp::migrate::Mode::Check,
                    "dry-run" => opentp::migrate::Mode::DryRun,
                    _ => opentp::migrate::Mode::Write,
                }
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
        Default::default(),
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
    opentp::mcp::Store::new(&options, Default::default())
}
fn mcp(input: &Value, store: &mut opentp::mcp::Store) -> Result<Value, String> {
    use opentp::{mcp::Groups, validation::draft};
    let snap = store.current()?;
    let p = &snap.plan;
    if input["op"] == "current" {
        return Ok(json!({
            "root":p.root,"keyChecks":p.pinned.is_none(),"keygen":p.keygen(),"eventsRoot":draft::prefix(p),
            "events":p.events.iter().map(plugin_event).collect::<Vec<_>>(),
            "generation":snap.generation,
            "cli":{"config":p.settings,"application":{"planPlugins":p.plan_plugins,"planWebhooks":p.plan_webhooks}}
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
