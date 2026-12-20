use opentp::{
    cli::{Command, Options},
    diagnostics::Log,
    mcp::{Groups, MAX_BYTES, Server, Store},
};
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};

const EVENT: &str = "events/auth/2/false/login_button_click.yaml";
const KEY: &str = "auth::login_button_click::click::login_button::p2::internal-false";

fn copy(source: &Path, out: &Path) {
    fs::create_dir_all(out).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let p = entry.unwrap().path();
        let dest = out.join(p.file_name().unwrap());
        if p.is_dir() {
            copy(&p, &dest)
        } else {
            fs::copy(&p, &dest).unwrap();
        }
    }
}

fn plan() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy(Path::new("tests/data/coverage-valid"), dir.path());
    dir
}

fn start(root: &Path) -> Result<(Store, Groups), String> {
    let options = Options {
        command: Command::Mcp,
        root: root.into(),
        ..Default::default()
    };
    Store::start(&options, Log::new("fatal", false).unwrap())
}

#[cfg(target_os = "macos")]
#[test]
fn macos_not_connected_is_a_clean_exit_only_on_stdout() {
    use std::{
        io::Write,
        os::{fd::OwnedFd, unix::net::UnixListener},
        process::{Command, Stdio},
    };

    // A listener has no connected peer. macOS returns ENOTCONN reliably here,
    // unlike the race between a client's disconnect and the next reply.
    let dir = tempfile::tempdir().unwrap();
    let socket = UnixListener::bind(dir.path().join("mcp")).unwrap();
    socket.set_nonblocking(true).unwrap();
    let fd = || OwnedFd::from(socket.try_clone().unwrap());
    let error = fs::File::from(fd()).write_all(b"probe").unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::ENOTCONN));

    let run = |input: Stdio| {
        Command::new(env!("CARGO_BIN_EXE_opentp"))
            .args(["mcp", "--root", "tests/data/coverage-valid"])
            .env_clear()
            .env("OPENTP_LOG_LEVEL", "error")
            .stdin(input)
            .stdout(fd())
            .output()
            .unwrap()
    };
    let request = dir.path().join("request");
    fs::write(
        &request,
        b"{\"jsonrpc\":\"2.0\",\"method\":\"ping\",\"id\":1}\n",
    )
    .unwrap();
    let result = run(fs::File::open(request).unwrap().into());
    assert_eq!(result.status.code(), Some(0), "{result:?}");
    assert!(result.stderr.is_empty(), "{result:?}");

    // Keep stdout a socket too. An input failure must never hit the write guard.
    let result = run(fd().into());
    assert_eq!(result.status.code(), Some(2), "{result:?}");
    assert!(
        String::from_utf8_lossy(&result.stderr).contains(&format!("os error {}", libc::ENOTCONN))
    );
}

#[test]
fn refresh_all_indexes_on_size_time_creation_and_deletion() {
    let dir = plan();
    let root = dir.path();
    let (mut store, _) = start(root).unwrap();
    let event = root.join(EVENT);
    let snap = store.current().unwrap();
    let generation = snap.generation;
    assert!(std::ptr::eq(snap.search(), snap.search()));
    assert!(std::ptr::eq(snap.overlap(), snap.overlap()));
    assert!(std::ptr::eq(snap.validation(), snap.validation()));
    assert!(snap.validation().is_empty());
    assert!(snap.by_key(KEY).is_some());
    assert_eq!(store.current().unwrap().generation, generation);

    // Windows requires write access to change the timestamp. Close the handle
    // before inspecting the timestamp or asking the store to rescan the plan.
    let set_time = |time| {
        fs::OpenOptions::new()
            .write(true)
            .open(&event)
            .unwrap()
            .set_modified(time)
            .unwrap();
        assert_eq!(fs::metadata(&event).unwrap().modified().unwrap(), time);
    };
    let before = fs::metadata(&event).unwrap();
    let time = before.modified().unwrap() + Duration::from_secs(10);
    set_time(time);
    assert_eq!(fs::metadata(&event).unwrap().len(), before.len());
    assert_eq!(store.current().unwrap().generation, generation + 1);

    // Keep the new timestamp constant and change only the size.
    let source = fs::read_to_string(&event).unwrap();
    let updated = source.replace(KEY, "zzqwxunique");
    assert_ne!(source.len(), updated.len());
    fs::write(&event, &updated).unwrap();
    set_time(time);
    let snap = store.current().unwrap();
    assert_eq!(snap.generation, generation + 2);
    assert!(snap.by_key(KEY).is_none());
    assert!(snap.by_key("zzqwxunique").is_some());
    assert_eq!(snap.search().search("zzqwx", 5).len(), 1);
    assert!(snap.validation().iter().any(|e| e.is_error()));
    let duplicate = event.with_file_name("aaa.yaml");
    fs::write(&duplicate, &updated).unwrap();
    let snap = store.current().unwrap();
    assert_eq!(snap.plan.events.len(), 5);
    assert!(
        snap.by_key("zzqwxunique")
            .unwrap()
            .path
            .ends_with("/aaa.yaml")
    );
    fs::remove_file(duplicate).unwrap();
    fs::write(&event, source).unwrap();
    let snap = store.current().unwrap();
    assert!(snap.search().search("zzqwx", 5).is_empty());
    assert!(snap.validation().is_empty());
    assert_eq!(snap.plan.events.len(), 4);
    fs::rename(root.join("events"), root.join("moved")).unwrap();
    assert!(!store.current().unwrap().plan.event_errors.is_empty());
    fs::create_dir(root.join("events")).unwrap();
    assert!(store.current().unwrap().plan.event_errors.is_empty());
}

#[test]
fn validate_plan_distinguishes_unmatched_paths_from_load_errors() {
    let dir = plan();
    let (mut store, groups) = start(dir.path()).unwrap();
    let file = dir.path().join("events/misplaced.yml");
    let args = json!({"files": ["events/misplaced.yml"]});
    let validate = |store: &mut Store| {
        store
            .current()
            .unwrap()
            .call(groups, "validate_plan", &args)
            .unwrap()
    };
    assert_eq!(validate(&mut store)["warningCount"], 0);
    fs::write(&file, "[").unwrap();
    let result = validate(&mut store);
    assert_eq!(result["valid"], true);
    assert_eq!(result["eventCount"], 4);
    assert_eq!(result["errorCount"], 0);
    assert_eq!(result["warningCount"], 1);
    assert_eq!(result["warnings"][0]["file"], "misplaced.yml");
    assert_eq!(result["warnings"][0]["rule"], "unmatchedEventPath");
    assert_eq!(result["files"][0]["status"], "not-loaded");
    assert_eq!(result["filesValid"], false);
    fs::remove_file(file).unwrap();
    assert_eq!(validate(&mut store)["warningCount"], 0);
}

#[test]
fn invalidation_never_serves_a_stale_success() {
    let dir = plan();
    let root = dir.path();
    let config = root.join("opentp.yaml");
    let settings = root.join("opentp.cli.yaml");
    let original = fs::read(&config).unwrap();
    let options = fs::read(&settings).unwrap();
    fs::write(&config, "broken: [").unwrap();
    let (mut store, _) = start(root).unwrap();
    assert!(store.current().is_err());
    fs::write(&config, &original).unwrap();
    let first = store.current().unwrap().generation;
    fs::write(&settings, "opentp: 2026-09\nunknown: true\n").unwrap();
    assert!(store.current().is_err());
    assert!(start(root).is_err());
    fs::write(&settings, options).unwrap();
    assert!(store.current().unwrap().generation > first);
    fs::remove_file(&config).unwrap();
    assert!(store.current().is_err());
    assert!(start(root).is_err());
    fs::write(&config, original).unwrap();
    assert_eq!(store.current().unwrap().plan.events.len(), 4);
}

#[test]
fn bounded_responses_and_transport_recovery() {
    let dir = plan();
    let root = dir.path();
    // Exercise the response size boundary with a valid resolved plan.
    // The usual fixture limits taxonomy.action to 100 characters.
    let plan = root.join("opentp.yaml");
    let source = fs::read_to_string(&plan).unwrap();
    fs::write(plan, source.replace("maxLength: 100", "maxLength: 1000000")).unwrap();
    let event = root.join(EVENT);
    let s = fs::read_to_string(&event).unwrap();
    fs::write(
        event,
        s.replace("User clicks the login button", &"🐾".repeat(MAX_BYTES / 4)),
    )
    .unwrap();
    let (store, groups) = start(root).unwrap();
    let mut server = Server::new(store, groups);
    let mut input =
        b"bad json\n\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n".to_vec();
    for (i, (method, args)) in [
        (
            "tools/call",
            json!({"name":"get_event","arguments":{"key":KEY}}),
        ),
        (
            "resources/read",
            json!({"uri":format!("opentp://events/{KEY}")}),
        ),
        (
            "tools/call",
            json!({"name":"generate","arguments":{"generator":"json"}}),
        ),
        (
            "server/discover",
            json!({"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}),
        ),
        ("ping", json!({})),
    ]
    .into_iter()
    .enumerate()
    {
        serde_json::to_writer(
            &mut input,
            &json!({"jsonrpc":"2.0","id":i,"method":method,"params":args}),
        )
        .unwrap();
        input.extend_from_slice(b"\r\n");
    }
    let mut output = vec![];
    server
        .serve(
            input.as_slice(),
            &mut output,
            Log::new("fatal", false).unwrap(),
        )
        .unwrap();
    let lines = String::from_utf8(output).unwrap();
    let replies = lines
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(replies.len(), 5);
    assert!(lines.len() < 8192);
    for (i, r) in replies.iter().enumerate() {
        assert_eq!(r["id"], i);
        if i < 3 {
            assert!(r.to_string().contains("256 KB"), "{r}")
        }
    }
    assert_eq!(replies[0]["result"]["isError"], true);
    assert_eq!(replies[1]["error"]["code"], -32603);
    assert_eq!(replies[2]["result"]["isError"], true);
    assert_eq!(replies[3]["error"]["code"], -32602);
    assert_eq!(replies[4]["result"], json!({}));
}

#[test]
fn discovery_and_execution_obey_the_same_tool_groups() {
    let dir = plan();
    let (mut store, _) = start(dir.path()).unwrap();
    let snap = store.current().unwrap();
    let full = Groups::all().tools();
    assert_eq!(full.len(), 10);
    for (group, enabled) in [
        (
            "describe",
            &[
                "describe_plan",
                "get_event",
                "get_dictionary",
                "list_dictionaries",
                "suggest_event",
            ][..],
        ),
        ("search", &["search_events"][..]),
        (
            "validate",
            &["validate_plan", "validate_event_draft", "preview_import"][..],
        ),
        ("generate", &["generate"][..]),
    ] {
        let groups = Groups::new([group]);
        let tools = groups.tools();
        assert_eq!(tools.len(), enabled.len());
        assert_eq!(
            groups.capabilities().get("resources").is_some(),
            group == "describe"
        );
        for tool in &full {
            let name = tool["name"].as_str().unwrap();
            assert_eq!(tool["annotations"]["readOnlyHint"], true);
            assert_eq!(
                tools.iter().any(|t| t["name"] == name),
                enabled.contains(&name)
            );
            if !enabled.contains(&name) {
                assert!(
                    snap.call(groups, name, &json!({}))
                        .unwrap_err()
                        .contains("not found")
                );
            }
        }
        if group != "describe" {
            assert!(!groups.instructions().contains("get_event"));
        }
    }
}

#[test]
fn search_handles_unicode_ties_limits_and_large_enums() {
    use opentp::search::{TrigramIndex, document, normalize, trigrams, words};
    assert_eq!(normalize("ÉCOLE"), "ecole");
    assert_eq!(
        words("ÉCOLE::home-page 7 11 x"),
        ["ecole", "home", "page", "11"]
    );
    assert_eq!(trigrams("ab cd"), ["_ab", "ab_", "_cd", "cd_"]);
    let doc = document(
        "checkout::pay",
        &json!({"label":["Résumé","mobile"],"private":null}),
        &json!({"web":{"current":"v2","v2":{"schema":{
            "plan":{"name":"level","title":"Plan","enum":["trial","paid"]},
            "transaction":{"enum":["omit",1,2,3,4,5,6,7,8,9,10]},
            "flags":{"value":[false,0,"new"]}
        }}}}),
    );
    for part in [
        "checkout::pay",
        "Résumé",
        "mobile",
        "level",
        "trial",
        "paid",
        "transaction",
        "false",
        "0",
        "new",
    ] {
        assert!(doc.lines().any(|s| s == part), "{part} missing");
    }
    assert!(!doc.contains("omit"));
    let index = TrigramIndex::new([doc.as_str(), "Résumé", "Résumé", "other"]);
    for q in ["x", "---", "unrelatedword"] {
        assert!(index.search(q, 4).is_empty(), "{q}");
    }
    let top = index.search("resume", 2);
    assert_eq!(top.iter().map(|h| h.index).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(top[0].score, top[1].score);
    assert_eq!(index.search("resume resume", 1)[0].score, top[0].score);
    assert!(TrigramIndex::new(["", "a"]).search("go", 1).is_empty());
}

#[test]
fn mcp_exports_resolve_selected_keys_and_never_write_files() {
    let dir = plan();
    let (mut store, groups) = start(dir.path()).unwrap();
    let snap = store.current().unwrap();
    let call = |name, args| snap.call(groups, name, &args);
    let summary = call("describe_plan", json!({})).unwrap();
    assert_eq!(summary["counts"]["events"], 4);
    assert_eq!(summary["key"]["keygen"], true);
    let mut exported = vec![];
    for format in ["json", "yaml"] {
        let args = json!({"generator":format,"keys":[KEY]});
        let result = call("generate", args).unwrap();
        assert_eq!(result["eventCount"], 1);
        let text = result["output"].as_str().unwrap();
        assert_eq!(result["bytes"], text.len());
        let doc = opentp::parser::parse(text).unwrap().value;
        assert_eq!(doc["events"][0]["key"], KEY);
        assert_eq!(doc["events"][0]["taxonomy"]["priority_level"], 2);
        assert_eq!(doc["events"][0]["taxonomy"]["is_internal"], false);
        exported.push(doc);
    }
    assert_eq!(exported[0], exported[1]);
    for args in [
        json!({"generator":"json","keys":["missing"]}),
        json!({"run":99}),
        json!({}),
    ] {
        assert!(call("generate", args).is_err());
    }
    assert!(!dir.path().join("build").exists());
    let source = fs::read_to_string(dir.path().join(EVENT)).unwrap();
    let valid = call("validate_event_draft", json!({"path":EVENT,"yaml":source})).unwrap();
    assert_eq!(valid["valid"], true);
    assert_eq!(valid["expectedKey"], KEY);
    for path in ["../outside.yaml", "events/wrong.yaml"] {
        let result = call("validate_event_draft", json!({"path":path,"yaml":source}));
        assert!(result.is_err() || result.unwrap()["valid"] == false);
    }
    assert_eq!(fs::read_to_string(dir.path().join(EVENT)).unwrap(), source);
}

#[test]
fn configured_client_runs_apply_local_options_and_never_write_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy(Path::new("tests/clients/plan"), root);
    let config = root.join("opentp.cli.yaml");
    let original = fs::read_to_string(&config).unwrap();
    let source = original.replace(
        "generator: kotlin,",
        "generator: kotlin, package: test.tools, events: {area: auth},",
    );
    fs::write(&config, &source).unwrap();
    let (mut store, groups) = start(root).unwrap();
    let snap = store.current().unwrap();
    let request = |args| snap.call(groups, "generate", &args);
    let kt = request(json!({"run":3})).unwrap();
    assert_eq!(kt["eventCount"], 1);
    let code = kt["output"].as_str().unwrap();
    assert!(code.contains("package test.tools") && code.contains("fun login("));
    assert!(!code.contains("stepView("));
    let sw = request(json!({"run":4,"keys":["onboarding::step_view"]})).unwrap();
    let code = sw["output"].as_str().unwrap();
    assert!(code.contains("func stepView(") && !code.contains("func login("));
    for args in [
        json!({"generator":"swift"}),
        json!({"generator":"kotlin"}),
        json!({"run":4,"keys":["missing"]}),
        json!({"run":3,"keys":["onboarding::step_view"]}),
        json!({"run":4,"full":true}),
        json!({"run":4,"check":true}),
        json!({"run":4,"output":"somewhere"}),
        json!({"run":3,"package":"other"}),
        json!({"run":4,"file":"arbitrary"}),
    ] {
        assert!(request(args.clone()).is_err(), "{args}");
    }
    fs::write(&config, source.replace("test.tools", "test.alternate")).unwrap();
    let snap = store.current().unwrap();
    let changed = snap.call(groups, "generate", &json!({"run":3})).unwrap();
    assert!(
        changed["output"]
            .as_str()
            .unwrap()
            .contains("package test.alternate")
    );
    let values = std::iter::once("email".to_string())
        .chain((0..6500).map(|i| format!("member_{i}")))
        .collect::<Vec<_>>();
    fs::write(
        root.join("dictionaries/methods.yaml"),
        json!({"opentp":"2026-11","dict":{"type":"string","values":values}}).to_string(),
    )
    .unwrap();
    let snap = store.current().unwrap();
    let oversized = snap
        .call(groups, "generate", &json!({"run":4}))
        .unwrap_err();
    assert!(oversized.contains("256 KB"), "{oversized}");
    assert!(!root.join("out").exists());
}

#[test]
fn configured_site_is_terminal_only_and_does_not_block_other_tools() {
    let dir = plan();
    let setting = dir.path().join("opentp.cli.yaml");
    let mut cfg = opentp::parser::parse(&fs::read_to_string(&setting).unwrap())
        .unwrap()
        .value;
    cfg["generate"] = json!({"run":[{"generator":"site","output":"build/reference.html"}]});
    fs::write(&setting, cfg.to_string()).unwrap();
    let (mut store, groups) = start(dir.path()).unwrap();
    let snapshot = store.current().unwrap();
    for args in [json!({"generator":"site"}), json!({"run":0})] {
        let msg = snapshot.call(groups, "generate", &args).unwrap_err();
        assert!(msg.contains("terminal"), "{msg}");
    }
    assert!(
        snapshot
            .call(groups, "generate", &json!({"generator":"json"}))
            .is_ok()
    );
    assert!(snapshot.call(groups, "describe_plan", &json!({})).is_ok());
    assert!(!dir.path().join("build").exists());
}

fn rpc(server: &mut Server, method: &str, params: Value) -> Value {
    server
        .respond(&json!({"id":17,"jsonrpc":"2.0","method":method,"params":params}))
        .unwrap()
}

#[test]
fn december_discovery_follows_the_profile_and_requires_explicit_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy(Path::new("tests/data/december/orchard"), root);
    let (store, _) = start(root).unwrap();
    let mut server = Server::new(store, Groups::all());
    let tools = rpc(&mut server, "tools/list", json!({}));
    let names = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(names.len(), 10);
    assert!(
        names.contains(&"get_type")
            && names.contains(&"list_types")
            && !names.contains(&"get_dictionary")
    );
    let desc = rpc(&mut server, "tools/call", json!({"name":"describe_plan"}));
    let data = &desc["result"]["structuredContent"];
    assert_eq!(data["counts"]["types"], 7, "{desc}");
    assert_eq!(data["typesRoot"], "types");
    assert_eq!(data["catalog"]["auth_method"]["typeId"], "AuthMethod");
    assert_eq!(
        data["catalog"]["items"]["items"]["properties"]["price"]["typeId"],
        "Amount"
    );
    for key in [
        "dict",
        "typeLimits",
        "typeParents",
        "titleFrom",
        "dictionariesRoot",
    ] {
        assert!(!data.to_string().contains(&format!("\"{key}\"")), "{data}");
    }
    let errors = [
        json!({"section":"bad","id":"AuthMethod"}),
        json!({"limit":0,"id":"Amount"}),
        json!({"id":"Amount","path":"bad"}),
        json!({"id":"Missing"}),
        json!({}),
    ];
    for args in errors {
        let reply = rpc(
            &mut server,
            "tools/call",
            json!({"name":"get_type","arguments":args}),
        );
        assert_eq!(reply["result"]["isError"], true, "{reply}");
    }
    let (store, _) = start(root).unwrap();
    let mut restricted = Server::new(store, Groups::new(["search"]));
    assert_eq!(
        rpc(
            &mut restricted,
            "tools/call",
            json!({"name":"get_type","arguments":{"id":"Product"}})
        )["error"]["code"],
        -32602
    );
    // Replace the entire project. An already advertised type API must
    // never claim success against a dictionary project.
    fs::rename(root.join("events"), root.join("old-events")).unwrap();
    copy(Path::new("tests/data/coverage-valid"), root);
    let stale = rpc(&mut server, "tools/call", json!({"name":"list_types"}));
    assert!(stale.to_string().contains("tools/list"), "{stale}");
    let refreshed = rpc(&mut server, "tools/list", json!({})).to_string();
    assert!(refreshed.contains("get_dictionary") && !refreshed.contains("\"get_type\""));
    assert_eq!(
        rpc(&mut server, "tools/call", json!({"name":"list_types"}))["error"]["code"],
        -32602
    );
}

#[test]
fn december_members_uses_search_and_cursor_scope() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy(Path::new("tests/data/december/orchard"), root);
    let (mut store, _) = start(root).unwrap();
    let s = store.current().unwrap();
    let call = |name, args: Value| s.call(Groups::all(), name, &args).unwrap();
    let first = call("list_types", json!({"limit":1,"query":"Auth"}));
    assert_eq!(first["count"], 2);
    assert_eq!(first["types"][0]["id"], "AuthMethod");
    assert!(
        s.call(
            Groups::all(),
            "list_types",
            &json!({"cursor":first["nextCursor"],"limit":1})
        )
        .is_err()
    );
    let second = call(
        "list_types",
        json!({"query":"Auth","cursor":first["nextCursor"],"limit":1}),
    );
    assert_eq!(second["types"][0]["parent"], "AuthMethod");
    let amount = call("get_type", json!({"id":"Amount","section":"uses"}));
    let uses = amount["uses"].as_array().unwrap();
    assert!(uses.iter().any(|u| u["typeId"] == "Product"), "{amount}");
    assert!(
        uses.iter()
            .any(|u| u["key"] == "checkout::purchase" && u["inherited"] == true),
        "{amount}"
    );
    let product = call("get_type", json!({"id":"Product"}));
    assert_eq!(product["memberCount"], 4);
    assert_eq!(
        product["members"][1]["effective"]["minimum"].as_f64(),
        Some(0.0)
    );
    for term in ["Product", "product_id", "quantity", "variant"] {
        assert_eq!(s.ranked(term, 1)[0].0.key, "checkout::purchase");
    }
    let auth = call("get_type", json!({"id":"AuthMethod","limit":1}));
    assert_eq!(auth["members"], json!(["email"]));
    for args in [
        json!({"id":"Amount","limit":1}),
        json!({"id":"AuthMethod","limit":2}),
        json!({"id":"AuthMethod","section":"uses","limit":1}),
    ] {
        let mut a = args;
        a["cursor"] = auth["nextCursor"].clone();
        assert!(s.call(Groups::all(), "get_type", &a).is_err());
    }
    let next = json!({"id":"AuthMethod","cursor":auth["nextCursor"],"limit":1});
    assert_eq!(call("get_type", next.clone())["members"], json!(["google"]));
    let path = root.join("types/AuthMethod.yaml");
    let time = path.metadata().unwrap().modified().unwrap();
    let original = fs::read_to_string(&path).unwrap();
    fs::write(&path, original.replace("email", "phone")).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(time)
        .unwrap();
    let s = store.current().unwrap();
    assert!(
        s.call(Groups::all(), "get_type", &next)
            .unwrap_err()
            .contains("stale")
    );
    assert_eq!(
        s.call(Groups::all(), "get_type", &json!({"id":"AuthMethod"}))
            .unwrap()["members"][0],
        "phone"
    );
    fs::write(&path, "opentp: [").unwrap();
    assert!(store.current().is_err());
    fs::write(&path, original).unwrap();
    assert!(
        store
            .current()
            .unwrap()
            .call(Groups::all(), "get_type", &next)
            .is_err()
    );
}

#[test]
fn december_type_pages_bound_the_full_rpc_response() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy(Path::new("tests/data/december/orchard"), root);
    let members = (0..24000)
        .map(|i| format!("member-{i:05}-{}", "x".repeat(34)))
        .collect::<Vec<_>>();
    fs::write(
        root.join("types/Large.yaml"),
        format!("opentp: 2026-12\ntype: string\nenum: {}\n", json!(&members)),
    )
    .unwrap();
    let (store, _) = start(root).unwrap();
    let mut server = Server::new(store, Groups::all());
    let mut args = json!({"id":"Large","limit":5000});
    let mut read = 0;
    loop {
        let reply = rpc(
            &mut server,
            "tools/call",
            json!({"name":"get_type","arguments":args}),
        );
        assert!(reply.to_string().len() <= MAX_BYTES);
        let data = &reply["result"]["structuredContent"];
        assert_eq!(data["memberCount"], members.len(), "{reply}");
        for v in data["members"].as_array().unwrap() {
            assert_eq!(v, &members[read]);
            read += 1;
        }
        let Some(cursor) = data.get("nextCursor") else {
            break;
        };
        args["cursor"] = cursor.clone();
    }
    assert_eq!(read, members.len());
}
