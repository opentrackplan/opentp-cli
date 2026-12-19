use super::*;

#[test]
fn suggestion_checks_the_returned_yaml_and_key() {
    for version in PROFILES {
        let dir = fixture(version);
        let (mut store, g) = start(dir.path());
        let s = store.current().unwrap();
        let sug = s
            .call(
                g,
                "suggest_event",
                &json!({"taxonomy":{"area":"cart","event":"added"}}),
            )
            .unwrap();
        assert_eq!(sug["key"], "cart::added");
        let draft = s
            .call(
                g,
                "validate_event_draft",
                &json!({"path":sug["file"],"yaml":sug["skeleton"]}),
            )
            .unwrap();
        assert_eq!(draft["valid"], true, "{draft}");
        assert_eq!(sug["skeletonErrors"], draft["errors"], "{sug}");
    }
}

#[test]
fn suggestion_exposes_literal_paths_and_distinct_target_requirements() {
    let dir = fixture("2026-11");
    let root = dir.path();
    let config = ROOT.replace("all: [web]", "all: [web, ios]")
        + r#"  targets:
    all:
      schema:
        segments: {type: array, items: {type: string}, policy: restricted}
        session: {type: string, required: true}
    web:
      schema:
        hit.name: {type: string, enum: [confirm, cancel], policy: fixed}
    ios:
      schema:
        hit.name: {type: string, enum: [save, discard], policy: restricted}
"#;
    fs::write(root.join("opentp.yaml"), config).unwrap();
    let (mut store, g) = start(root);
    let s = store.current().unwrap();
    assert!(s.problems.is_empty(), "{:?}", s.problems);
    let sug = s
        .call(
            g,
            "suggest_event",
            &json!({"taxonomy":{"area":"cart","event":"added"}}),
        )
        .unwrap();
    let paths = sug["unfilled"].as_array().unwrap();
    assert!(
        paths.contains(
            &json!({"target":"web","path":["event","payload","web","schema","hit.name","value"]})
        ),
        "{sug}"
    );
    assert!(paths.contains(
        &json!({"target":"ios","path":["event","payload","ios","schema","hit.name","enum",0]})
    ));
    for target in ["web", "ios"] {
        assert!(paths.contains(&json!({"target":target,"path":["event","payload",target,"schema","segments","value",0]})));
    }
    let fields = sug["requiredPayloadFields"].as_array().unwrap();
    let names: Vec<_> = fields.iter().filter(|f| f["name"] == "hit.name").collect();
    assert_eq!(names.len(), 2);
    assert_eq!(names[0]["enum"], json!(["confirm", "cancel"]));
    assert_eq!(names[1]["enum"], json!(["save", "discard"]));
    assert_eq!(
        fields.iter().find(|f| f["name"] == "session").unwrap()["required"],
        true
    );
    let check = s
        .call(
            g,
            "validate_event_draft",
            &json!({"path":sug["file"],"yaml":sug["skeleton"]}),
        )
        .unwrap();
    assert_eq!(check["errors"], sug["skeletonErrors"]);
    assert_eq!(check["localValid"], false);
    fs::remove_file(root.join("opentp.cli.yaml")).unwrap();
    let sug = store
        .current()
        .unwrap()
        .call(
            g,
            "suggest_event",
            &json!({"taxonomy":{"area":"cart","event":"added"}}),
        )
        .unwrap();
    assert!(sug["key"].is_null());
    assert!(
        sug["unfilled"]
            .as_array()
            .unwrap()
            .contains(&json!({"path":["event","key"]}))
    );
}

#[test]
fn ambiguous_alias_never_silently_selects_the_first_event() {
    for version in PROFILES {
        let dir = fixture(version);
        let root = dir.path();
        fs::create_dir(root.join("events/cart")).unwrap();
        let write = |key: &str| {
            let content = event(version, key, key)
                .replace("  taxonomy:", "  aliases: [{key: previous}]\n  taxonomy:");
            fs::write(root.join(format!("events/cart/{key}.yaml")), content).unwrap();
        };
        write("added");
        let (mut store, g) = start(root);
        let s = store.current().unwrap();
        assert_eq!(
            s.call(g, "get_event", &json!({"key":"previous"})).unwrap()["key"],
            "cart::added"
        );
        assert_eq!(
            s.call(g, "search_events", &json!({"query":"previous"}))
                .unwrap()["results"][0]["exactKeyMatch"],
            true
        );
        write("removed");
        let s = store.current().unwrap();
        for (name, args) in [
            ("get_event", json!({"key":"previous"})),
            ("search_events", json!({"query":"previous"})),
        ] {
            assert!(s.call(g, name, &args).unwrap_err().contains("Ambiguous"));
        }
    }
}
