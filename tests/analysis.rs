mod support;
use opentp::model::{array, entries, strings, text};
use serde_json::{Value, json};
use std::fs;
use support::*;

#[test]
fn hit_contract_from_stdin_and_file() {
    use sha2::{Digest, Sha256};
    let spec: Value = serde_json::from_str(include_str!("data/analysis.json")).unwrap();
    let digest = Sha256::digest(include_bytes!("data/spec-2026-11.json"));
    assert_eq!(format!("{digest:x}"), spec["source"]["sha256"]);
    for (group, variants) in [("match", false), ("matchVariants", true)] {
        for row in array(&spec[group]) {
            let id = text(&spec["source"][text(&row["plan"])]);
            let dir = fixture(id);
            let hit = array(&case(id)["expect"]["hits"])
                .iter()
                .find(|h| h["name"] == row["case"])
                .unwrap();
            let raw = hit["hit"].to_string();
            fs::write(dir.path().join("input.json"), &raw).unwrap();
            for name in ["-", "input.json"] {
                let mut args = vec!["match", name, "--json", "--target", text(&hit["target"])];
                args.extend(strings(&row["args"]));
                let code = row["exit"].as_i64().unwrap() as i32;
                let (out, err) = invoke(dir.path(), &args, raw.as_bytes(), code);
                if code == 2 {
                    assert!(err.contains("target") && err.contains("ios"));
                    continue;
                }
                let result: Value = serde_json::from_str(&out).unwrap();
                for k in [
                    "outcome",
                    "recognizedKeys",
                    "validKeys",
                    "historicalOnly",
                    "expectationMet",
                ] {
                    if row.get(k).is_some() {
                        assert_eq!(result[k], row[k], "{row} {k} {result}");
                    }
                }
                let matches = array(&result["matches"]);
                for (ver, count) in entries(&row["extraCounts"]) {
                    assert_eq!(
                        matches.iter().find(|m| m["version"] == *ver).unwrap()["extraCount"],
                        *count
                    );
                }
                if !variants {
                    for key in ["recognized", "valid"] {
                        let mut actual = matches
                            .iter()
                            .filter(|m| key == "recognized" || m["validation"] == "valid")
                            .map(|m| json!([m["key"], m["version"]]))
                            .collect::<Vec<_>>();
                        let mut expected = array(&hit[key]).to_vec();
                        actual.sort_by_key(Value::to_string);
                        expected.sort_by_key(Value::to_string);
                        assert_eq!(actual, expected, "{row}");
                    }
                }
            }
        }
    }
}

#[test]
fn resolved_export_is_compact_and_the_full_export_keeps_history() {
    let dir = fixture("recognizedHits");
    let p = dir.path();
    let data = run(p, &["generate", "json"], 0);
    let yaml = invoke(p, &["generate", "yaml"], &[], 0).0;
    assert_eq!(opentp::parser::parse(&yaml).unwrap().value, data);
    assert_eq!(data["info"]["title"], "Review");
    assert_eq!(data.as_object().unwrap().len(), 3);
    let login = &data["events"][0];
    assert_eq!(login["taxonomy"], json!({"area":"auth","name":"login"}));
    assert_eq!(login["payload"]["web"]["version"], "v2");
    assert_eq!(
        login["payload"]["web"]["fields"]["method"],
        json!({"type":"string","required":false,"enum":["email","google"]})
    );
    assert_eq!(
        login["payload"]["web"]["fields"]["event_name"]["required"],
        true
    );
    assert_eq!(
        data["events"][1]["payload"]["web"].get("version"),
        Some(&Value::Null)
    );
    assert!(login.get("effectivePayload").is_none());
    let full = run(p, &["generate", "json", "--full"], 0);
    assert!(full["events"][0]["effectivePayload"]["web"]["versions"]["v1"].is_object());
    assert_eq!(
        run(p, &["generate", "json", "--taxonomy", "area=missing"], 0)["events"],
        json!([])
    );
}

fn update(p: &std::path::Path, file: &str, mut change: impl FnMut(&mut Value)) {
    let path = p.join(file);
    let mut doc: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    change(&mut doc);
    fs::write(path, doc.to_string()).unwrap();
}
const EVENT: &str = "events/auth/login.yaml";
const ROOT: &str = "opentp.yaml";
fn check_hit(p: &std::path::Path, value: Value, code: i32) -> Value {
    let (out, err) = invoke(
        p,
        &["match", "--json", "--verbose", "-"],
        value.to_string().as_bytes(),
        code,
    );
    assert!(!format!("{out}{err}").contains("TOKEN_MUST_NOT_LEAK"));
    serde_json::from_str(&out).unwrap()
}

#[test]
fn overlap_replays_every_version_and_respects_the_filter_from_both_sides() {
    let base = fixture("recognizedHits");
    assert_eq!(
        run(base.path(), &["overlap", "--json"], 0)["pairs"],
        json!([])
    );
    let dir = fixture("widenedHits");
    let p = dir.path();
    let expected: Value = serde_json::from_str(include_str!("data/analysis.json")).unwrap();
    let expected = &expected["overlap"];
    for key in ["auth::login", "auth::partner"] {
        let out = run(
            p,
            &["overlap", "--json", "--event", key, "--target", "web"],
            0,
        );
        let pair = &out["pairs"][0];
        assert_eq!(pair["keys"], expected["keyPair"]);
        assert_eq!(pair["files"], json!([EVENT, "events/auth/partner.yaml"]));
        assert_eq!(out["keyPairs"], 1);
        assert_eq!(out["versionPairs"], 2);
        for (i, row) in array(&pair["relations"]).iter().enumerate() {
            assert_eq!(row["versions"], expected["headVersions"][i]);
            assert_eq!(row["kind"], expected["kind"]);
            assert_eq!(row["broader"], expected["broader"]);
            assert_eq!(row["example"], expected["recognitionExample"]);
            assert_eq!(row["validation"], json!(["invalid", "invalid"]));
            let missing = if i == 0 {
                json!(["user_id"])
            } else {
                json!(["user_id", "session_id"])
            };
            assert_eq!(row["missingRequired"], json!([missing, ["user_id"]]));
            let hit = check_hit(p, row["example"].clone(), 1);
            assert_eq!(hit["outcome"], "ambiguous");
            assert_eq!(hit["validKeys"], 0);
            let versions = array(&hit["matches"])
                .iter()
                .map(|m| json!([m["key"], m["version"]]))
                .collect::<Vec<_>>();
            assert_eq!(json!(versions), expected["exampleRecognized"]);
        }
    }
    let out = run(p, &["overlap", "--current-only", "--json"], 0);
    assert_eq!(out["versionPairs"], 1);
    assert_eq!(
        out["pairs"][0]["relations"][0]["versions"],
        expected["currentVersions"][0]
    );
    fs::write(
        p.join("opentp.cli.yaml"),
        "opentp: 2026-11\nchecks: {severity: {overlap: error}}\n",
    )
    .unwrap();
    run(p, &["validate", "--json"], 1);
    assert_eq!(run(p, &["overlap", "--json"], 0)["keyPairs"], 1);
    invoke(p, &["overlap", "--event", "nope"], &[], 2);
}

fn duplicate(p: &std::path::Path, key: &str) {
    fs::copy(p.join(EVENT), p.join(format!("events/auth/{key}.yaml"))).unwrap();
    update(p, &format!("events/auth/{key}.yaml"), |v| {
        v["event"]["key"] = json!(key);
        v["event"].as_object_mut().unwrap().remove("aliases");
    });
}

#[test]
fn aliases_summaries_and_suppression_do_not_change_membership() {
    let dir = fixture("uniqueAlias");
    let p = dir.path();
    let ok = invoke(
        p,
        &["match", "--expect", "old::auth", "--json", "-"],
        br#"{"code":"login"}"#,
        0,
    )
    .0;
    assert_eq!(
        serde_json::from_str::<Value>(&ok).unwrap()["expectationMet"],
        true
    );
    for i in 0..22 {
        duplicate(p, &format!("z{i}"));
    }
    let out = run(p, &["overlap", "--event", "old::auth", "--json"], 0);
    assert_eq!(out["keyPairs"], 22);
    assert!(array(&out["pairs"]).iter().all(|r| r["summarized"] == true));
    update(p, EVENT, |v| {
        v["event"]["ignore"] = json!([{"path":"overlap","reason":"known"}])
    });
    let out = run(p, &["overlap", "--event", "old::auth", "--json"], 0);
    assert_eq!(out["keyPairs"], 22);
    assert!(
        array(&out["pairs"])
            .iter()
            .all(|r| r["suppressedBy"] == json!(["ignore"]))
    );
    assert_eq!(
        check_hit(p, json!({"code":"login"}), 1)["recognizedKeys"],
        23
    );
}

#[test]
fn optional_terms_bridge_missing_or_null_but_not_empty_strings() {
    let d = fixture("baseline");
    let p = d.path();
    duplicate(p, "other");
    for (file, value) in [(EVENT, "a"), ("events/auth/other.yaml", "b")] {
        update(p, file, |v| {
            v["event"]["payload"]["schema"]["code"] = json!({"enum":[value]})
        });
    }
    let out = run(p, &["overlap", "--json"], 0);
    let row = &out["pairs"][0]["relations"][0];
    assert_eq!(row["example"], json!({}));
    assert_eq!(row["constraints"][0]["shared"], json!([null]));
    assert_eq!(
        check_hit(p, json!({"code":null}), 1)["outcome"],
        "ambiguous"
    );
    assert_eq!(check_hit(p, json!({"code":""}), 1)["outcome"], "unmatched");
    update(p, ROOT, |v| {
        v["spec"]["events"]["payload"]["schema"]["code"]["required"] = true.into()
    });
    assert_eq!(run(p, &["overlap", "--json"], 0)["keyPairs"], 0);
}

#[test]
fn typed_dictionary_and_items_are_expanded_and_checked_without_coercion() {
    let d = fixture("compatibleDictionary");
    let p = d.path();
    assert_eq!(check_hit(p, json!({"code":1}), 0)["outcome"], "matched");
    for val in [json!("1"), json!(false), Value::Null, json!(0)] {
        assert_eq!(check_hit(p, json!({"code":val}), 1)["outcome"], "unmatched");
    }
    let export = run(p, &["generate", "json"], 0);
    assert_eq!(
        export["events"][0]["payload"]["web"]["fields"]["code"]["enum"],
        json!([1, 2])
    );
    let d = fixture("arrayDict");
    let p = d.path();
    // The conformance fixture deliberately has incompatible types.
    update(p, "dict/codes.yaml", |v| {
        v["dict"] = json!({"type":"integer","values":[1,2]})
    });
    update(p, ROOT, |v| {
        let f = &mut v["spec"]["events"]["payload"]["schema"]["code"];
        f["uniqueItems"] = true.into();
        f["minItems"] = 2.into();
        f["items"]["checks"] = json!({"custom-rule":true});
    });
    let r = check_hit(p, json!({"code":[1,1,3,null]}), 1);
    let m = &r["matches"][0];
    assert_eq!(m["validation"], "invalid");
    assert_eq!(m["issues"][0]["code"], "uniqueItems");
    assert_eq!(m["issues"][1]["segments"], json!(["code", 2]));
    assert_eq!(m["issues"][2]["segments"], json!(["code", 3]));
    assert_eq!(m["skippedChecks"][0]["segments"], json!(["code", 0]));
    assert_eq!(
        check_hit(p, json!({"code":[1,2]}), 1)["outcome"],
        "incomplete"
    );
    assert_eq!(check_hit(p, json!({"code":[]}), 1)["outcome"], "invalid");
    assert_eq!(
        run(p, &["generate", "json"], 0)["events"][0]["payload"]["web"]["fields"]["code"]["items"]
            ["enum"],
        json!([1, 2])
    );
    update(p, EVENT, |v| {
        v["event"]["payload"]["schema"]["code"]["value"] = json!([1, 2])
    });
    assert_eq!(
        check_hit(p, json!({"code":[2,1]}), 1)["outcome"],
        "unmatched"
    );
    duplicate(p, "same");
    assert_eq!(
        run(p, &["overlap", "--json"], 0)["pairs"][0]["relations"][0]["example"]["code"],
        json!([1, 2])
    );
}

#[test]
fn strict_input_privacy_and_usage() {
    let dir = fixture("baseline");
    let p = dir.path();
    for bad in [
        br#"{"TOKEN_MUST_NOT_LEAK":1,"TOKEN_MUST_NOT_LEAK":0}"#.as_slice(),
        br#"{"TOKEN_MUST_NOT_LEAK":9007199254740993}"#,
        b"{TOKEN_MUST_NOT_LEAK",
        b"\xff",
    ] {
        let (_, err) = invoke(p, &["match", "--verbose", "--json", "-"], bad, 2);
        assert!(!err.contains("TOKEN_MUST_NOT_LEAK"));
    }
    for args in [
        "match",
        "match hit-missing",
        "match - --expect typo",
        "match - --event login",
        "match - --target web --target web",
        "overlap --fail-on overlap",
        "overlap --target unknown",
        "diff --base x --base-dir y",
        "diff --fail-on overlap",
        "diff --json --format markdown",
        "generate ts --full",
        "serve --port 65536",
        "serve --json",
    ] {
        invoke(p, &args.split_whitespace().collect::<Vec<_>>(), b"{}", 2);
    }
    fs::write(p.join("-hit"), r#"{"code":"login"}"#).unwrap();
    assert_eq!(
        run(p, &["match", "--json", "--", "-hit"], 0)["outcome"],
        "matched"
    );
    let wrapped = check_hit(p, json!({"payload":{"code":"login"}}), 1);
    assert_eq!(wrapped["outcome"], "unmatched");
    assert!(wrapped["hint"].is_string());
    update(p, ROOT, |v| {
        v["spec"]["events"]["payload"]["targets"]["all"] = json!(["web", "ios"])
    });
    invoke(p, &["match", "-"], b"{}", 2);
    let scoped = run(p, &["generate", "json", "--target", "web"], 0);
    assert_eq!(array(&scoped["events"]).len(), 1);
    assert!(scoped["events"][0]["payload"].get("ios").is_none());
}

fn settings(p: &std::path::Path, value: Value) {
    fs::write(p.join("opentp.cli.yaml"), value.to_string()).unwrap();
}

#[test]
fn checks_preserve_local_failures_and_report_unavailable_rules_without_io() {
    let dir = fixture("baseline");
    let p = dir.path();
    let trap = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    trap.set_nonblocking(true).unwrap();
    let url = format!("http://{}/DO_NOT_DISCLOSE", trap.local_addr().unwrap());
    settings(
        p,
        json!({"opentp":"2026-11","checks":{"bindings":{
        "remote":{"webhook":{"url":url,"timeout":100}},
        "prefix":{"rule":"starts-with","params":"A"}
    }},"generate":{"run":[{"generator":"json","output":"must-not-write.json"}]}}),
    );
    update(p, ROOT, |v| {
        v["spec"]["checks"] = json!({"not-empty":{"pattern":"^[A-Z]+$"}});
        v["spec"]["events"]["payload"]["schema"]["phrase"] = json!({
            "type":"string","checks":{"not-empty":true,"min-length":3,"prefix":true,"remote":true,"other":true,"disabled":false}
        });
        v["spec"]["events"]["payload"]["schema"]["flag"] = json!({"type":"boolean"});
    });
    update(p, EVENT, |v| {
        let schema = &mut v["event"]["payload"]["schema"];
        schema["phrase"] = json!({});
        schema["flag"] = json!({"required":true});
    });
    let bad = check_hit(p, json!({"code":"login","flag":false,"phrase":"a"}), 1);
    let r = &bad["matches"][0];
    assert_eq!(bad["outcome"], "invalid");
    assert_eq!(
        array(&r["issues"])
            .iter()
            .map(|v| text(&v["id"]))
            .collect::<Vec<_>>(),
        ["not-empty", "min-length", "prefix"]
    );
    assert_eq!(
        array(&r["skippedChecks"])
            .iter()
            .map(|v| text(&v["id"]))
            .collect::<Vec<_>>(),
        ["remote", "other"]
    );
    let partial = check_hit(p, json!({"code":"login","flag":false,"phrase":"ABC"}), 1);
    assert_eq!(partial["outcome"], "incomplete");
    let missing = check_hit(p, json!({"code":"login","phrase":"ABC"}), 1);
    assert_eq!(missing["outcome"], "invalid");
    assert_eq!(
        missing["matches"][0]["issues"][0],
        json!({"code":"required","segments":["flag"]})
    );
    let private = check_hit(p, json!({"code":"login","phrase":"TOKEN_MUST_NOT_LEAK"}), 1);
    assert_eq!(private["matches"][0]["validation"], "invalid");
    let valid = check_hit(
        p,
        json!({"code":"login","flag":false,"out_of_plan":"TOKEN_MUST_NOT_LEAK"}),
        0,
    );
    assert_eq!(valid["matches"][0]["extraCount"], 1);
    let exported = run(p, &["generate", "json"], 0);
    assert_eq!(
        exported["checks"],
        json!({"not-empty":{"pattern":"^[A-Z]+$"}})
    );
    assert!(!exported.to_string().contains("DO_NOT_DISCLOSE"));
    duplicate(p, "other");
    for args in [
        vec!["overlap", "--json"],
        vec!["diff", "--base-dir", ".", "--json"],
    ] {
        let (output, logs) = invoke(p, &args, &[], 0);
        assert!(!format!("{output}{logs}").contains("DO_NOT_DISCLOSE"));
    }
    assert!(matches!(trap.accept(),Err(e) if e.kind()==std::io::ErrorKind::WouldBlock));
    assert!(!p.join("must-not-write.json").exists());
}

#[test]
fn sensitive_required_values_are_not_replayable_and_boolean_identity_is_typed() {
    let dir = fixture("baseline");
    let p = dir.path();
    update(p, ROOT, |v| {
        v["spec"]["events"]["payload"]["schema"]["flag"] = json!({"type":"boolean"})
    });
    update(p, EVENT, |v| {
        let schema = &mut v["event"]["payload"]["schema"];
        schema["code"] = json!({"value":"PERSONAL_DATA_MARKER","pii":{"kind":"identifier"}});
        schema["flag"] = json!({"value":false});
    });
    duplicate(p, "other");
    let overlap = run(p, &["overlap", "--json"], 0);
    let pair = &overlap["pairs"][0]["relations"][0];
    assert_eq!(pair["redacted"], true);
    assert_eq!(pair["replayable"], false);
    assert!(pair["example"].is_null());
    assert!(!overlap.to_string().contains("PERSONAL_DATA_MARKER"));
    assert!(
        !invoke(p, &["overlap"], &[], 0)
            .0
            .contains("PERSONAL_DATA_MARKER")
    );
    for (flag, n) in [
        (json!(false), 2),
        (json!("false"), 0),
        (json!(0), 0),
        (Value::Null, 0),
    ] {
        let r = check_hit(p, json!({"code":"PERSONAL_DATA_MARKER","flag":flag}), 1);
        assert_eq!(r["recognizedKeys"], n);
    }
}

#[test]
fn published_profiles_keep_named_versions_and_replacement_policy_separate() {
    for profile in ["2026-09", "2026-11"] {
        let dir = fixture("versionSentinel");
        let p = dir.path();
        for path in [ROOT, EVENT] {
            update(p, path, |v| v["opentp"] = profile.into());
        }
        let named = "__unversioned__";
        let result = check_hit(p, json!({"code":"new"}), 0);
        assert_eq!(result["matches"][0]["version"], named);
        assert_eq!(
            run(p, &["generate", "json"], 0)["events"][0]["payload"]["web"]["version"],
            named
        );
        duplicate(p, "next");
        update(p, EVENT, |v| {
            v["event"]["lifecycle"] = json!({"status":"deprecated","replacedBy":"next"})
        });
        let pair = run(p, &["overlap", "--json"], 0);
        let expected = if profile == "2026-09" {
            json!(["replacement"])
        } else {
            json!([])
        };
        assert_eq!(pair["pairs"][0]["suppressedBy"], expected);
        assert_eq!(check_hit(p, json!({"code":"new"}), 1)["recognizedKeys"], 2);
        let reported = run(p, &["validate", "--json"], 0);
        assert_eq!(
            array(&reported["warnings"])
                .iter()
                .any(|w| w["rule"] == "overlap"),
            profile == "2026-11"
        );
        settings(
            p,
            json!({"opentp":profile,"checks":{"severity":{"overlap":"off"}}}),
        );
        let pair = run(p, &["overlap", "--json", "--current-only"], 0);
        assert_eq!(pair["versionPairs"], 1);
        assert!(array(&pair["pairs"][0]["suppressedBy"]).contains(&json!("severityOff")));
        settings(
            p,
            json!({"opentp":profile,"checks":{"severity":{"overlap":"error"}}}),
        );
        assert_eq!(run(p, &["overlap", "--json"], 0)["versionPairs"], 2);
        if profile == "2026-11" {
            invoke(p, &["validate"], &[], 1);
        }
    }
}

#[test]
fn configured_runs_export_both_views_and_reject_invalid_resolved_plans_before_writes() {
    let dir = fixture("recognizedHits");
    let p = dir.path();
    let mut config = json!({"opentp":"2026-11","generate":{"run":[
        {"generator":"json","full":true,"output":"full.json"},
        {"generator":"yaml","full":false,"target":"web","output":"current.yaml"}
    ]}});
    settings(p, config.clone());
    invoke(p, &["generate"], &[], 0);
    let load = |name: &str| {
        opentp::parser::parse(&fs::read_to_string(p.join(name)).unwrap())
            .unwrap()
            .value
    };
    assert_eq!(
        load("full.json"),
        run(p, &["generate", "json", "--full"], 0)
    );
    assert_eq!(
        load("current.yaml"),
        run(p, &["generate", "json", "--target", "web"], 0)
    );
    config["generate"]["run"][0]["full"] = json!("yes");
    settings(p, config);
    invoke(p, &["generate"], &[], 2);
    let dir = fixture("baseline");
    let p = dir.path();
    for file in [ROOT, EVENT] {
        update(p, file, |v| v["opentp"] = json!("2026-09"));
    }
    update(p, EVENT, |v| {
        v["event"]["payload"]["schema"]["unknown"] = json!({})
    });
    settings(
        p,
        json!({"opentp":"2026-09","generate":{"run":[
            {"generator":"json","full":true,"output":"first.json"},{"generator":"yaml","output":"second.yaml"}
        ]}}),
    );
    for args in [
        vec!["generate", "json"],
        vec!["generate", "yaml"],
        vec!["generate"],
    ] {
        let (out, err) = invoke(p, &args, &[], 1);
        assert!(out.is_empty() && err.contains("unknown"));
    }
    assert!(!p.join("first.json").exists() && !p.join("second.yaml").exists());
}

#[test]
fn every_reported_direction_and_witness_agrees_with_a_finite_hit_space() {
    // All literals plus a representative outside the set, missing and null.
    // These masks are independent of the resolver and the inverted index.
    let hits = [
        json!({"code":"a"}),
        json!({"code":"b"}),
        json!({"code":"c"}),
        json!({"code":"other"}),
        json!({}),
        json!({"code":null}),
    ];
    let variants = [
        (json!({"value":"a"}), 0b000001u8),
        (json!({"enum":["a","b"],"required":true}), 0b000011),
        (json!({"enum":["b","c"]}), 0b110110),
        (json!({"enum":["a"]}), 0b110001),
        (json!({"enum":["c"],"required":true}), 0b000100),
        (json!({}), 0b111111),
        (json!({"required":true}), 0b111111),
    ];
    let dir = fixture("baseline");
    let p = dir.path();
    fs::remove_file(p.join(EVENT)).unwrap();
    let mut masks = std::collections::BTreeMap::new();
    for i in 0..variants.len() {
        let key = format!("event{i}");
        let mut event = case("baseline")["files"][EVENT].clone();
        event["event"]["key"] = json!(key);
        let mut payload = json!({"current":"v2"});
        for (version, j) in [("v1", i), ("v2", (i * 3 + 2) % variants.len())] {
            payload[version] = json!({"schema":{"code":variants[j].0}});
            masks.insert((key.clone(), version.to_string()), variants[j].1);
        }
        event["event"]["payload"] = payload;
        fs::write(p.join(format!("events/auth/{key}.yaml")), event.to_string()).unwrap();
    }
    let mut all = std::collections::BTreeSet::new();
    for (i, hit) in hits.iter().enumerate() {
        let result = check_hit(p, hit.clone(), 1);
        let actual: std::collections::BTreeSet<_> = array(&result["matches"])
            .iter()
            .map(|m| (text(&m["key"]).to_owned(), text(&m["version"]).to_owned()))
            .collect();
        let wanted = masks
            .iter()
            .filter(|(_, mask)| **mask & (1 << i) != 0)
            .map(|(k, _)| k.clone())
            .collect();
        assert_eq!(actual, wanted);
        for x in &actual {
            for y in &actual {
                if x.0 < y.0 {
                    all.insert((x.clone(), y.clone()));
                }
            }
        }
    }
    let data = run(p, &["overlap", "--json"], 0);
    for pair in array(&data["pairs"]) {
        for r in array(&pair["relations"]) {
            let at = |i: usize| {
                (
                    text(&pair["keys"][i]).to_owned(),
                    text(&r["versions"][i]).to_owned(),
                )
            };
            let (x, y) = (at(0), at(1));
            let (a, b) = (masks[&x], masks[&y]);
            assert!(all.remove(&(x.clone(), y.clone())));
            let shared = a & b;
            let (kind, broader) = if a == b {
                ("identical", None)
            } else if shared == a {
                ("contains", Some(&y.0))
            } else if shared == b {
                ("contains", Some(&x.0))
            } else {
                ("overlaps", None)
            };
            assert_eq!(r["kind"], kind);
            assert_eq!(r["broader"], json!(broader));
            let witness = hits.iter().position(|v| v == &r["example"]).unwrap();
            assert_ne!(shared & (1 << witness), 0);
            assert_eq!(r["example"].get("code").is_none(), shared & 0b110000 != 0);
        }
    }
    assert!(all.is_empty());
}

#[cfg(not(feature = "embed-ui"))]
#[test]
fn native_development_binary_explains_how_to_build_the_reference() {
    let dir = fixture("baseline");
    let (_, msg) = invoke(dir.path(), &["serve", "--port", "0"], &[], 2);
    for term in ["npm ci", "npm run build", "--features embed-ui"] {
        assert!(msg.contains(term));
    }
}

#[test]
fn export_keeps_typed_path_captures_and_fragments_separate_from_logical_fields() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/coverage-valid");
    let args = [
        "generate",
        "json",
        "--taxonomy",
        "priority_level=2",
        "--target",
        "web",
    ];
    let result = run(&dir, &args, 0);
    let yaml = invoke(
        &dir,
        &[
            "generate",
            "yaml",
            "--taxonomy",
            "priority_level=2",
            "--target",
            "web",
        ],
        &[],
        0,
    )
    .0;
    assert_eq!(opentp::parser::parse(&yaml).unwrap().value, result);
    let event = array(&result["events"])
        .iter()
        .find(|e| e["taxonomy"]["event"] == "login_button_click")
        .unwrap();
    let t = &event["taxonomy"];
    assert_eq!(t["priority_level"], 2);
    assert_eq!(t["is_internal"], false);
    assert_eq!(t["area"], "auth");
    assert_eq!(t["verb"], "click");
    assert_eq!(t["object"], "login button");
    assert_eq!(t["action_detail"], "click::login button");
    assert!(event["payload"]["web"]["fields"].get("verb").is_none());
    assert!(event["payload"].get("ios").is_none());
}
