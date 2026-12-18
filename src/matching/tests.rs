use super::*;
use prepared::{Facts, Prepared};
use std::fs;

fn load(root: &Path) -> Snapshot {
    Snapshot::inspect(
        &Options {
            root: root.into(),
            ..Default::default()
        },
        Log::new("fatal", false).unwrap(),
    )
    .unwrap()
}

fn compare(s: &Snapshot, prepared: &Prepared<'_>, target: &str, hit: &Value, full: bool) {
    let report = evaluate(s, target, hit, false, None);
    let mut facts = Facts::default();
    prepared.classify(target, hit, &mut facts);
    assert_eq!(facts.outcome, report.outcome, "{hit}");
    assert_eq!(facts.historical_only, report.historical_only);
    assert_eq!(facts.versions.len(), report.matches.len());
    for (fact, row) in facts.versions.iter().zip(&report.matches) {
        let pair = &prepared.pairs[fact.pair];
        let shape = &pair.versions[fact.version];
        assert_eq!(pair.key, row.key);
        assert_eq!(shape.id(), row.version.as_deref());
        assert_eq!(fact.verdict.label(), row.validation);
        assert_eq!(fact.unconstrained, row.unconstrained);
        assert_eq!(shape.current(), row.current);
    }
    for current_only in [false, true] {
        let expected = detailed(
            s,
            target,
            hit,
            Selection {
                current_only,
                details: true,
                exhaustive: true,
                expected: None,
            },
        );
        let actual = evaluate(s, target, hit, current_only, None);
        assert_eq!(
            serde_json::to_vec(&actual).unwrap(),
            serde_json::to_vec(&expected).unwrap(),
            "{hit}"
        );
        if full {
            let tokens = tokens(hit);
            let mut recognized = vec![];
            let p = &s.plan;
            for e in p.view().events() {
                let Some(t) = e.target(target) else { continue };
                let predicates =
                    crate::validation::overlap::predicates(e.event, &p.config, &p.bases, &p.dicts);
                for term in predicates.get(target).into_iter().flatten() {
                    if (!current_only || term.version == t.target.current)
                        && term.predicate.mismatch(&tokens).is_none()
                    {
                        recognized.push((
                            e.event.key.clone(),
                            t.target.versioned.then(|| term.version.clone()),
                        ));
                    }
                }
            }
            assert_eq!(
                recognized,
                actual
                    .matches
                    .iter()
                    .map(|m| (m.key.clone(), m.version.clone()))
                    .collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn shared_snapshot_and_compact_verdict_match_the_full_report() {
    fn thread_safe<T: Send + Sync>() {}
    thread_safe::<Snapshot>();
    thread_safe::<Prepared<'_>>();
    let s = load(Path::new("tests/data/silver/plan"));
    let prepared = Prepared::new(&s, &["web".into(), "android".into(), "ios".into()]);
    for line in include_bytes!("../../tests/data/silver/silver.jsonl").split(|b| *b == b'\n') {
        if let Ok(hit) = input::parse(line) {
            for target in ["android", "web", "ios"] {
                compare(&s, &prepared, target, &hit, true);
            }
        }
    }
    let nested = json!({"payload":{"event_name":"login"}});
    let r = evaluate(&s, "web", &nested, false, Some("checkout::pay"));
    assert!(r.hint.is_some());
    assert_eq!(r.expectation_issues[0]["code"], "identity");
    let r = evaluate(&s, "android", &json!({}), false, Some("checkout::pay"));
    assert_eq!(r.expectation_issues[0]["code"], "uncoveredTarget");
}

fn generated(profile: &str, count: usize, mixed: bool) -> Snapshot {
    synthetic(profile, count, if mixed { "mixed" } else { "unique" })
}

fn synthetic(profile: &str, count: usize, scenario: &str) -> Snapshot {
    let mixed = scenario == "mixed";
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::create_dir(dir.join("events")).unwrap();
    fs::write(
        dir.join("opentp.yaml"),
        json!({
            "opentp":profile,"info":{"title":"Index","version":"1"},
            "spec":{"paths":{"events":{"root":"/events","template":"{name}.yaml"}},
            "events":{"taxonomy":{"name":{"type":"string","title":"Name"}},
                "payload":{"targets":{"all":["web"]},"schema":{
                    "kind":{"type":"integer"},"active":{"type":"boolean"},
                    "tags":{"type":"array","items":{"type":"string"}},
                    "value":{"type":"integer","minimum":0},
                    "opt":{"type":"string"},"rare":{"type":"string"}
                }}}}
        })
        .to_string(),
    )
    .unwrap();
    for n in 0..count {
        let mut schema = json!({"kind":{"value":n},"value":{"required":true}});
        if mixed && n % 5 == 1 {
            schema["active"] = json!({"value":false});
        }
        if mixed && n % 3 == 0 {
            schema["opt"] = json!({"enum":["","a"]});
        }
        if mixed && n % 7 == 0 {
            schema["tags"] = json!({"value":["a","b"]});
        }
        if mixed && n == 1 {
            schema["rare"] = json!({"value":"x"});
        }
        let mut payload = match scenario {
            "history" => {
                json!({"current":"v2","v1":{"schema":schema},"v2":{"$ref":"v1","schema":{"active":{"required":true}}}})
            }
            "broad" => json!({"schema":{"value":{"required":true}}}),
            "shared" => {
                json!({"schema":{"kind":{"value":n/10},"rare":{"value":n.to_string()},"value":{"required":true}}})
            }
            _ => json!({"schema":schema}),
        };
        if mixed && n == 0 {
            payload =
                json!({"current":"v2","v1":{"schema":{"active":{"value":true}}},"v2":payload});
        }
        let name = format!("key{n}");
        fs::write(
            dir.join(format!("events/{name}.yaml")),
            json!({
                "opentp":profile,"event":{"key":name,"taxonomy":{},"payload":payload}
            })
            .to_string(),
        )
        .unwrap();
    }
    load(dir)
}

#[test]
fn selection_reduces_work_and_never_excludes_a_free_version() {
    let plan = generated("2026-11", 1000, false);
    for n in [0, 1, 7, 30, 999, 1000] {
        let hit = json!({"kind":n,"value":0,"metadata":{"id":"large"}});
        let (tokens, terms) = plan.overlap().point("web", &hit, false);
        assert_eq!(tokens.len(), 1);
        assert_eq!(terms.count(), usize::from(n < 1000));
    }
    for profile in ["2026-09", "2026-11"] {
        let s = generated(profile, 37, true);
        let prepared = Prepared::new(&s, &["web".into()]);
        let mut seed = 12345678u64;
        for i in 0..5000 {
            let mut random = || {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                seed >> 32
            };
            let mut hit = json!({"kind":random()%41,"value":random()%5,"extra":"x"});
            let choices = json!([
                null,
                0,
                "0",
                false,
                true,
                "",
                "a",
                ["a", "b"],
                ["b", "a"],
                "x"
            ]);
            for key in ["kind", "value", "active", "opt", "tags", "rare"] {
                match random() % 16 {
                    0 => {
                        hit.as_object_mut().unwrap().remove(key);
                    }
                    n @ 1..=10 => hit[key] = choices[(n - 1) as usize].clone(),
                    _ => (),
                }
            }
            compare(&s, &prepared, "web", &hit, i < 25);
        }
        let hit = json!({"kind":0,"value":0,"active":true,"tags":["a","b"]});
        let (_, terms) = s.overlap().point("web", &hit, false);
        assert_eq!(terms.filter(|(key, _)| *key == "key0").count(), 2);
        compare(&s, &prepared, "web", &hit, true);
    }
}

#[test]
fn shared_corpus_and_non_selective_plans_have_identical_projections() {
    let corpus: Value =
        serde_json::from_str(include_str!("../../tests/data/spec-2026-11.json")).unwrap();
    let mut cases = 0;
    for case in crate::model::array(&corpus["cases"]) {
        let hits = crate::model::array(&case["expect"]["hits"]);
        if hits.is_empty() {
            continue;
        }
        let tmp = tempfile::tempdir().unwrap();
        for (name, value) in crate::model::entries(&case["files"]) {
            let path = tmp.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(
                path,
                value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned),
            )
            .unwrap();
        }
        let s = load(tmp.path());
        let targets = s.plan.bases.keys().cloned().collect::<Vec<_>>();
        let prepared = Prepared::new(&s, &targets);
        for case in hits {
            compare(
                &s,
                &prepared,
                case["target"].as_str().unwrap(),
                &case["hit"],
                true,
            );
            cases += 1;
        }
    }
    assert!(cases > 0);
    for (name, count) in [("history", 2), ("shared", 1), ("broad", 1000)] {
        let plan = synthetic("2026-11", 1000, name);
        let prepared = Prepared::new(&plan, &["web".into()]);
        for i in [0, 19, 337, 999] {
            let hit =
                json!({"kind":if name=="shared"{i/10}else{i},"rare":i.to_string(),"value":12});
            let (_, terms) = plan.overlap().point("web", &hit, false);
            assert_eq!(terms.count(), count, "{name}");
            compare(&plan, &prepared, "web", &hit, false);
        }
    }
}

#[test]
#[ignore = "Run explicitly on a quiet machine with --release --ignored --nocapture"]
fn benchmark_match() {
    use std::{
        hint::black_box,
        time::{Duration, Instant},
    };
    for (scenario, size) in [
        ("unique", 10),
        ("unique", 100),
        ("unique", 1000),
        ("unique", 5000),
        ("unique", 10000),
        ("shared", 1000),
        ("history", 1000),
        ("wide", 1000),
        ("skew", 1000),
        ("broad", 1000),
    ] {
        let start = Instant::now();
        let s = synthetic("2026-11", size, scenario);
        let loaded = start.elapsed();
        let prepare = Instant::now();
        let plan = Prepared::new(&s, &["web".into()]);
        let prepared = prepare.elapsed();
        let mut facts = Facts::default();
        let mut candidates = vec![];
        let rows: Vec<_>=(0..1000).map(|i|{
            let key=if scenario=="skew" && i%10>=2 {1} else {i%size};
            let mut input=json!({"kind":if i%10==0 {size+5}else if scenario=="shared"{key/10}else{key},
                "value":if i%10==1 {-1}else{0},"event_id":"0123456789","session":"c9ac1b","user_key":"d395ee","platform":"web"});
            if scenario=="shared" {input["rare"]=json!(key.to_string());}
            if scenario=="history" && i%10!=2 {input["active"]=json!(true);}
            if scenario=="wide" {
                for j in 0..40 {
                    input[format!("field_{j}")]=json!("abcd".repeat(8));
                }
            }
            candidates.push(s.overlap().point("web",&input,false).1.count());
            let mut bytes=serde_json::to_vec(&input).unwrap();
            if scenario=="wide" {bytes.resize(2048,b' ');}
            bytes
        }).collect();
        candidates.sort_unstable();
        let mut rates = [Vec::<u64>::new(), Vec::new(), Vec::new(), Vec::new()];
        for round in 0..10 {
            for order in 0..4 {
                let mode = (order + round) % 4;
                let start = Instant::now();
                let mut n = 0;
                let min = Duration::from_millis(if round == 0 { 35 } else { 125 });
                while start.elapsed() < min {
                    for _ in 0..20 {
                        let hit = input::parse(black_box(&rows[n % rows.len()])).unwrap();
                        match mode {
                            0 | 1 => {
                                black_box(detailed(
                                    &s,
                                    "web",
                                    &hit,
                                    Selection {
                                        details: true,
                                        exhaustive: mode == 0,
                                        ..Default::default()
                                    },
                                ));
                            }
                            2 => {
                                plan.classify("web", &hit, &mut facts);
                                black_box(&facts);
                            }
                            _ => {
                                black_box(hit);
                            }
                        }
                        n += 1;
                    }
                }
                if round > 0 {
                    rates[mode].push((n as f64 / start.elapsed().as_secs_f64()).round() as u64);
                }
            }
        }
        println!(
            "OPENTP_MATCH {}",
            json!({"case":scenario,"keys":size,"loadFixtureMs":loaded.as_millis(),
            "prepareUs":prepared.as_micros(),"meanBytes":rows.iter().map(Vec::len).sum::<usize>()/rows.len(),
            "p50Candidates":candidates[499],"p95Candidates":candidates[949],
            "linear":rates[0],"index":rates[1],"compact":rates[2],"parse":rates[3]})
        );
    }
}
