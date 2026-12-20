//! Independent, bounded recognition controls. The oracle uses the synthetic
//! event number and JSON kinds, without invoking the resolver or the index.
use super::*;
use std::sync::Arc;

fn plan(fields: Value, types: &[(&str, Value)], events: Vec<Value>, reverse: bool) -> Snapshot {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for folder in ["types", "events"] {
        fs::create_dir(root.join(folder)).unwrap();
    }
    let mut targets = ["web", "ios"];
    if reverse {
        targets.reverse();
    }
    let config = json!({
        "opentp":"2026-12", "info":{"title":"Generated", "version":"1"},
        "spec":{"paths":{"events":{"root":"/events","template":"{name}.yaml"}},
          "events":{"taxonomy":{"name":{"type":"string"}},
          "payload":{"targets":{"all":targets},"schema": fields}}}
    });
    fs::write(root.join("opentp.yaml"), config.to_string()).unwrap();
    for (id, def) in types {
        let mut doc = def.clone();
        doc["opentp"] = json!("2026-12");
        fs::write(root.join(format!("types/{id}.yaml")), doc.to_string()).unwrap();
    }
    for i in 0..events.len() {
        let index = if reverse { events.len() - 1 - i } else { i };
        let name = format!("case{index:04}");
        let doc =
            json!({"opentp":"2026-12","event":{"key":name,"payload":{"schema":events[index]}}});
        fs::write(root.join(format!("events/{name}.yaml")), doc.to_string()).unwrap();
    }
    load(root)
}

#[test]
fn many_templates_are_lazy_and_shared_across_targets_and_workers() {
    let rows = 193;
    let events = (0..rows).map(|id| json!({
        "action":{"value":format!("case{id:04}")},
        "label":{"template":format!("item{id}={{text}}"), "fragments":{"text":{"type":"string"}}},
        "items":{}
    })).collect();
    let snapshot = plan(
        json!({
            "action":{"type":"string"},
            "label":{"type":"string"},
            "items":{"type":"array","items":{"type":"object","properties":{"label":{"type":"Label"}}}}
        }),
        &[(
            "Label",
            json!({"type":"string","template":"global={name}","fragments":{"name":{"type":"string"}}}),
        )],
        events,
        false,
    );
    assert!(
        snapshot.problems.is_empty(),
        "{:?}",
        snapshot.problems.first()
    );
    let pool = &snapshot.plan.types.templates;
    let prepared = Prepared::new(&snapshot, &["web".into(), "ios".into()]);
    assert_eq!(pool.counts(), (rows + 1, 0));
    let mut facts = Facts::default();
    prepared.classify(
        "web",
        &json!({"action":"other","label":"item0=val"}),
        &mut facts,
    );
    assert_eq!(facts.outcome, "unmatched");
    assert_eq!(pool.counts(), (rows + 1, 0));
    std::thread::scope(|scope| {
        for target in ["web", "ios", "web", "ios"] {
            let prepared = &prepared;
            scope.spawn(move || {
                let mut facts = Facts::default();
                for id in (0..rows).cycle().take(rows * 2) {
                    let hit = json!({"action":format!("case{id:04}"),"label":format!("item{id}=ok"),
                        "items":[{"label":"global=ok"}]});
                    prepared.classify(target, &hit, &mut facts);
                    assert_eq!(facts.outcome, "matched");
                }
            });
        }
    });
    assert_eq!(pool.counts(), (rows + 1, rows + 1));
    let invalid = json!({"action":"case0000","label":"item191=wrong","items":[{"label":"bad"}]});
    assert_eq!(
        evaluate(&snapshot, "web", &invalid, false, None).outcome,
        "invalid"
    );
    assert_eq!(pool.counts(), (rows + 1, rows + 1));
}

#[test]
fn shared_domains_keep_optional_and_narrow_identity_terms_separate() {
    let values: Vec<_> = (0..257).map(|i| json!(format!("k{i}"))).collect();
    let s = plan(
        json!({"choice":{"type":"Choice"}}),
        &[("Choice", json!({"type":"string","enum":values}))],
        vec![
            json!({"choice":{"required":true}}),
            json!({"choice":{"required":true}}),
            json!({"choice":{}}),
            json!({"choice":{"value":"k1"}}),
            json!({"choice":{"enum":["k0","k1"],"required":true}}),
        ],
        false,
    );
    let p = Prepared::new(&s, &["web".into()]);
    let hit = json!({});
    let (_, all) = s.overlap().point("web", &hit, true);
    let terms = all
        .map(|(_, v)| &v.predicate.constrained["choice"])
        .collect::<Vec<_>>();
    assert_eq!(terms.len(), 5);
    assert!(Arc::ptr_eq(terms[0], terms[1]));
    assert!(!Arc::ptr_eq(terms[0], terms[2]));
    assert_eq!(
        terms.iter().map(|t| t.len()).collect::<Vec<_>>(),
        [257, 257, 258, 1, 2]
    );
    for (input, n) in [
        (json!({}), 1),
        (json!({"choice":null}), 1),
        (json!({"choice":"k256"}), 3),
        (json!({"choice":"k1"}), 5),
        (json!({"choice":"k0"}), 4),
        (json!({"choice":"k257"}), 0),
    ] {
        compare(&s, &p, "web", &input, true);
        assert_eq!(evaluate(&s, "web", &input, false, None).matches.len(), n);
    }
}

fn generated(n: usize, named: bool, reverse: bool) -> Snapshot {
    let choice =
        json!({"type":"string","enum":(0..40).map(|k| format!("v{k}")).collect::<Vec<_>>()});
    let mut style = if named {
        json!({"type":"Choice"})
    } else {
        choice.clone()
    };
    style["required"] = json!(true);
    let record = json!({"type":"object","properties":{
        "qty":{"type":"integer","minimum":0,"required":true},"style":style,
        "extras":{"type":"object","properties":{"used":{"type":"boolean","required":true}}}
    }});
    let item = if named {
        json!({"type":"Record"})
    } else {
        record.clone()
    };
    let defs = if named {
        vec![("Choice", choice), ("Record", record)]
    } else {
        vec![]
    };
    plan(
        json!({"id":{"type":"integer"},"list":{"type":"array","items":item}}),
        &defs,
        (0..n)
            .map(|i| json!({"id":{"value":i},"list":{"required":i%2==0}}))
            .collect(),
        reverse,
    )
}

#[test]
fn indexed_and_compact_nested_hits_match_a_seeded_oracle() {
    let count = 32;
    let a = generated(count, true, false);
    let b = generated(count, false, true);
    let c = generated(count, true, true);
    let targets = ["web".into(), "ios".into()];
    let plans = [&a, &b, &c].map(|s| (s, Prepared::new(s, &targets)));
    let mut state = 184627u64;
    let mut draw = |limit| {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((state >> 32) as usize) % limit
    };
    for trial in 0..256 {
        let target = &targets[draw(2)];
        let i = draw(count + 6);
        let mut hit = json!({"id":i});
        let mut good = i % 2 == 1;
        if draw(6) != 0 {
            let len = draw(7) + 1;
            let position = draw(len);
            let mut rows = vec![];
            good = true;
            for k in 0..len {
                let mut row = if draw(2) == 0 {
                    json!({"style":"v39","qty":0})
                } else {
                    json!({"qty":1,"style":"v1","extras":{"used":false}})
                };
                if k == position {
                    match draw(8) {
                        0 => row["qty"] = json!(-1),
                        1 => row["qty"] = Value::Null,
                        2 => row["style"] = json!("v40"),
                        3 => row["extras"] = json!({}),
                        4 => row = Value::Null,
                        5 => row["style"] = json!(39),
                        _ => {
                            rows.push(row);
                            continue;
                        }
                    }
                    good = false;
                }
                rows.push(row);
            }
            hit["list"] = Value::Array(rows);
        }
        let expected = if i >= count {
            "unmatched"
        } else if good {
            "matched"
        } else {
            "invalid"
        };
        for (s, p) in &plans {
            let (_, terms) = s.overlap().point(target, &hit, false);
            assert_eq!(terms.count(), usize::from(i < count));
            let report = evaluate(s, target, &hit, false, None);
            assert_eq!(report.outcome, expected, "seed=184627 trial={trial} {hit}");
            if i < count {
                assert_eq!(report.matches[0].key, format!("case{i:04}"));
            }
            compare(s, p, target, &hit, trial < 8);
        }
    }
}
