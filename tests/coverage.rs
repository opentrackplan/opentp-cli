//! Public CLI contract for the processed-hit reader. No external services.
#[allow(dead_code)]
mod support;
use opentp::model::array;
use serde_json::{Value, json};
use std::{fs, path::Path};
use support::invoke;

const SILVER: &str = include_str!("data/silver/silver.jsonl");
const SETTINGS: &str = include_str!("data/silver/coverage.example.yaml");
fn copy_profile(from: &Path, to: &Path, profile: &str) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let out = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_profile(&path, &out, profile);
        } else if path.extension().is_some_and(|ext| ext == "yaml") {
            let mut s = fs::read_to_string(path)
                .unwrap()
                .replace("2026-11", profile);
            if profile == "2026-09" {
                s = s.replace("\nevent:\n", "\nevent:\n  taxonomy: {}\n");
            }
            fs::write(out, s).unwrap();
        }
    }
}
fn fixture(profile: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy_profile(Path::new("tests/data/silver/plan"), dir.path(), profile);
    fs::write(
        dir.path().join("opentp.cli.yaml"),
        SETTINGS.replace("2026-11", profile),
    )
    .unwrap();
    fs::write(dir.path().join("silver.jsonl"), SILVER).unwrap();
    dir
}

fn read(root: &Path, args: &[&str], input: &[u8]) -> Value {
    let mut params = vec!["coverage", "--json"];
    params.extend_from_slice(args);
    let (out, err) = invoke(root, &params, input, 0);
    for marker in ["NEVER_RETURN_THIS", "session-a", "user-c", "SECRET_MARKER"] {
        assert!(!out.contains(marker) && !err.contains(marker));
    }
    assert_eq!(out.lines().count(), 1);
    let r: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(r["reportVersion"], 1);
    for t in std::iter::once(&r["traffic"])
        .chain(array(&r["targetTraffic"]).iter().map(|t| &t["traffic"]))
    {
        let n = |key: &str| t[key].as_u64().unwrap();
        assert_eq!(
            n("records"),
            n("malformed") + n("unrouted") + n("evaluated")
        );
        assert_eq!(
            n("evaluated"),
            n("matched") + n("invalid") + n("incomplete") + n("ambiguous") + n("unmatched")
        );
        assert_eq!(
            n("matched"),
            n("matchedCurrent") + n("matchedHistoricalOnly")
        );
        assert!(n("eligibleCurrent") <= n("matchedCurrent"));
    }
    r
}

#[test]
fn file_stdin_and_configured_source_match_the_reviewed_contract() {
    let expected: Value = serde_json::from_str(include_str!("data/silver/expected.json")).unwrap();
    for profile in ["2026-11", "2026-09"] {
        let dir = fixture(profile);
        let root = dir.path();
        for args in [&[][..], &["silver.jsonl"], &["--source", "sample"], &["-"]] {
            let r = read(
                root,
                args,
                if args == ["-"] {
                    SILVER.as_bytes()
                } else {
                    &[]
                },
            );
            for key in ["traffic", "coverage", "observedOverlaps"] {
                assert_eq!(r[key], expected[key], "{key} in {profile}");
            }
            let rows = array(&r["events"]);
            let pairs = |k: &str, v: Value| {
                rows.iter()
                    .filter(|e| e["eligible"] == true && e[k] == v)
                    .map(|e| json!([e["key"], e["target"]]))
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                json!(pairs("covered", json!(true))),
                expected["coveredPairs"]
            );
            assert_eq!(
                json!(pairs("recognizedHits", json!(0))),
                expected["unseenPairs"]
            );
            assert_eq!(r["plan"]["opentp"], profile);
            assert_eq!(r["run"]["complete"], true);
            assert_eq!(r["run"]["stopReason"], "exhausted");
            assert_eq!(r["source"]["linesRead"], 16);
            assert_eq!(r["diagnostics"]["excludedPairs"], 1);
            assert_eq!(r["diagnostics"]["unseenPairs"], 1);
            assert_eq!(r["rates"]["events"], 0.5);
            assert_eq!(r["rates"]["sourceYield"], 5.0 / 16.0);
            let login = &rows[0];
            assert_eq!(login["key"], "auth::login");
            assert_eq!(login["currentHits"], 2);
            assert_eq!(login["historicalOnlyHits"], 1);
            assert_eq!(login["versions"][0]["valid"], 3);
            assert_eq!(login["versions"][0]["deprecated"], true);
            assert_eq!(login["versions"][1]["valid"], 2);
            assert_eq!(login["versions"][1]["current"], true);
            assert!(login["lastCoveredAt"].as_str().unwrap().ends_with('Z'));
        }
        let (text, _) = invoke(root, &["coverage"], &[], 0);
        for phrase in [
            "16 records",
            "3/6",
            "4/9",
            "1 never recognized",
            "Uncovered",
            "Observed overlap",
            "1 hit\n",
        ] {
            assert!(text.contains(phrase), "{text}");
        }
    }
}

#[test]
fn route_is_literal_or_static_and_never_rewrites_the_hit() {
    let dir = fixture("2026-11");
    let root = dir.path();
    let data = r#"{"x.y":"Web","event_name":"pay","kind":"normal"}
{"x.y":"web","event_name":"pay","kind":"normal"}
{"x.y":null}
{"x.y":0}
{"x.y":false}
{"x":{"y":"web"}}
{"x.y":"WEB"}
{"x.y":"SECRET_MARKER"}
{"x.y":""}"#;
    fs::write(
        root.join("opentp.cli.yaml"),
        SETTINGS
            .replace("field: platform", "field: x.y")
            .replace("web: web", "web: web, Web: web"),
    )
    .unwrap();
    let r = read(root, &["-"], data.as_bytes());
    assert_eq!(
        r["diagnostics"]["reasons"],
        json!({"missingTarget":1,"nullTarget":1,"invalidTargetType":2,"unmappedTarget":3})
    );
    assert_eq!(r["traffic"]["matched"], 2);
    assert_eq!(r["coverage"]["pairs"]["eligible"], 9);
    assert_eq!(r["targetTraffic"][0]["traffic"]["records"], 0);
    let fixed = read(root, &["-", "--target", "web"], data.as_bytes());
    assert_eq!(fixed["traffic"]["evaluated"], 9);
    assert_eq!(fixed["coverage"]["pairs"]["eligible"], 3);
    assert_eq!(fixed["source"]["targets"], json!(["web"]));
    for args in [
        &["coverage", "-", "--target", "mobile"],
        &["coverage", "-", "--target", "unknown"],
    ] {
        invoke(root, args, &[], 2);
    }
    fs::write(
        root.join("opentp.cli.yaml"),
        SETTINGS.replace("web: web", "web: mobile"),
    )
    .unwrap();
    invoke(root, &["coverage", "-"], &[], 2);
}

#[test]
fn framing_handles_boundaries_without_retaining_bad_lines() {
    let dir = fixture("2026-11");
    let max = 1024 * 1024;
    let valid = r#"{"platform":"web","event_name":"pay","kind":"normal","other":"雪"}"#;
    let mut input = b"  \r\n\n\t\n".to_vec();
    for size in [max - 1, max, max + 1, 3 * max + 1] {
        input.extend_from_slice(valid.as_bytes());
        input.resize(input.len() + size - valid.len(), b' ');
        input.extend_from_slice(b"\r\n");
    }
    input.extend_from_slice(b"null\n[1]\n{bad}\n\xff\n");
    for invalid in [
        r#"{"a":{"b":true,"\u0062":false}}"#,
        r#"{"n":9007199254740993}"#,
        r#"{"SECRET_MARKER": "#,
    ] {
        input.extend_from_slice(invalid.as_bytes());
        input.push(b'\n');
    }
    for depth in [63, 64, 65] {
        input.extend(
            format!(
                "{{\"a\":{}1{}}}\n",
                "[".repeat(depth - 1),
                "]".repeat(depth - 1)
            )
            .as_bytes(),
        );
    }
    input.extend_from_slice(valid.as_bytes());
    let r = read(dir.path(), &["-"], &input);
    assert_eq!(r["diagnostics"]["blankLines"], 3);
    assert_eq!(r["source"]["linesRead"], 18);
    assert_eq!(
        r["diagnostics"]["reasons"],
        json!({"invalidJson":8,"oversize":2,"missingTarget":2})
    );
    assert_eq!(r["traffic"]["matched"], 3);
    assert_eq!(r["traffic"]["records"], 15);
}

#[test]
fn empty_and_sample_inputs_never_claim_complete_coverage() {
    let dir = fixture("2026-11");
    let empty = read(dir.path(), &["-"], b"");
    assert_eq!(empty["run"]["noData"], true);
    assert_eq!(empty["source"]["linesRead"], 0);
    assert_eq!(empty["rates"]["events"], 0.0);
    assert!(empty["rates"]["matched"].is_null());
    assert!(empty["rates"]["sourceYield"].is_null());
    let sample = read(dir.path(), &["-", "--limit", "2"], b"\n[1]\n{}\nnot_json\n");
    assert_eq!(sample["traffic"]["records"], 2);
    assert_eq!(sample["traffic"]["unrouted"], 1);
    assert_eq!(sample["traffic"]["malformed"], 1);
    assert_eq!(sample["source"]["linesRead"], 3);
    assert_eq!(sample["run"]["limited"], true);
    assert_eq!(sample["run"]["complete"], false);
    assert_eq!(sample["run"]["stopReason"], "limit");
}

#[test]
fn reject_conflicting_options_and_unsafe_named_sources_before_reading() {
    let dir = fixture("2026-11");
    let root = dir.path();
    for args in [
        &["-", "--since", "1d"][..],
        &["--source", "bad"],
        &["--source", "sample", "-"],
        &["-", "--from", "earliest"],
        &["-", "--partitions", "0"],
        &["-", "--until", "0=2"],
        &["--follow"],
        &["--limit", "0"],
        &["--limit", "9007199254740992"],
        &["--limit", "1", "--limit", "2"],
        &["--workers", "0"],
        &["--workers", "33"],
        &["--window", "30s"],
        &["--checkpoint", "x"],
        &["--connections", "x"],
        &["-", "-"],
        &["--current-only"],
        &["--expect", "auth::login"],
        &["--bogus"],
    ] {
        let mut a = vec!["coverage"];
        a.extend_from_slice(args);
        invoke(root, &a, &[], 2);
    }
    for bad in ["../silver.jsonl", "-", "/absolute.jsonl"] {
        fs::write(
            root.join("opentp.cli.yaml"),
            SETTINGS.replace("./silver.jsonl", bad),
        )
        .unwrap();
        invoke(root, &["coverage"], &[], 2);
    }
    for bad in [
        SETTINGS.replace("type: jsonl", "type: arbitrary"),
        SETTINGS.replace("source: sample", "source: missing"),
        SETTINGS.replace("type: jsonl", "type: jsonl\n      sql: SELECT"),
        SETTINGS.replace("sample:", "1bad:"),
    ] {
        fs::write(root.join("opentp.cli.yaml"), bad).unwrap();
        invoke(root, &["coverage"], &[], 2);
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("silver.jsonl"), root.join("link.jsonl")).unwrap();
        fs::write(
            root.join("opentp.cli.yaml"),
            SETTINGS.replace("./silver.jsonl", "link.jsonl"),
        )
        .unwrap();
        invoke(root, &["coverage"], &[], 2);
    }
}

#[test]
fn broad_identity_and_multiple_versions_do_not_multiply_primary_credit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("events")).unwrap();
    fs::write(
        root.join("opentp.yaml"),
        json!({
            "opentp":"2026-11","info":{"title":"Broad","version":"1"},
            "spec":{"paths":{"events":{"root":"/events","template":"{name}.yaml"}},
                "events":{"taxonomy":{"name":{"type":"string","title":"Name"}},
                "payload":{"targets":{"all":["web"]},"schema":{"action":{"type":"string"}}}}}
        })
        .to_string(),
    )
    .unwrap();
    for n in 1..=33 {
        let payload = if n <= 2 {
            json!({"current":"v2","v1":{"schema":{"action":{}}},"v2":{"schema":{"action":{}}}})
        } else {
            json!({"schema":{"action":{}}})
        };
        let mut event = json!({"key":format!("key{n}"),"payload":payload});
        if n == 1 {
            event["lifecycle"] = json!({"status":"deprecated"});
        }
        fs::write(
            root.join(format!("events/key{n}.yaml")),
            json!({"opentp":"2026-11","event":event}).to_string(),
        )
        .unwrap();
        if !matches!(n, 1 | 3 | 32 | 33) {
            continue;
        }
        let r = read(root, &["-"], b"{\"unknown\":\"SECRET_MARKER\"}\n");
        assert_eq!(r["diagnostics"]["unconstrainedHits"], 1);
        assert_eq!(r["coverage"]["pairs"]["eligible"], n - 1);
        assert_eq!(r["coverage"]["events"]["covered"], 0);
        if n == 1 {
            assert!(r["rates"]["events"].is_null());
            assert!(r["rates"]["pairs"].is_null());
            assert_eq!(r["traffic"]["matchedCurrent"], 1);
            assert_eq!(r["traffic"]["eligibleCurrent"], 0);
        } else {
            assert_eq!(r["traffic"]["ambiguous"], 1);
            assert_eq!(r["traffic"]["matched"], 0);
            let versions: usize = array(&r["events"])
                .iter()
                .map(|row| {
                    assert_eq!(row["ambiguousHits"], 1);
                    assert_eq!(row["currentHits"], 0);
                    assert!(row["lastCoveredAt"].is_null());
                    array(&row["versions"])
                        .iter()
                        .filter(|v| v["valid"] == 1)
                        .count()
                })
                .sum();
            assert_eq!(versions, n + 2);
            let pairs = n * (n - 1) / 2;
            assert_eq!(
                array(&r["observedOverlaps"]).len(),
                if n <= 32 { pairs } else { 0 }
            );
            assert_eq!(r["diagnostics"]["detailTruncated"], n > 32);
            assert_eq!(
                r["diagnostics"]["omittedPairObservations"],
                if n <= 32 { 0 } else { pairs }
            );
        }
    }
}

#[test]
fn missing_permissions_and_invalid_profile_never_leak_or_touch_an_input() {
    let dir = fixture("2026-11");
    let root = dir.path();
    let cfg = root.join("opentp.cli.yaml");
    fs::write(&cfg,"opentp: 2026-11\ncoverage:\n  source: live\n  sources:\n    live: {type: kafka, connection: test, topic: silver.events}\n").unwrap();
    let outside = tempfile::tempdir().unwrap();
    let profile = outside.path().join("profiles.yaml");
    for options in [
        json!({"brokers":["remote.test:9092"],"security":"plaintext"}),
        json!({"brokers":["127.0.0.1:9092"],"security":"plaintext","usernameEnv":"USER","passwordEnv":"SECRET_MARKER"}),
        json!({"brokers":["127.0.0.1:9092"],"security":"tls","password":"SECRET_MARKER"}),
        json!({"brokers":["127.0.0.1:9092"],"security":"sasl_tls","mechanism":"scram_sha_256","usernameEnv":"OPENTP_COV_MISSING_USER","passwordEnv":"OPENTP_COV_MISSING_PASS"}),
        json!({"brokers":["127.0.0.1:9092"],"security":"tls","topics":["elsewhere"]}),
    ] {
        let mut test = json!({"type":"kafka","topics":["silver.events"]});
        test.as_object_mut()
            .unwrap()
            .extend(options.as_object().unwrap().clone());
        let contents = json!({"connections":{"test":test}}).to_string();
        fs::write(&profile, &contents).unwrap();
        let (_, err) = invoke(
            root,
            &[
                "coverage",
                "--target",
                "web",
                "--from",
                "earliest",
                "--connections",
                profile.to_str().unwrap(),
            ],
            &[],
            2,
        );
        assert!(!err.contains("SECRET_MARKER") && !err.contains("remote.test"));
        assert_eq!(fs::read_to_string(&profile).unwrap(), contents);
    }
    let (_, err) = invoke(
        root,
        &[
            "coverage",
            "--target",
            "web",
            "--from",
            "earliest",
            "--connections",
            "opentp.cli.yaml",
        ],
        &[],
        2,
    );
    assert!(err.contains("outside"));
    let (hit, _) = invoke(
        root,
        &["match", "-", "--json", "--target", "web"],
        br#"{"event_name":"pay","kind":"normal"}"#,
        0,
    );
    assert!(hit.contains("matched"));
}
