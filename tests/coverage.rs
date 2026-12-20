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
fn file_and_explicit_or_piped_stdin_match_the_reviewed_contract() {
    let expected: Value = serde_json::from_str(include_str!("data/silver/expected.json")).unwrap();
    for profile in ["2026-11", "2026-09"] {
        let dir = fixture(profile);
        let root = dir.path();
        for args in [
            &[][..],
            &["silver.jsonl"],
            &["-"],
            &["silver.jsonl", "--workers", "1"],
            &["-", "--workers", "4"],
        ] {
            let r = read(
                root,
                args,
                if args.is_empty() || args[0] == "-" {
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
        let (text, _) = invoke(root, &["coverage", "silver.jsonl"], &[], 0);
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
fn reject_conflicting_options_and_unknown_sources_before_reading() {
    let dir = fixture("2026-11");
    let root = dir.path();
    for args in [
        &["-", "--since", "1d"][..],
        &["--source", "bad"],
        &["--source", "sample", "-"],
        &["-", "--from", "earliest"],
        &["-", "--partitions", "0"],
        &["-", "--until", "0=2"],
        &["--follow", "--follow"],
        &["--metrics=invalid"],
        &["--metrics="],
        &["--metrics", "--metrics"],
        &["--metrics=127.0.0.1:65536"],
        &["--window", "61m"],
        &["--window", "90s"],
        &["--window", "1.5m"],
        &["--workers", "1", "--workers", "2"],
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
    for flag in [
        "--metrics",
        "--follow",
        "--target=web",
        "--window=1m",
        "--workers=1",
    ] {
        let (_, err) = invoke(root, &["serve", flag], &[], 2);
        assert!(err.contains("--coverage"));
    }
    for bad in [
        SETTINGS.replace("field: platform", "field: ''"),
        SETTINGS.replace("{web: web, android: android, ios: ios}", "{}"),
        SETTINGS.replace("target:", "command: cat\n  target:"),
        SETTINGS.replace("web: web", "web: ''"),
    ] {
        fs::write(root.join("opentp.cli.yaml"), bad).unwrap();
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
fn obsolete_inputs_fail_with_guidance_without_disclosing_settings() {
    let dir = fixture("2026-11");
    let root = dir.path();
    for args in [
        ["--source", "private"],
        ["--connections", "private"],
        ["--checkpoint", "private"],
    ] {
        let (_, err) = invoke(root, &["coverage", args[0], args[1]], &[], 2);
        assert!(err.contains("opentp coverage -") && !err.contains("private"));
    }
    for settings in [
        "source: SECRET_MARKER",
        "sources: {live: {type: kafka, topic: SECRET_MARKER}}",
        "sources: {live: {type: clickhouse, table: SECRET_MARKER}}",
        "sources: {named: {type: jsonl, file: SECRET_MARKER}}",
    ] {
        let contents = format!("opentp: 2026-11\ncoverage:\n  {settings}\n");
        let file = root.join("opentp.cli.yaml");
        fs::write(&file, &contents).unwrap();
        let (_, err) = invoke(root, &["coverage", "-"], &[], 2);
        assert!(err.contains("opentp coverage -"), "{err}");
        assert!(!err.contains("SECRET_MARKER"));
        assert_eq!(fs::read_to_string(file).unwrap(), contents);
    }
}

#[test]
fn parallel_batches_preserve_counters_and_exact_sample_prefix() {
    let dir = fixture("2026-11");
    let root = dir.path();
    let data = format!("{}\n\n", SILVER.trim_end()).repeat(250);
    fs::write(root.join("batch.jsonl"), &data).unwrap();
    let mut baseline = None;
    for n in ["1", "2", "4", "32"] {
        for input in ["batch.jsonl", "-"] {
            let r = read(
                root,
                &[input, "--workers", n, "--limit", "3203"],
                if input == "-" { data.as_bytes() } else { &[] },
            );
            assert_eq!(r["source"]["workers"], n.parse::<u64>().unwrap());
            assert!(r["source"]["peakQueueBytes"].as_u64().unwrap() <= 16 << 20);
            assert_eq!(r["run"]["state"], "sample");
            assert_eq!(r["source"]["linesRead"], 3403);
            assert_eq!(r["diagnostics"]["blankLines"], 200);
            assert_eq!(r["traffic"]["records"], 3203);
            let mut rows = r["events"].clone();
            for row in rows.as_array_mut().unwrap() {
                row.as_object_mut().unwrap().remove("lastSeenAt");
                row.as_object_mut().unwrap().remove("lastCoveredAt");
            }
            let totals = json!([
                r["traffic"],
                r["targetTraffic"],
                r["diagnostics"],
                r["coverage"],
                r["rates"],
                r["observedOverlaps"],
                rows
            ]);
            assert_eq!(&totals, baseline.get_or_insert(totals.clone()));
        }
    }
}

#[test]
fn live_stdin_closes_at_eof_and_never_treats_a_partial_sample_as_complete() {
    let dir = fixture("2026-11");
    for (flags, end, size) in [
        (&["--follow"][..], "complete", 16),
        (&["--window", "1h"], "complete", 16),
        (&["--window", "120s", "--limit", "7"], "sample", 7),
    ] {
        let mut args = vec!["coverage", "--json"];
        args.extend_from_slice(flags);
        let (out, err) = invoke(dir.path(), &args, SILVER.trim_end().as_bytes(), 0);
        assert!(!err.contains("Prometheus") && !err.contains("NEVER_RETURN_THIS"));
        let reports: Vec<Value> = out
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        let r = reports.last().unwrap();
        assert_eq!(r["source"]["mode"], "follow");
        assert_eq!(r["run"]["state"], end);
        assert_eq!(r["traffic"]["records"], size);
        assert_eq!(
            r["run"]["sequence"],
            r["run"]["coalesced"].as_u64().unwrap() + reports.len() as u64
        );
        assert!(r["source"]["lastRecordAt"].is_string());
        if flags[0] == "--window" {
            assert_eq!(r["window"]["warmingUp"], true);
            assert_eq!(
                r["window"]["seconds"],
                if flags[1] == "1h" { 3600 } else { 120 }
            );
        }
    }
}

#[test]
fn metrics_are_explicit_and_never_steal_a_file_argument() {
    fn opts(input: &str) -> opentp::cli::CoverageOptions {
        opentp::cli::Options::parse(
            input.split_whitespace().map(str::to_owned).collect(),
            ".".into(),
        )
        .unwrap()
        .coverage
    }
    let file = opts("coverage --metrics data.jsonl");
    assert_eq!(file.input.as_deref(), Some(Path::new("data.jsonl")));
    assert_eq!(file.metrics.unwrap().to_string(), "127.0.0.1:9108");
    assert!(file.follow);
    let custom = opts("coverage --metrics [::1]:0 -");
    assert_eq!(custom.metrics.unwrap().to_string(), "[::1]:0");
    assert_eq!(custom.input.as_deref(), Some(Path::new("-")));
    let pipe = opts("serve --coverage -");
    assert!(pipe.follow && pipe.metrics.is_none());
    let window = opts("coverage --window 60s");
    assert!(window.follow && window.metrics.is_none());
    assert_eq!(window.window, Some(60));
    let plain = opts("coverage --workers 1");
    assert!(!plain.follow && plain.metrics.is_none());
}

#[test]
fn nested_orders_and_six_invalid_bodies_per_target_have_identical_worker_and_window_totals() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy_profile(Path::new("tests/data/december/orchard"), root, "2026-12");
    fs::write(
        root.join("opentp.cli.yaml"),
        SETTINGS.replace("2026-11", "2026-12"),
    )
    .unwrap();
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("data/december/orchard.json")).unwrap();
    let mut hits = String::new();
    for target in ["android", "web", "ios"] {
        for case in &cases {
            let mut input = case["input"].clone();
            input["platform"] = json!(target);
            input["debug"] = json!("NEVER_RETURN_THIS");
            hits.push_str(&input.to_string());
            hits.push('\n');
        }
    }
    fs::write(root.join("store.jsonl"), &hits).unwrap();
    let expected = json!({"records":51,"malformed":0,"unrouted":0,"evaluated":51,"matched":24,
        "matchedCurrent":24,"matchedHistoricalOnly":0,"eligibleCurrent":24,
        "invalid":18,"incomplete":0,"ambiguous":0,"unmatched":9});
    for workers in ["1", "4"] {
        for source in ["store.jsonl", "-"] {
            let bytes = if source == "-" { hits.as_bytes() } else { &[] };
            let report = read(root, &[source, "--workers", workers], bytes);
            assert_eq!(report["traffic"], expected);
            assert_eq!(
                report["coverage"]["events"],
                json!({"covered":5,"eligible":5})
            );
            assert_eq!(
                report["coverage"]["pairs"],
                json!({"covered":15,"eligible":15})
            );
            assert_eq!(array(&report["coverage"]["byTarget"]).len(), 3);
            for row in array(&report["coverage"]["byTarget"]) {
                assert_eq!(row["covered"], 5);
                assert_eq!(row["evaluated"], 17);
            }
        }
        let (output, stderr) = invoke(
            root,
            &[
                "coverage",
                "-",
                "--json",
                "--workers",
                workers,
                "--window",
                "1m",
            ],
            hits.trim_end().as_bytes(),
            0,
        );
        assert!(!output.contains("NEVER_RETURN_THIS") && !stderr.contains("NEVER_RETURN_THIS"));
        let last: Value = serde_json::from_str(output.lines().last().unwrap()).unwrap();
        assert_eq!(last["traffic"], expected);
        // EOF can arrive in an unfinished ten-second bucket. The live
        // service test also waits for the sealed window to cover all 51.
        let window = &last["window"];
        assert_eq!(window["seconds"], 60);
        for (counter, total) in expected.as_object().unwrap() {
            assert!(window["traffic"][counter].as_u64().unwrap() <= total.as_u64().unwrap());
        }
        assert_eq!(window["coverage"]["pairs"]["eligible"], 15);
        assert!(window["coverage"]["pairs"]["covered"].as_u64().unwrap() <= 15);
    }
}
