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

#[test]
fn indexed_pairs_match_exhaustive_hits() {
    // Enumerate the actual hit space independently of the predicate implementation.
    // The low two bits mean email and link. The third means absent or null.
    let config = config();
    let dicts = Dictionaries::from([("auth_methods".into(), vec![json!("email"), json!("link")])]);
    let b = bases(&config, &dicts);
    let variants = [
        (json!({"value":"email"}), 0b001),
        (json!({"value":"link"}), 0b010),
        (json!({"enum":["link"],"required":true}), 0b010),
        (json!({"enum":["email"]}), 0b101),
        (json!({"enum":["link"]}), 0b110),
        (json!({"dict":"auth_methods","required":true}), 0b011),
        (json!({}), 0b111),
    ];
    let mut hits = vec![];
    let mut events = vec![];
    for i in 0..1000 {
        let category = i % 47;
        let (constraint, mask) = &variants[(i / 47) % variants.len()];
        let target = (i / 7) % 3;
        let schema =
            json!({"event_category":{"value":format!("c{category}")},"auth_method":constraint});
        let variant = json!({"schema":schema});
        let payload = match target {
            0 => json!({"web":variant}),
            1 => json!({"ios":variant}),
            _ => variant,
        };
        let key = format!("e{i:04}");
        events.push(input(&key, json!({"key":key,"payload":payload})));
        hits.push((category, target + 1, *mask));
    }
    let mut expected = std::collections::BTreeSet::new();
    for (i, &(category, targets, methods)) in hits.iter().enumerate() {
        for (j, &(other, platforms, choices)) in hits.iter().enumerate().skip(i + 1) {
            if category == other && targets & platforms != 0 && methods & choices != 0 {
                expected.insert((i, j));
            }
        }
    }
    assert!(expected.len() > 1000);
    let index = OverlapIndex::new(events.iter().rev(), &config, &b, &dicts);
    let mut actual = std::collections::BTreeSet::new();
    let comparisons = index.pairs(|a, b, _| {
        let (i, j) = (
            a[1..].parse::<usize>().unwrap(),
            b[1..].parse::<usize>().unwrap(),
        );
        assert!(actual.insert((i.min(j), i.max(j))), "duplicate {a} and {b}");
    });
    assert_eq!(actual.symmetric_difference(&expected).next(), None);
    assert!(
        comparisons < events.len() * (events.len() - 1) / 8,
        "{comparisons} comparisons"
    );
    assert_eq!(
        index
            .all(false)
            .iter()
            .map(|issue| weight(&issue.message))
            .sum::<usize>(),
        expected.len()
    );
}
