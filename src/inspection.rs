//! Evidence for the separate overlap command, plan comparison and local UI.
use crate::{
    cli::Options,
    config::{
        plan::Plan,
        settings::{Severity, severity},
    },
    diagnostics::{Log, report, stdout},
    matching,
    model::{array, numbers::literal, text},
    resolver::{Shape, Target, layers::allowed},
    snapshot::Snapshot,
    validation::overlap::{ABSENT, Kind, PAIR_LIMIT, Relation, ignores, value_token},
};
use indexmap::IndexSet;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write;

pub(crate) type Intersection = BTreeMap<String, BTreeSet<String>>;

impl<'a> Relation<'a> {
    pub(crate) fn targets(&self, s: &'a Snapshot) -> [&'a Target; 2] {
        self.keys.map(|key| {
            &s.by_key(key)
                .unwrap()
                .resolved(&s.plan.config, &s.plan.dicts)
                .targets[self.target]
        })
    }
    pub(crate) fn versions(&self, s: &'a Snapshot) -> [Option<&'a str>; 2] {
        let targets = self.targets(s);
        std::array::from_fn(|i| {
            targets[i]
                .versioned
                .then_some(self.terms[i].version.as_str())
        })
    }
    pub(crate) fn current(&self, s: &Snapshot) -> [bool; 2] {
        let targets = self.targets(s);
        std::array::from_fn(|i| targets[i].current == self.terms[i].version)
    }
    pub(crate) fn intersection(&self) -> Intersection {
        let [a, b] = self.terms.map(|v| &v.predicate.constrained);
        let mut common = BTreeMap::new();
        for (k, v) in a {
            let set: BTreeSet<_> = v
                .iter()
                .filter(|x| b.get(k).is_none_or(|other| other.contains(*x)))
                .cloned()
                .collect();
            common.insert(k.clone(), set);
        }
        for (k, v) in b {
            if !a.contains_key(k) {
                common.insert(k.clone(), v.iter().cloned().collect());
            }
        }
        common
    }
    fn visibility(&self, s: &Snapshot) -> Vec<&'static str> {
        let mut reasons = vec![];
        if severity(&s.plan.settings, &[], "overlap") == Severity::Off {
            reasons.push("severityOff");
        }
        if self.owner.is_none() {
            for i in [0, 1] {
                let other = self.keys[1 - i];
                let raw = s.by_key(self.keys[i]).unwrap().raw();
                let skip = ignores(&raw["ignore"]);
                if skip.all || skip.keys.contains(other) {
                    reasons.push("ignore");
                }
                if s.plan.profile() == crate::Spec::September {
                    if raw["lifecycle"]["replacedBy"] == other {
                        reasons.push("replacement");
                    }
                    if array(&raw["aliases"]).iter().any(|a| a["key"] == other) {
                        reasons.push("alias");
                    }
                }
            }
        }
        reasons.sort_unstable();
        reasons.dedup();
        reasons
    }
    pub(crate) fn evidence(&self, s: &Snapshot) -> Value {
        let plan = &s.plan;
        let targets = self.targets(s);
        let shapes: [Shape; 2] = std::array::from_fn(|i| {
            Shape::new(
                plan,
                targets[i],
                &targets[i].versions[&self.terms[i].version],
            )
        });
        let current = self.current(s);
        let deprecated = [shapes[0].deprecated, shapes[1].deprecated];
        let (kind, broader) = match self.kind {
            Kind::Identical => ("identical", None),
            Kind::First => ("contains", Some(self.keys[0])),
            Kind::Second => ("contains", Some(self.keys[1])),
            Kind::Overlaps => ("overlaps", None),
        };
        let mut hit = json!({});
        let mut constraints = Vec::new();
        let mut redacted = false;
        let mut gap = None;
        for (name, set) in self.intersection() {
            let terms = self.terms.map(|term| term.predicate.constrained.get(&name));
            let fields = shapes
                .each_ref()
                .map(|shape| shape.fields.get(name.as_str()).map(|e| e.field.as_ref()));
            let sensitive = fields.iter().flatten().any(|v| protected(v));
            let absent = set.contains(ABSENT);
            if absent && set.len() == 1 {
                gap = Some(name.clone());
            }
            let mut field = json!({"name":name,"allowsAbsence":absent,"redacted":sensitive});
            if sensitive {
                redacted |= !absent;
            } else {
                let values: [Value; 2] = std::array::from_fn(|i| domain(plan, terms[i], fields[i]));
                let source = values.iter().find(|v| v.is_array()).unwrap();
                let common: Vec<_> = array(source)
                    .iter()
                    .filter(|v| set.contains(&value_token(v)))
                    .collect();
                if !absent {
                    hit[&name] = (*common[0]).clone();
                }
                field["shared"] = json!(common);
                field["first"] = values[0].clone();
                field["second"] = values[1].clone();
            }
            constraints.push(field);
        }
        let advice = if let Some(name) = gap {
            format!(
                "The allowed values for '{name}' are disjoint, but both accept missing or null. Require the field to separate these events."
            )
        } else {
            "Use disjoint values for a shared required field if these events should be distinct."
                .into()
        };
        let mut out = json!({"target":self.target,"versions":self.versions(s),"current":current,"deprecated":deprecated,
            "historicalOnly":current!=[true,true],"kind":kind,"broader":broader,"constraints":constraints,
            "redacted":redacted,"example":null,"replayable":false,"advice":advice});
        if !redacted {
            let tokens = matching::tokens(&hit);
            // Replay only the two named versions. Scanning the whole plan
            // for every witness would turn dense investigations into O(n^3).
            let verdicts: [&str; 2] = std::array::from_fn(|i| {
                let predicate = &self.terms[i].predicate;
                debug_assert!(predicate.mismatch(&tokens).is_none());
                matching::validate(plan, self.keys[i], &shapes[i], predicate, &hit).validation
            });
            out["validation"] = json!(verdicts);
            out["recognitionOnly"] = json!(verdicts != ["valid", "valid"]);
            out["replayable"] = json!(literal(&hit).len() <= matching::input::MAX_BYTES);
            out["example"] = hit;
        }
        out
    }
}

pub(crate) fn protected(field: &Value) -> bool {
    field["pii"].is_object() || field["items"]["pii"].is_object()
}
fn domain(plan: &Plan, term: Option<&IndexSet<String>>, field: Option<&Value>) -> Value {
    let (Some(term), Some(field)) = (term, field) else {
        return Value::Null;
    };
    let mut values = if let Some(fixed) = field.get("value") {
        vec![fixed.clone()]
    } else {
        allowed(field, &plan.dicts)
            .map(|(values, _)| values.to_vec())
            .unwrap_or_default()
    };
    if term.contains(ABSENT) {
        values.push(Value::Null);
    }
    values.sort_by_cached_key(value_token);
    values.dedup();
    Value::Array(values)
}

pub fn inspect(
    s: &Snapshot,
    event: Option<&str>,
    target: Option<&str>,
    current_only: bool,
) -> Result<Value, String> {
    let event = event.map(|key| s.canonical(key)).transpose()?;
    if let Some(target) = target {
        s.check_target(target)?;
    }
    let mut pairs = BTreeMap::new();
    let mut attached = HashMap::<&str, usize>::new();
    let mut last = None;
    let mut version_pairs = 0;
    let comparisons = s.overlap().relations(|r| {
        if last != Some(r.keys) {
            if let Some(owner) = r.owner {
                *attached.entry(owner).or_default() += 1;
            }
            last = Some(r.keys);
        }
        if event.is_some_and(|id| !r.keys.contains(&id))
            || target.is_some_and(|t| t != r.target)
            || (current_only && r.current(s) != [true, true])
        {
            return;
        }
        let pair = pairs.entry(r.keys).or_insert_with(|| {
            json!({"keys":r.keys,"warningOwner":r.owner,
            "suppressedBy":r.visibility(s),"historicalOnly":true,"relations":[]})
        });
        let evidence = r.evidence(s);
        if evidence["historicalOnly"] == false {
            pair["historicalOnly"] = false.into();
        }
        pair["relations"].as_array_mut().unwrap().push(evidence);
        version_pairs += 1;
    });
    let pairs: Vec<_> = pairs
        .into_values()
        .map(|mut p| {
            p["summarized"] = json!(
                array(&p["suppressedBy"]).is_empty()
                    && attached
                        .get(text(&p["warningOwner"]))
                        .copied()
                        .unwrap_or_default()
                        > PAIR_LIMIT
            );
            p
        })
        .collect();
    Ok(
        json!({"currentOnly":current_only,"keyPairs":pairs.len(),"versionPairs":version_pairs,"comparisons":comparisons,"pairs":pairs}),
    )
}

fn render(data: &Value) -> String {
    let mut out = format!(
        "{} event pairs, {} version pairs\n",
        data["keyPairs"], data["versionPairs"]
    );
    for pair in array(&data["pairs"]) {
        let _ = writeln!(
            out,
            "\n{}  +  {}",
            text(&pair["keys"][0]),
            text(&pair["keys"][1])
        );
        if !array(&pair["suppressedBy"]).is_empty() {
            let _ = writeln!(out, "  Suppressed in validate by {}", pair["suppressedBy"]);
        }
        if pair["summarized"] == true {
            out.push_str("  Summarized in validate\n");
        }
        for r in array(&pair["relations"]) {
            let label = |i: usize| {
                format!(
                    "{}{}{}",
                    r["versions"][i].as_str().unwrap_or("unversioned"),
                    if r["current"][i] == true {
                        " current"
                    } else {
                        ""
                    },
                    if r["deprecated"][i] == true {
                        " deprecated"
                    } else {
                        ""
                    }
                )
            };
            let _ = writeln!(
                out,
                "  {}  {} + {}  {} {}",
                text(&r["target"]),
                label(0),
                label(1),
                text(&r["kind"]),
                text(&r["broader"])
            );
            for f in array(&r["constraints"]) {
                let choices = |k: &str| {
                    if f[k].is_null() {
                        "any".into()
                    } else {
                        literal(&f[k])
                    }
                };
                let _ = writeln!(
                    out,
                    "    {}  {}",
                    text(&f["name"]),
                    if f["redacted"] == true {
                        "[redacted]".into()
                    } else {
                        format!(
                            "{} & {} = {}",
                            choices("first"),
                            choices("second"),
                            choices("shared")
                        )
                    }
                );
            }
            if r["redacted"] == true {
                out.push_str("    Sensitive example withheld\n");
            } else {
                let _ = writeln!(
                    out,
                    "    {}  {}  {} / {}",
                    if r["recognitionOnly"] == true {
                        "Recognition only"
                    } else {
                        "Example"
                    },
                    literal(&r["example"]),
                    text(&r["validation"][0]),
                    text(&r["validation"][1])
                );
            }
            let _ = writeln!(out, "    {}", text(&r["advice"]));
        }
    }
    out
}
pub(crate) fn run(o: &Options, log: Log) -> Result<u8, String> {
    let snapshot = Snapshot::inspect(o, log)?;
    let result = inspect(
        &snapshot,
        o.event.as_deref(),
        o.target.as_deref(),
        o.current_only,
    )?;
    if o.json {
        report(&result)?;
    } else {
        stdout(&render(&result))?;
    }
    Ok(0)
}
