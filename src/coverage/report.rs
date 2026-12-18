//! Snapshot rendering runs at report cadence, never per message.
use super::{
    End, Session, Timestamp,
    aggregate::{Stats, Traffic},
    now,
};
use crate::{matching::prepared::Prepared, model::text};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fmt::Write};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub fn stamp(t: Timestamp) -> Option<String> {
    OffsetDateTime::from_unix_timestamp_nanos(t as i128 * 1_000_000)
        .ok()?
        .format(&Rfc3339)
        .ok()
}
fn rate(n: u64, d: u64) -> Option<f64> {
    (d != 0).then(|| n as f64 / d as f64)
}

fn summary(plan: &Prepared<'_>, targets: &[String], data: &Stats) -> Value {
    let mut keys = BTreeSet::new();
    let mut covered = BTreeSet::new();
    let mut total = vec![0; targets.len()];
    let mut credited = vec![0; targets.len()];
    let mut unseen = 0;
    let mut inactive = 0;
    let mut events = vec![];
    for (id, pair) in plan.pairs.iter().enumerate() {
        let index = targets
            .binary_search_by(|name| name.as_str().cmp(pair.target))
            .unwrap();
        let fallback = Default::default();
        let row = data.pairs.get(&id).unwrap_or(&fallback);
        let eligible = pair.status == "active";
        let credit = eligible && row.hits.current_hits > 0;
        if eligible {
            keys.insert(pair.key);
            total[index] += 1;
            if row.hits.recognized_hits == 0 {
                unseen += 1;
            }
            if credit {
                covered.insert(pair.key);
                credited[index] += 1;
            }
        } else {
            inactive += 1;
        }
        let current = pair.versions.iter().find(|s| s.current());
        let versions: Vec<_> = pair
            .versions
            .iter()
            .enumerate()
            .map(|(i, shape)| {
                let mut item = json!(row.versions.get(&i).cloned().unwrap_or_default());
                item["version"] = json!(shape.id());
                item["current"] = json!(shape.current());
                item["deprecated"] = json!(shape.deprecated);
                item
            })
            .collect();
        let mut item = json!(row.hits);
        let Value::Object(details) = json!({
            "key":pair.key,"target":pair.target,"lifecycle":pair.status,
            "eligible":eligible,"covered":credit,"currentVersion":current.and_then(|s|s.id()),
            "lastSeenAt":row.last_seen.and_then(stamp),"lastCoveredAt":row.last_covered.and_then(stamp),
            "versions":versions
        }) else {
            unreachable!()
        };
        item.as_object_mut().unwrap().extend(details);
        events.push(item);
    }
    let mut overlaps = vec![];
    for (&a, pairs) in &data.collisions {
        for (&b, &hits) in pairs {
            let (left, right) = (&plan.pairs[a], &plan.pairs[b]);
            overlaps.push((left.target, left.key, right.key, hits));
        }
    }
    overlaps.sort_unstable();
    let observed: Vec<_> = overlaps
        .into_iter()
        .map(|(target, a, b, hits)| json!({"target":target,"keys":[a,b],"hits":hits}))
        .collect();
    let by_target:Vec<_>=targets.iter().enumerate().map(|(i,target)|{
        let traffic=data.targets.get(&i).cloned().unwrap_or_default();
        json!({"target":target,"covered":credited[i],"eligible":total[i],"evaluated":traffic.evaluated})
    }).collect();
    let target_traffic: Vec<_> = targets
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let traffic = data.targets.get(&i).cloned().unwrap_or_default();
            json!({"target":name,"traffic":traffic})
        })
        .collect();
    let pairs = total.iter().sum::<u64>();
    let credited = credited.iter().sum::<u64>();
    let t = &data.traffic;
    let mut diagnostic = json!(data.diagnostics);
    diagnostic["reasons"] = json!(data.reasons);
    diagnostic["excludedPairs"] = json!(inactive);
    diagnostic["unseenPairs"] = json!(unseen);
    diagnostic["detailTruncated"] = json!(data.diagnostics.omitted_pair_observations > 0);
    let mut result = json!({
        "traffic":t,"targetTraffic":target_traffic,
        "coverage":{"events":{"covered":covered.len(),"eligible":keys.len()},
            "pairs":{"covered":credited,"eligible":pairs},"byTarget":by_target},
        "rates":{"events":rate(covered.len() as u64,keys.len() as u64),"pairs":rate(credited,pairs),
            "matched":rate(t.matched,t.evaluated),"sourceYield":rate(t.eligible_current,t.records)},
        "diagnostics":diagnostic
    });
    result["events"] = Value::Array(events);
    result["observedOverlaps"] = Value::Array(observed);
    result
}

pub fn build(session: &mut Session<'_>, end: End) -> Result<Value, String> {
    let time = now();
    let state = &mut session.state;
    let targets = &session.request.routing.targets;
    let mut value = summary(&session.plan, targets, &state.totals);
    state.sequence = state
        .sequence
        .checked_add(1)
        .filter(|n| *n <= super::config::MAX_COUNT)
        .ok_or("Coverage report counter overflow")?;
    value["reportVersion"] = json!(1);
    value["plan"] = session.info.clone();
    value["source"] = session.source_info.clone();
    value["run"] = json!({
        "sequence":state.sequence, "startedAt":stamp(state.started), "asOf":stamp(time),
        "state":end.label(), "stopReason":end.reason(), "complete":end==End::Exhausted,
        "limited":end==End::Limit,"noData":state.totals.traffic.records==0,
    });
    if let Some(window) = &mut state.window {
        window.tick(time)?;
        let mut view = summary(&session.plan, targets, &window.closed()?);
        view["start"] = json!(stamp(window.start()));
        view["end"] = json!(stamp(window.end));
        view["clock"] = json!("processing");
        view["warmingUp"] = json!(window.start() < window.observing_since);
        view["observationGap"] = json!(window.gap);
        value["window"] = view;
    }
    Ok(value)
}

fn ratio(row: &Value) -> String {
    let n = row["covered"].as_u64().unwrap_or(0);
    let d = row["eligible"].as_u64().unwrap_or(0);
    if d == 0 {
        "n/a".into()
    } else {
        format!("{n}/{d} ({:.1}%)", 100.0 * n as f64 / d as f64)
    }
}

// Kafka coordinates are decimal strings, including for the browser. The
// sum across partitions can exceed both the JS integer range and u64.
pub(crate) fn lag_offsets(source: &Value) -> u128 {
    crate::model::array(&source["partitions"])
        .iter()
        .filter_map(|p| text(&p["lagOffsets"]).parse::<u64>().ok())
        .map(u128::from)
        .sum()
}

fn plural(n: u64) -> &'static str {
    if n == 1 { "" } else { "s" }
}

pub fn render(report: &Value) -> String {
    let mut out = String::new();
    let run = &report["run"];
    let _ = writeln!(
        out,
        "Coverage  {}  {}  {}",
        text(&report["source"]["type"]),
        text(&run["state"]),
        text(&run["asOf"])
    );
    if run["noData"] == true {
        out.push_str("No records observed.\n");
    }
    if run["limited"] == true {
        out.push_str("Sample limit reached. The requested range may have more records.\n");
    }
    if let Some(skipped) = run["coalesced"].as_u64().filter(|n| *n > 0) {
        let _ = writeln!(
            out,
            "Skipped {skipped} intermediate reports while output was busy."
        );
    }
    let source = &report["source"];
    if let Some(start) = source["timestampFrom"].as_str() {
        let until = source["timestampUntil"].as_str().unwrap_or("live");
        let _ = writeln!(out, "Source time  {start} to {until}");
    }
    if source["type"] == "kafka" {
        if source["resumed"] == true {
            out.push_str("Resumed from a local checkpoint.\n");
        }
        if source["mode"] == "follow" {
            let _ = write!(out, "Kafka lag in offsets  {}", lag_offsets(source));
            if let Some(age) = source["progressAgeMs"].as_u64() {
                let _ = write!(out, "  last progress {age} ms ago");
            }
            out.push('\n');
        }
        if source["partitionsAdded"] == true {
            out.push_str("New partitions are outside the original scan.\n");
        }
    }
    if source["retentionMayLimitHistory"] == true {
        out.push_str("Retention may limit the available Kafka history.\n");
    }
    if run["state"] == "failed" || run["state"] == "interrupted" {
        out.push_str("Partial results. The requested range was not exhausted.\n");
    }
    let t: Traffic = serde_json::from_value(report["traffic"].clone()).expect("report traffic");
    let _ = writeln!(
        out,
        "{} record{}  {} evaluated  {} malformed  {} unrouted",
        t.records,
        plural(t.records),
        t.evaluated,
        t.malformed,
        t.unrouted
    );
    let _ = writeln!(
        out,
        "{} matched ({} current, {} historical only)  {} invalid  {} incomplete  {} ambiguous  {} unmatched",
        t.matched,
        t.matched_current,
        t.matched_historical_only,
        t.invalid,
        t.incomplete,
        t.ambiguous,
        t.unmatched
    );
    let c = &report["coverage"];
    let _ = writeln!(
        out,
        "Current coverage  {} events  {} deployments  {} never recognized",
        ratio(&c["events"]),
        ratio(&c["pairs"]),
        report["diagnostics"]["unseenPairs"]
    );
    for row in crate::model::array(&c["byTarget"]) {
        let _ = writeln!(
            out,
            "  {}  {}  {} evaluated",
            text(&row["target"]),
            ratio(row),
            row["evaluated"]
        );
    }
    if let Some(window) = report.get("window") {
        let _ = writeln!(
            out,
            "Processing window  {} to {}  {} events  {} deployments  {} record{}{}",
            text(&window["start"]),
            text(&window["end"]),
            ratio(&window["coverage"]["events"]),
            ratio(&window["coverage"]["pairs"]),
            window["traffic"]["records"],
            plural(window["traffic"]["records"].as_u64().unwrap_or(0)),
            if window["warmingUp"] == true {
                "  warming up"
            } else {
                ""
            }
        );
        if window["observationGap"] == true {
            out.push_str("Observation gap during this session. Check the window before drawing conclusions.\n");
        }
    }
    if report["diagnostics"]["unconstrainedHits"] != 0 {
        let _ = writeln!(
            out,
            "Warning: {} record{} recognized by an unconstrained version.",
            report["diagnostics"]["unconstrainedHits"],
            plural(
                report["diagnostics"]["unconstrainedHits"]
                    .as_u64()
                    .unwrap_or(0)
            )
        );
    }
    let mut count = 0usize;
    for row in crate::model::array(&report["events"])
        .iter()
        .filter(|v| v["eligible"] == true && v["covered"] == false)
    {
        count += 1;
        if count <= 10 {
            let _ = writeln!(
                out,
                "  Uncovered  {}  {}  recognized={} historical={} invalid={} incomplete={} ambiguous={}",
                row["target"],
                row["key"],
                row["recognizedHits"],
                row["historicalOnlyHits"],
                row["invalidHits"],
                row["incompleteHits"],
                row["ambiguousHits"]
            );
        }
    }
    let observed = crate::model::array(&report["observedOverlaps"]);
    for row in observed.iter().take(10) {
        let _ = writeln!(
            out,
            "  Observed overlap  {}  {} + {}  {} hit{}",
            row["target"],
            row["keys"][0],
            row["keys"][1],
            row["hits"],
            plural(row["hits"].as_u64().unwrap_or(0))
        );
    }
    if report["diagnostics"]["detailTruncated"] == true {
        out.push_str(
            "Collision detail truncated. Traffic counts are complete for the records read.\n",
        );
    }
    if count > 10 || observed.len() > 10 {
        let _ = writeln!(
            out,
            "{} more uncovered deployments and {} more overlaps. Use --json for details.",
            count.saturating_sub(10),
            observed.len().saturating_sub(10)
        );
    }
    out
}

#[test]
fn live_text_keeps_exact_offset_lag_and_discloses_observation_gaps() {
    let report = json!({
        "source": {
            "type":"kafka", "mode":"follow", "resumed":true,
            "timestampFrom":"2026-12-01T10:00:00Z", "progressAgeMs":1050,
            "partitions":[
                {"lagOffsets":"9223372036854775807"},
                {"lagOffsets":"9223372036854775807"},
                {"lagOffsets":"3"}
            ]
        },
        "run":{"state":"running"},
        "traffic":Traffic::default(),
        "diagnostics":{"unconstrainedHits":0},
        "window":{"observationGap":true,"warmingUp":true,"traffic":{"records":1}}
    });
    let text = render(&report);
    for expected in [
        "Source time  2026-12-01T10:00:00Z to live",
        "Kafka lag in offsets  18446744073709551617",
        "last progress 1050 ms ago",
        "Resumed from a local checkpoint",
        "1 record  warming up",
        "Observation gap",
    ] {
        assert!(text.contains(expected), "{text}");
    }
}
