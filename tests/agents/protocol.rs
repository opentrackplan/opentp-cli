use super::*;

#[test]
fn refresh_even_if_size_and_modified_time_are_identical() {
    let dir = fixture("2026-11");
    let (mut store, g) = start(dir.path());
    let path = dir.path().join("opentp.yaml");
    let info = path.metadata().unwrap();
    let at = info.modified().unwrap();
    let title = |store: &mut Store| {
        store
            .current()
            .unwrap()
            .call(g, "describe_plan", &json!({}))
            .unwrap()["title"]
            .clone()
    };
    assert_eq!(title(&mut store), "Shop");
    fs::write(&path, ROOT.replace("Shop", "Sale")).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(at)
        .unwrap();
    assert_eq!(path.metadata().unwrap().modified().unwrap(), at);
    assert_eq!(path.metadata().unwrap().len(), info.len());
    assert_eq!(title(&mut store), "Sale");
}

#[test]
fn every_group_combination_has_matching_discovery_and_instructions() {
    let dir = fixture("2026-11");
    let names = ["describe", "search", "validate", "generate"];
    for mask in 1..16 {
        let enabled = names
            .iter()
            .enumerate()
            .filter(|(i, _)| (1 << i) & mask != 0)
            .map(|(_, n)| *n)
            .collect::<Vec<_>>();
        let config = format!("{SETTINGS}mcp: {{ tools: {} }}\n", json!(enabled));
        fs::write(dir.path().join("opentp.cli.yaml"), config).unwrap();
        let (store, g) = start(dir.path());
        let mut server = opentp::mcp::Server::new(store, g);
        let list = request(&mut server, "tools/list", json!({}));
        let descriptions = g.instructions() + &list.to_string();
        for t in Groups::all().tools() {
            let name = t["name"].as_str().unwrap();
            let found = list["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["name"] == name);
            assert_eq!(found, g.enabled(name), "{mask} {name}");
            assert_eq!(t["annotations"]["openWorldHint"], false);
            if !found {
                let error = request(&mut server, "tools/call", json!({"name":name}));
                assert_eq!(error["error"]["code"], -32602);
                if name != "generate" {
                    assert!(!descriptions.contains(name), "{name} {mask}");
                }
            }
        }
        let resource = request(
            &mut server,
            "resources/read",
            json!({"uri":"opentp://plan/summary"}),
        );
        assert_eq!(resource["result"].is_object(), g.describe);
        if g.describe && !g.search {
            let missing = request(
                &mut server,
                "tools/call",
                json!({"name":"get_event","arguments":{"key":"missing"}}),
            );
            assert_eq!(missing["result"]["isError"], true);
            assert!(!missing.to_string().contains("search_events"));
        }
    }
    fs::write(
        dir.path().join("opentp.cli.yaml"),
        format!("{SETTINGS}mcp: {{ tools: [] }}\n"),
    )
    .unwrap();
    run(dir.path(), &["mcp"], 2);
}

#[test]
fn dictionary_pages_are_typed_bounded_contiguous_and_revision_scoped() {
    use opentp::mcp::Server;
    let dir = fixture("2026-11");
    let root = dir.path();
    let config = ROOT.replace(
        "  events:\n    taxonomy:",
        "    dictionaries: { root: /dictionaries }\n  events:\n    taxonomy:",
    );
    fs::write(root.join("opentp.yaml"), &config).unwrap();
    fs::create_dir(root.join("dictionaries")).unwrap();
    let put = |name: &str, ty: &str, values: &Value| {
        let doc = json!({"opentp":"2026-11","dict":{"type":ty,"values":values}});
        fs::write(
            root.join(format!("dictionaries/{name}.yaml")),
            doc.to_string(),
        )
        .unwrap();
    };
    for count in [0, 1, 4999, 5000, 5001, 24000] {
        let values = (0..count).collect::<Vec<_>>();
        put(&format!("list{count}"), "integer", &json!(values));
    }
    let long = (0..90)
        .map(|i| format!("{} {i}", "東京 📊 ".repeat(600)))
        .collect::<Vec<_>>();
    put("long", "string", &json!(long));
    put("giant", "string", &json!(["猫".repeat(90000)]));
    let (store, g) = start(root);
    let mut server = Server::new(store, g);
    let rejected = |server: &mut Server, args: Value| {
        let msg = request(
            server,
            "tools/call",
            json!({"name":"get_dictionary","arguments":args}),
        );
        assert_eq!(msg["result"]["isError"], true);
        msg["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let mut stale = Value::Null;
    for count in [0, 1, 4999, 5000, 5001, 24000, long.len()] {
        let name = if count == long.len() {
            "long".to_owned()
        } else {
            format!("list{count}")
        };
        let mut args = json!({"name":name});
        let mut all = vec![];
        loop {
            let page = tool(&mut server, "get_dictionary", args.clone());
            assert_eq!(page["count"], count);
            let values = page["values"].as_array().unwrap();
            assert!(values.len() <= 5000 && (count == 0 || !values.is_empty()));
            all.extend_from_slice(values);
            if all.len() == count {
                assert!(page["nextCursor"].is_null());
                assert_ne!(page["truncated"], true);
                break;
            }
            assert!(all.len() < count);
            assert_eq!(page["truncated"], true);
            assert!(page["nextCursor"].is_string());
            assert_ne!(page["nextCursor"], args["cursor"]);
            args["cursor"] = page["nextCursor"].clone();
            if count == 5001 {
                stale = args["cursor"].clone();
            }
        }
        let expected = if count == long.len() {
            json!(long)
        } else {
            json!((0..count).collect::<Vec<_>>())
        };
        assert_eq!(Value::Array(all), expected);
    }
    let one = tool(
        &mut server,
        "get_dictionary",
        json!({"name":"list5001","limit":1}),
    );
    assert_eq!(one["values"], json!([0]));
    let two = tool(
        &mut server,
        "get_dictionary",
        json!({"name":"list5001","limit":2,"cursor":one["nextCursor"]}),
    );
    assert_eq!(two["values"], json!([1, 2]));
    assert!(rejected(&mut server, json!({"name":"list24000","cursor":stale})).contains("cursor"));
    for args in [
        json!({"name":"long","limit":0}),
        json!({"name":"list1","limit":5001}),
        json!({"name":"list1","cursor":"invalid"}),
    ] {
        rejected(&mut server, args);
    }
    assert!(rejected(&mut server, json!({"name":"giant"})).contains("locally"));
    let file = root.join("opentp.yaml");
    let at = file.metadata().unwrap().modified().unwrap();
    fs::write(&file, config.replace("Shop", "Sale")).unwrap();
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(at)
        .unwrap();
    assert!(rejected(&mut server, json!({"name":"list5001","cursor":stale})).contains("stale"));
    fs::write(&file, config).unwrap();
    assert!(rejected(&mut server, json!({"name":"list5001","cursor":stale})).contains("stale"));
}

#[test]
fn bounded_frames_resume_and_large_reviews_retain_totals() {
    let dir = fixture("2026-11");
    let root = dir.path();
    let (store, g) = start(root);
    let mut server = opentp::mcp::Server::new(store, g);
    let mut stream = vec![b'x'; 8 * 1024 * 1024 + 64];
    stream.extend_from_slice(b"\n{\"jsonrpc\":\"2.0\",\"id\":\"next\",\"method\":\"ping\"}\n");
    let mut out = vec![];
    server
        .serve(&stream[..], &mut out, Log::new("fatal", false).unwrap())
        .unwrap();
    let reply: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(reply["id"], "next");
    let source = "opentp: 2026-11\nevent: {}\n---\n".repeat(2500);
    let summary = tool(&mut server, "preview_import", json!({"yaml":source}));
    assert_eq!(summary["truncated"], true);
    assert_eq!(summary["documents"], 2500);
    assert_eq!(summary["errorCount"], 2500);
    assert!(summary["errors"].as_array().unwrap().len() < 2500);
    assert!(summary["note"].as_str().unwrap().contains("--dry-run"));
}
