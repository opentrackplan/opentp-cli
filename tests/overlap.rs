use opentp::{SEPTEMBER_VERSION, model::*, parser, resolver::bases, validation::overlap::*};
use serde_json::{Value, json};

fn input(path: &str, raw: Value) -> Event {
    Event {
        file: Default::default(),
        path: path.into(),
        key: text(&raw["key"]).into(),
        doc: json!({"event":raw,"opentp":SEPTEMBER_VERSION}),
        taxonomy: json!({}),
        resolved: Default::default(),
        walk: Default::default(),
        structure: vec![],
        expected: None,
        key_error: None,
    }
}
fn event(path: &str, schema: Value) -> Event {
    let key = path.replace('/', "::");
    input(path, json!({"key":key,"payload":{"schema":schema}}))
}
fn config() -> Value {
    json!({"spec":{"events":{"payload":{"targets":{"all":["web","ios"]},"schema":{"auth_method":{"type":"string","dict":"auth_methods"},"screen":{"type":"string"},"event_name":{"type":"string"}}}},"targets":{"all":{"schema":{"application_id":{"type":"string","value":"acme-app"},"event_category":{"type":"string","policy":"restricted"}}}}}})
}
#[test]
fn predicate_order() {
    let config = config();
    let dicts: Dictionaries =
        serde_json::from_value(json!({"auth_methods":["email"],"empty":[]})).unwrap();
    let bases = bases(&config, &dicts);
    let source = input(
        "a",
        json!({"payload":{
            "ios":{"current":"2.0.0","1.0.0":{"meta":{"deprecated":{"reason":"Old builds"}},"schema":{"event_category":{"enum":["auth"]}}},
                  "2.0.0":{"schema":{"event_category":{"value":"auth"},"auth_method":{}}}},
            "web":{"schema":{"auth_method":{"dict":"empty","required":true}}}
        }}),
    );
    let out = predicates(&source, &config, &bases, &dicts);
    assert_eq!(out.keys().collect::<Vec<_>>(), ["ios"]);
    let ios = &out["ios"];
    assert_eq!(
        ios.iter()
            .map(|v| (v.version.as_str(), v.index))
            .collect::<Vec<_>>(),
        [("1.0.0", 0), ("2.0.0", 1)]
    );
    assert_eq!(
        json!(ios[0].predicate.constrained["event_category"]),
        json!(["s:auth", ABSENT])
    );
    assert_eq!(
        json!(ios[1].predicate.constrained["event_category"]),
        json!(["s:auth"])
    );
    assert_eq!(
        json!(ios[1].predicate.constrained["auth_method"]),
        json!(["s:email", ABSENT])
    );
    assert_eq!(
        json!(ios[1].predicate.fields),
        json!(["application_id", "event_category", "auth_method"])
    );
    let yaml = "payload:\n  current: '2'\n  '2': {schema: {event_category: {value: c}}}\n  '1': {schema: {event_category: {value: c}, screen: {value: home}}}\n";
    let source = input("b", parser::parse(yaml).unwrap().value);
    let out = predicates(&source, &config, &bases, &dicts);
    assert_eq!(out.keys().collect::<Vec<_>>(), ["web", "ios"]);
    assert_eq!(
        out["web"]
            .iter()
            .map(|v| (v.version.as_str(), v.index))
            .collect::<Vec<_>>(),
        [("2", 0), ("1", 1)]
    );
}
#[test]
fn draft_overlap() {
    let config = config();
    let d = Dictionaries::new();
    let b = bases(&config, &d);
    let plan = [
        event("a/broad", json!({"event_name":{"value":"x"}})),
        event("m/draft", json!({"event_name":{"value":"x"},"label":{}})),
        event(
            "z/narrow",
            json!({"event_name":{"value":"x"},"screen":{"value":"home"}}),
        ),
        event("z/unrelated", json!({"event_name":{"value":"y"}})),
    ];
    let index = OverlapIndex::new(&plan, &config, &b, &d);
    let draft = event(
        "m/draft",
        json!({"event_name":{"value":"x"},"screen":{"enum":["home","settings"]}}),
    );
    let issues = index.draft(&draft, &config, &b, &d, false);
    assert_eq!(issues.len(), 2);
    assert!(issues.iter().all(|i| i.event == "m/draft"));
    assert_eq!(
        issues[0].message,
        "Overlaps with event 'a::broad' (a/broad) on web, ios: every hit of 'm::draft' also matches 'a::broad'"
    );
    assert_eq!(
        issues[1].message,
        "Overlaps with event 'z::narrow' (z/narrow) on web, ios: every hit of 'z::narrow' also matches 'm::draft'"
    );
    let mut new = event("n/new", json!({"event_name":{"value":"x"}}));
    assert_eq!(index.draft(&new, &config, &b, &d, false).len(), 3);
    new.doc["event"]["ignore"] = json!([{"path":"overlap.a::broad"}]);
    let remaining = index.draft(&new, &config, &b, &d, false);
    assert_eq!(remaining.len(), 2);
    assert!(
        remaining[0].message.contains("m::draft") && remaining[1].message.contains("z::narrow")
    );
    new.doc["event"]["ignore"] = json!([{"path":"overlap"}]);
    assert!(index.draft(&new, &config, &b, &d, false).is_empty());
    let mut pairs = vec![];
    index.pairs(|a, b, _| pairs.push(format!("{a}:{b}")));
    assert_eq!(
        pairs,
        ["a/broad:m/draft", "a/broad:z/narrow", "m/draft:z/narrow"]
    );
    let many: Vec<_> = (0..21)
        .map(|i| {
            event(
                &format!("a/{i:02}"),
                if i < 8 {
                    json!({"event_name":{"value":"x"}})
                } else if i < 14 {
                    json!({"event_name":{"value":"x"},"screen":{"enum":["home","settings"]}})
                } else {
                    json!({"event_name":{"value":"x"},"screen":{"value":"home"}})
                },
            )
        })
        .collect();
    let run =
        |n| OverlapIndex::new(&many[..n], &config, &b, &d).draft(&draft, &config, &b, &d, false);
    assert_eq!(run(20).len(), 20);
    let summary = run(21);
    assert_eq!(summary.len(), 1);
    assert_eq!(
        summary[0].message,
        "Overlaps with 21 other events on web, ios (6 identical, 7 contained in this event, 8 containing this event); for example 'a::00' (a/00), 'a::01' (a/01), 'a::02' (a/02)"
    );
}
#[test]
fn dense_summaries() {
    let config = config();
    let d = Dictionaries::new();
    let b = bases(&config, &d);
    let events: Vec<_> = (0..600)
        .map(|i| event(&format!("a/{i:03}"), json!({"event_name":{"value":"x"}})))
        .collect();
    let index = OverlapIndex::new(&events, &config, &b, &d);
    let issues = index.all(false);
    assert_eq!(issues.len(), 579 + 210);
    assert_eq!(
        issues.iter().map(|i| weight(&i.message)).sum::<usize>(),
        179700
    );
    assert!(
        issues
            .iter()
            .take(579)
            .enumerate()
            .all(|(i, e)| weight(&e.message) == 599 - i)
    );
    assert!(issues.iter().all(|e| !e.is_error()));
    let errors = OverlapIndex::new(&events[..2], &config, &b, &d).all(true);
    assert_eq!(errors.len(), 1);
    let e = &errors[0];
    assert!(
        e.is_error()
            && e.path == "payload"
            && e.rule.as_deref() == Some("overlap")
            && e.event == "a/000"
    );
}

#[cfg(feature = "reference")]
#[test]
fn indexed_vs_reference() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let output = std::process::Command::new("node")
        .current_dir(
            std::env::var_os("OPENTP_REFERENCE_DIR")
                .expect("Use node tests/compat/verify.mjs for the reference suite"),
        )
        .args([
            "node_modules/vitest/vitest.mjs",
            "run",
            "--config",
            "tests/compat/record.config.mjs",
            "--reporter=dot",
            "-t",
            "^(?!.*(the CLI|severity|text mode|3,000 events|5,000 events)).*",
        ])
        .env("OPENTP_REFERENCE_FILE", file.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let mut cases = 0;
    let mut large = false;
    for line in std::fs::read_to_string(file.path()).unwrap().lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let config = &row["config"];
        let d: Dictionaries = serde_json::from_value(row["dictionaries"].clone()).unwrap();
        let b = bases(config, &d);
        let events: Vec<_> = array(&row["events"])
            .iter()
            .map(|e| input(text(&e["relativePath"]), e.clone()))
            .collect();
        let index = OverlapIndex::new(&events, config, &b, &d);
        if let Some(expected) = row.get("pairs") {
            large = true;
            let mut pairs = vec![];
            let comparisons = index.pairs(|a, _, msg| pairs.push(json!([a, msg])));
            assert_eq!(events.len(), 1000);
            assert!(pairs.len() > 1000);
            assert_eq!(pairs.len(), array(expected).len());
            for (p, q) in pairs.iter().zip(array(expected)) {
                assert_eq!(p, q)
            }
            assert!(comparisons < (row["comparisons"].as_u64().unwrap() as usize) / 4);
        } else {
            cases += 1;
            let actual = json!(index.all(false));
            assert_eq!(actual, row["expected"], "case {cases}");
            if events.len() == 22
                && events
                    .iter()
                    .any(|e| e.path == "a/hub.yaml" && e.ignore().is_empty())
            {
                let mut count = 0;
                index.pairs(|p, _, _| count += usize::from(p == "a/hub.yaml"));
                assert_eq!(count, 21);
            }
        }
    }
    assert!(large && cases >= 24, "{cases} cases, large={large}");
}
