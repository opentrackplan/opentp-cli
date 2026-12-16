//! Table-driven checks from the historical Vitest calls. Each vector records
//! the original test ID so regressions are attributable even in shared cases.
use opentp::{
    config::validate::validate_config,
    diagnostics::Issue,
    model::text,
    parser::Document,
    transforms::{self, STEPS},
    validation::document::Walk,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct Vector {
    id: String,
    op: String,
    args: Value,
    output: Value,
    #[serde(default)]
    error: bool,
}
// Only the documented plugin removal changes the frozen expectations. The
// underlying inputs and legacy results are still checked by their digest.
fn expected(row: &Vector) -> Value {
    match row.id.as_str() {
        "TS-0003" | "TS-0009" | "TS-0439" | "TS-0905" | "TS-0912" => {
            let text = row.output.to_string()
                .replace("a built-in or plugin check", "a built-in check")
                .replace("(built-in checks, or plugins from checks.plugins or --external-rules)", "(use a built-in check or a webhook binding)")
                .replace("(custom steps: keygen.plugins in opentp.cli.yaml, or --external-transforms)", "(available: lower, upper, trim, replace, collapse, keep, to-camel-case, to-kebab, to-snake-case, to-underscore, transliterate, truncate)");
            serde_json::from_str(&text).unwrap()
        }
        "TS-0010" => {
            assert_eq!(row.args[2]["pluginsSkipped"], true);
            assert_eq!(row.output, json!([]));
            json!([
                "checks.bindings.x.rule: unknown rule 'plugin-rule' (use a built-in check or a webhook binding)"
            ])
        }
        // Three JS rules in the archived case could throw. The fourth check
        // is the built-in length check and still has to report its failure.
        "TS-0843" if row.op == "validateWithRules" => {
            let results = row.output.as_array().unwrap();
            assert_eq!(results.len(), 4);
            assert!(results[..3].iter().all(|v| v["code"] == "CHECK_FAILED"));
            json!([results[3]])
        }
        _ => row.output.clone(),
    }
}

fn replay(source: &str, mut execute: impl FnMut(&Vector) -> Result<Value, String>) {
    let mut failures = 0;
    let rows: Vec<Vector> = serde_json::from_str(source).unwrap();
    assert!(!rows.is_empty());
    for r in rows {
        let (error, result) = match execute(&r) {
            Ok(value) => (false, value),
            Err(e) => (true, Value::String(e)),
        };
        let wanted = expected(&r);
        if r.error != error || result != wanted {
            if failures < 12 {
                eprintln!(
                    "{} {} expected error={} {}\n got error={error} {result}",
                    r.id, r.op, r.error, wanted
                )
            }
            failures += 1
        }
    }
    assert_eq!(failures, 0)
}
fn issues(out: Vec<Issue>) -> Value {
    Value::Array(
        out.into_iter()
            .map(|e| json!({"path":e.path,"message":e.message}))
            .collect(),
    )
}

#[test]
fn config_cases() {
    replay(include_str!("compat/configuration.json"), |r| {
        let a = &r.args;
        let result = match r.op.as_str() {
            "validateConfig" => {
                let d = Document {
                    value: a[0].clone(),
                    merges: vec![],
                    root: None,
                };
                validate_config(&d.value, &Walk::new(&d, false))
            }
            "getKeygenProblems" => transforms::keygen_problems(&a[0], &a[1]),
            _ => panic!("unknown action"),
        };
        Ok(issues(result))
    })
}
#[test]
fn transform_cases() {
    replay(include_str!("compat/transforms.json"), |r| {
        let a = &r.args;
        Ok(match r.op.as_str() {
            "step" => transforms::apply(text(&a[0]), &a[1], text(&a[2]))?.into(),
            "getStepNames" => json!(STEPS),
            "getStepProblem" => {
                let err = transforms::check_step(&a[0]).err();
                // JSON represents a missing JavaScript argument as null.
                if a[0].is_null() {
                    json!(err.map(|e| e.replacen("step null", "step undefined", 1)))
                } else {
                    json!(err)
                }
            }
            "pipeline" | "createTransform" => {
                transforms::pipeline(&a[0], text(&a[1]).to_owned())?.into()
            }
            _ => panic!("unknown action"),
        })
    })
}
#[test]
fn step_registry() {
    assert!(transforms::check_step(&json!("lower")).is_ok());
    assert_eq!(
        transforms::apply("lower", &Value::Null, "HELLO").unwrap(),
        "hello"
    );
    assert!(transforms::check_step(&json!("missing")).is_err());
}
fn dictionaries() -> opentp::model::Dictionaries {
    serde_json::from_value(
        json!({"apps":["web-app","mobile-app"],"web-apps":["web-app"],"small":["a"]}),
    )
    .unwrap()
}

#[test]
fn layer_cases() {
    use opentp::resolver::layers::*;
    let dictionaries = dictionaries();
    replay(include_str!("compat/layers.json"), |r| {
        let a = &r.args;
        Ok(match r.op.as_str() {
            "layerMerge" => json!(layer_merge(
                a[0].as_object().map(|_| &a[0]),
                &a[1],
                a[2]["layer"] == "event",
                &dictionaries
            )),
            "mergeBaseLayers" => json!(Base::new(&a[0], text(&a[1]), &dictionaries)),
            "refMerge" => {
                let mut problems = vec![];
                let empty = Default::default();
                let result = ref_merge(
                    &a[0],
                    &a[1],
                    text(&a[3]),
                    if a.get(4).is_some() {
                        &dictionaries
                    } else {
                        &empty
                    },
                    &mut problems,
                );
                if a[2].is_array() {
                    assert_eq!(issues(problems), a[2])
                }
                result
            }
            _ => panic!("unknown action"),
        })
    })
}
#[test]
fn field_cases() {
    use opentp::{model::*, validation::fields::*};
    let dicts = dictionaries();
    replay(include_str!("compat/fields.json"), |r| {
        let a = &r.args;
        Ok(match r.op.as_str() {
            "valueProblems" => json!(value_problems(&a[0], &a[1], &dicts)),
            "exampleProblems" => json!(examples(&a[0], &a[1], &dicts)),
            "analyzeBaseLayers" if a.get(1).is_none() => {
                json!(analyze_base(&a[0], &Default::default()))
            }
            "analyzeBaseLayers" => json!(analyze_base(&a[0], &dicts)),
            "editDistance" => json!(distance(text(&a[0]), text(&a[1]))),
            "naturalCompare" => json!(natural_compare(text(&a[0]), text(&a[1])) as i8),
            "suggestNames" => json!(suggestions(text(&a[0]), strings(&a[1]))),
            "didYouMean" => did_you_mean(strings(&a[0])).into(),
            "unknownFieldMessage" => unknown_field(text(&a[0]), text(&a[1]), strings(&a[2])).into(),
            _ => panic!("unknown action"),
        })
    })
}
#[test]
fn payload_cases() {
    use opentp::resolver::*;
    replay(include_str!("compat/payload.json"), |r| {
        let a = &r.args;
        let dicts = Default::default();
        let data = resolve(&a[0], &a[1], &dicts);
        Ok(match r.op.as_str() {
            "resolveEventPayload" => {
                json!({"payload":{"targets":data.targets},"issues":issues(data.issues),"covered":data.covered})
            }
            "resolveEffectivePayload" => {
                json!({"targets":data.export(&bases(&a[1],&dicts),&dicts),"issues":issues(data.issues)})
            }
            _ => panic!(),
        })
    })
}
#[test]
fn predicate_cases() {
    use opentp::{model::*, validation::overlap::*};
    let dicts: Dictionaries =
        serde_json::from_value(json!({"methods":["email","google"]})).unwrap();
    let empty = Dictionaries::new();
    replay(include_str!("compat/predicates.json"), |r| {
        let a = &r.args;
        let d = if a.get(2).is_some() { &dicts } else { &empty };
        Ok(match r.op.as_str() {
            "fieldTerm" => json!(field_term(&a[0], a[1] == true, d)),
            "valueToken" => json!(value_token(&a[0])),
            "overlapIgnores" => json!(ignores(&a[0])),
            "versionPredicate" => json!(Predicate::new(
                array(&a[0]).iter().map(|e| (text(&e[0]), &e[1])),
                a[1] == true,
                d
            )),
            "compareVersions" | "isWithin" | "intersects" => {
                let p: Predicate = serde_json::from_value(a[0].clone()).unwrap();
                let q = serde_json::from_value(a[1].clone()).unwrap();
                let cmp = p.compare(&q);
                match r.op.as_str() {
                    "compareVersions" => json!(cmp),
                    "isWithin" => json!(matches!(cmp, Some(Kind::Identical | Kind::Second))),
                    _ => json!(cmp.is_some()),
                }
            }
            _ => panic!(),
        })
    })
}
// Reuse the production document walk and layer merge. Only convert their
// diagnostics to the names used by the former field helper.
fn field_exclusivity(field: &Value, spec: Option<&Value>) -> Value {
    use opentp::{checks::rules::fail, resolver::layers::layer_merge};
    let doc = Document {
        value: json!({"event": {"payload": {"schema": {"field":field}}}}),
        root: None,
        merges: vec![],
    };
    let walk = Walk::new(&doc, true);
    if let Some(issue) = walk.issues.first() {
        assert_eq!(walk.issues.len(), 1);
        assert_eq!(issue.path, "payload.schema.field");
        return fail("EXCLUSIVE_FIELD_VIOLATION", &issue.message);
    }
    let merged = layer_merge(spec, field, true, &Default::default());
    let Some(problem) = merged.problems.first() else {
        return Value::Null;
    };
    assert_eq!(merged.problems.len(), 1);
    let code = match problem.keyword.as_str() {
        "value" => "VALUE_NOT_IN_ENUM",
        "enum" => "ENUM_NOT_SUBSET",
        other => panic!("unexpected field problem at {other}"),
    };
    fail(code, &problem.message)
}

#[test]
fn rule_cases() {
    use opentp::checks::*;
    let env = Checks::new(&Value::Null, &Value::Null, false);
    assert!(env.has("max-length"));
    assert!(!env.has("unknown-rule"));
    replay(include_str!("compat/rules.json"), |r| {
        let a = &r.args;
        Ok(match r.op.as_str() {
            "rule" => rules::builtin(text(&a[0]), &a[1], &a[2]),
            "validateWithRules" => json!(env.run(&a[0], &a[1], &a[2])),
            "validateFieldExclusivity" => field_exclusivity(&a[0], a.get(1)),
            "hasRule" => json!(env.has(text(&a[0]))),
            "getRuleNames" => json!(rules::NAMES),
            _ => panic!(),
        })
    })
}
#[test]
fn binding_cases() {
    use opentp::checks::*;
    replay(include_str!("compat/bindings.json"), |r| {
        let a = &r.args;
        Ok(match r.op.as_str() {
            "getBindingProblems" => json!(Checks::new(&a[1], &a[0], false).binding_problems()),
            "unknownCheckMessage" => unknown(text(&a[0])).into(),
            "isToolRuleId" => tool_rule(&a[0]).into(),
            _ => panic!(),
        })
    })
}
#[test]
fn validation_helpers() {
    use opentp::{
        diagnostics::format::warnings,
        model::array,
        validation::{ignore, overlap},
    };
    replay(include_str!("compat/validation-helpers.json"), |r| {
        let a = &r.args;
        Ok(match r.op.as_str() {
            "payloadFieldOf" => json!(ignore::payload_field(text(&a[0]))),
            "ignoresOverlap" => {
                let ig = overlap::ignores(&a[0]);
                (ig.all || ig.keys.contains(text(&a[1]))).into()
            }
            "formatWarnings" => {
                let list: Vec<_> = array(&a[0])
                    .iter()
                    .map(|e| {
                        Issue::new(text(&e["path"]), text(&e["message"]))
                            .at(text(&e["event"]))
                            .with_rule(text(&e["rule"]))
                            .warning()
                    })
                    .collect();
                warnings(
                    &list.iter().collect::<Vec<_>>(),
                    a[1].as_u64().unwrap_or(20) as usize,
                )
                .into()
            }
            _ => panic!(),
        })
    })
}
fn replay_validation(source: &str) {
    use opentp::{config::plan::Plan, model::*, resolver::bases, validation::Validator};
    replay(source, |r| {
        let a = &r.args;
        let doc = Document {
            value: a[1].clone(),
            merges: vec![],
            root: None,
        };
        let settings = json!({"tracker":a[3]["tracker"],"checks":{"severity":a[3]["severities"]}});
        let mut plan =
            Plan::from_documents(std::path::Path::new("/plan"), doc, settings, None, None);
        plan.dicts = serde_json::from_value(a[2].clone()).unwrap();
        plan.bases = bases(&plan.config, &plan.dicts);
        for raw in array(&a[0]) {
            plan.events.push(Event {
                doc: json!({"event":raw,"opentp":raw["opentp"]}),
                key: text(&raw["key"]).into(),
                path: text(&raw["relativePath"]).into(),
                file: text(&raw["filePath"]).into(),
                expected: None,
                key_error: None,
                taxonomy: raw["taxonomy"].clone(),
                walk: Default::default(),
                structure: vec![],
                resolved: Default::default(),
            });
        }
        Ok(json!(Validator::new(&plan, &[], false).all()))
    })
}
#[test]
fn validation_cases() {
    replay_validation(include_str!("compat/validation.json"))
}
#[test]
fn tracker_paths() {
    use opentp::config::tracker::paths::*;
    replay(include_str!("compat/tracker-paths.json"), |r| {
        let a = &r.args;
        let (x, y) = (text(&a[0]), text(&a[1]));
        Ok(match r.op.as_str() {
            "isTrackerGlob" => json!(x.contains('*')),
            "trackerGlobMatches" => json!(matches(x, y)),
            "trackerPathForms" => json!(forms(x)),
            "mergeTrackerSections" => merge(&a[0], &a[1]),
            "analyzeTrackerPath" => match analyze(x, y) {
                Ok(s) => json!({"shape":s}),
                Err(e) => json!({"problem":e}),
            },
            _ => panic!(),
        })
    });
    let glob = format!("{}b", "a*".repeat(40));
    let name = "a".repeat(100000);
    let start = std::time::Instant::now();
    assert!(!matches(&glob, &name));
    assert!(matches(&glob, &(name + "b")));
    assert!(start.elapsed().as_secs() < 2);
}
#[test]
fn tracker_resolution() {
    use opentp::config::tracker::resolve;
    replay(include_str!("compat/tracker.json"), |r| {
        let a = &r.args;
        let resolved = resolve(&a[0], &a[1], &a[2]);
        Ok(match r.op.as_str() {
            "getTrackerProblems" => json!(resolved.problems),
            "resolveTrackerBinding" => resolved.binding,
            "resolveTracker" if a[0].is_null() => Value::Null,
            "resolveTracker" => json!(resolved),
            _ => panic!(),
        })
    })
}
#[test]
fn tracker_validation() {
    replay_validation(include_str!("compat/validation-tracker.json"))
}
#[test]
fn plan_sources() {
    use opentp::config::source::*;
    use std::path::Path;
    replay(include_str!("compat/plan-sources.json"), |r| {
        let a = &r.args;
        Ok(match r.op.as_str() {
            "parsePlanSource" => {
                let mut v = json!(parse(text(&a[0]), Path::new(text(&a[1])))?);
                if let Some(dir) = v["dir"].as_str() {
                    // The frozen POSIX fixtures start at the drive root on
                    // Windows. Require the current drive, then compare the
                    // entire path below that root with the original vector.
                    let portable = if cfg!(windows) && text(&r.output["dir"]).starts_with('/') {
                        let root = std::path::absolute("/").unwrap();
                        let relative = Path::new(dir).strip_prefix(&root).expect("current drive");
                        format!("/{}", relative.display())
                    } else {
                        dir.to_owned()
                    };
                    v["dir"] = portable.replace('\\', "/").into()
                }
                v
            }
            "redactCredentials" => redact(text(&a[0])).into(),
            "planCacheDir" => cache_dir(
                Path::new(text(&a[0])),
                text(&a[1]["url"]),
                text(&a[1]["ref"]),
            )
            .to_string_lossy()
            .replace('\\', "/")
            .into(),
            _ => panic!(),
        })
    })
}
#[test]
fn filter_events() {
    replay(include_str!("compat/select.json"), |r| {
        let config = &r.args[1];
        let filter = &r.args[2];
        Ok(Value::Array(
            opentp::model::array(&r.args[0])
                .iter()
                .filter(|e| {
                    let targets =
                        opentp::resolver::resolve(&e["payload"], config, &Default::default());
                    opentp::generators::select::matches(filter, &e["taxonomy"], &targets.covered)
                })
                .cloned()
                .collect(),
        ))
    })
}
