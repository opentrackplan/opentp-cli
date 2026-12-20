//! Unicode character trigrams and BM25 ranking. The index borrows no events,
//! so it can be cached for the lifetime of a single immutable plan snapshot.
use crate::model::{array, display, entries};
use indexmap::IndexSet;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::{collections::HashMap, sync::LazyLock};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

pub(crate) fn reference(s: &crate::snapshot::Snapshot, q: &str) -> Value {
    let keys = s
        .ranked(q, s.plan.events.len())
        .into_iter()
        .map(|(e, _, _)| &e.key)
        .collect::<Vec<_>>();
    let query = crate::search::normalize(q);
    if s.plan.profile() == crate::Spec::December {
        let names = s
            .plan
            .view()
            .types()
            .filter(|(id, def)| {
                [
                    *id,
                    crate::model::text(&def.field["title"]),
                    crate::model::text(&def.field["type"]),
                    crate::model::text(&def.source["type"]),
                ]
                .iter()
                .any(|name| normalize(name).contains(&query))
                    || def.field["dict"]
                        .as_str()
                        .and_then(|id| s.plan.dicts.get(id))
                        .is_some_and(|vals| {
                            vals.iter().any(|v| normalize(&display(v)).contains(&query))
                        })
                    || ["properties", "fragments"].iter().any(|k| {
                        entries(&def.field[*k]).any(|(name, _)| normalize(name).contains(&query))
                    })
            })
            .map(|(id, _)| id)
            .collect::<std::collections::BTreeSet<_>>();
        return serde_json::json!({"keys":keys,"dictionaries":[],"types":names});
    }
    let names = s
        .plan
        .dicts
        .iter()
        .filter(|(k, vals)| {
            crate::search::normalize(k).contains(&query)
                || vals
                    .iter()
                    .any(|v| crate::search::normalize(&display(v)).contains(&query))
        })
        .map(|(k, _)| k)
        .collect::<std::collections::BTreeSet<_>>();
    serde_json::json!({"keys":keys,"dictionaries":names})
}

pub fn normalize(s: &str) -> String {
    s.nfkd()
        .filter(|&c| !is_combining_mark(c))
        .collect::<String>()
        .to_lowercase()
}

pub fn words(text: &str) -> Vec<String> {
    let s = normalize(text);
    tokens(&s).map(str::to_owned).collect()
}
fn tokens(s: &str) -> impl Iterator<Item = &str> {
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}]{2,}").unwrap());
    WORD.find_iter(s).map(|m| m.as_str())
}

type Gram = [char; 3];
fn grams(s: &str) -> impl Iterator<Item = Gram> {
    tokens(s).flat_map(|word| {
        let mut chars = word.chars();
        let mut last = ['_', chars.next().expect("nonempty token")];
        chars.chain(['_']).map(move |next| {
            let gram = [last[0], last[1], next];
            last = [last[1], next];
            gram
        })
    })
}
pub fn trigrams(s: &str) -> Vec<String> {
    grams(&normalize(s)).map(|g| g.iter().collect()).collect()
}
#[derive(Serialize, Debug)]
pub struct Hit {
    pub index: usize,
    pub score: f64,
}
pub struct TrigramIndex {
    postings: HashMap<Gram, Vec<(usize, u32)>>,
    norms: Vec<f64>,
    normalized: Vec<String>,
}
const K1: f64 = 1.2;
const B: f64 = 0.75;
impl TrigramIndex {
    pub fn new(documents: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        let mut postings: HashMap<Gram, Vec<(usize, u32)>> = HashMap::new();
        let mut normalized = vec![];
        let mut lengths = vec![];
        let mut counts = HashMap::new();
        for (i, doc) in documents.into_iter().enumerate() {
            let mut size = 0;
            let doc = normalize(doc.as_ref());
            for g in grams(&doc) {
                *counts.entry(g).or_insert(0_u32) += 1;
                size += 1;
            }
            for (g, count) in counts.drain() {
                postings.entry(g).or_default().push((i, count));
            }
            normalized.push(doc);
            lengths.push(size as f64);
        }
        let total: f64 = lengths.iter().sum();
        let average = if total > 0. {
            total / lengths.len() as f64
        } else {
            1.
        };
        let norms = lengths
            .into_iter()
            .map(|n| K1 * (1. - B + B * n / average))
            .collect();
        Self {
            postings,
            norms,
            normalized,
        }
    }
    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let normalized = normalize(query.trim());
        if !normalized.is_empty() && normalized.chars().count() <= 2 {
            return self
                .normalized
                .iter()
                .enumerate()
                .filter(|(_, doc)| doc.contains(&normalized))
                .map(|(index, _)| Hit { index, score: 1.0 })
                .take(limit)
                .collect();
        }
        let mut scores = HashMap::<usize, f64>::new();
        let n = self.norms.len() as f64;
        let name = search_name(&normalized);
        for g in grams(&normalized).collect::<IndexSet<_>>() {
            let Some(list) = self.postings.get(&g) else {
                continue;
            };
            let count = list.len() as f64;
            let idf = (1. + (n - count + 0.5) / (count + 0.5)).ln();
            for &(i, tf) in list {
                let tf = f64::from(tf);
                *scores.entry(i).or_default() += idf * tf * (K1 + 1.) / (tf + self.norms[i]);
            }
        }
        let mut hits = scores
            .into_iter()
            .map(|(index, mut score)| {
                // A short identifier with a typo should outrank its more
                // verbose variants even if their payloads repeat it.
                if let Some(query) = &name
                    && let Some((key, _)) = self.normalized[index].split_once('\n')
                    && close_key(query, key)
                {
                    score *= 2.0;
                }
                Hit { index, score }
            })
            .collect::<Vec<_>>();
        let rank = |a: &Hit, b: &Hit| b.score.total_cmp(&a.score).then(a.index.cmp(&b.index));
        if hits.len() > limit {
            hits.select_nth_unstable_by(limit, rank);
            hits.truncate(limit)
        }
        hits.sort_unstable_by(rank);
        hits
    }
}
// Both document builders store the canonical key on the first line.
// Only boost an existing trigram hit. Short substring queries and long
// descriptions retain their original ranking.
fn search_name(query: &str) -> Option<String> {
    (4..=48)
        .contains(&query.chars().count())
        .then(|| tokens(query).collect::<Vec<_>>().join(" "))
}

fn close_key(query: &str, key: &str) -> bool {
    let len = query.chars().count();
    let matches = |s: &str| {
        if s.len() > (len + 2) * 4 {
            return false;
        }
        let name = tokens(s).collect::<Vec<_>>().join(" ");
        let n = name.chars().count();
        let edits = len.div_ceil(4).min(2);
        len.abs_diff(n) <= edits && crate::model::distance(query, &name) <= edits
    };
    matches(key)
        || key
            .rsplit_once([':', '/', '.'])
            .is_some_and(|(_, leaf)| matches(leaf))
}

fn scalar(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Array(values) => {
            for x in values {
                scalar(x, out)
            }
        }
        Value::Null | Value::Object(_) => (),
        _ => out.push(display(v)),
    }
}
fn collect(v: &Value, out: &mut Vec<String>) {
    for (k, child) in entries(v) {
        if k != "schema" {
            collect(child, out);
            continue;
        }
        for (name, def) in entries(child).filter(|(_, v)| v.is_object()) {
            out.push(name.clone());
            for key in ["title", "name", "description"] {
                if let Some(s) = def[key].as_str() {
                    out.push(s.to_owned())
                }
            }
            scalar(&def["value"], out);
            let values = array(&def["enum"]);
            if values.len() <= 10 {
                for x in values {
                    scalar(x, out)
                }
            }
        }
    }
}
pub fn document(key: &str, taxonomy: &Value, payload: &Value) -> String {
    let mut parts = vec![key.to_owned()];
    for (_, v) in entries(taxonomy) {
        scalar(v, &mut parts)
    }
    collect(payload, &mut parts);
    parts.retain(|p| !p.is_empty());
    parts.join("\n")
}

/// Build one searchable document per canonical event, independent of the
/// number of versions inheriting a field or reusing the same dictionary.
pub fn plan_document(p: &crate::config::plan::Plan, e: &crate::model::Event) -> String {
    let mut parts = vec![e.key.clone()];
    for (name, v) in entries(&e.taxonomy) {
        parts.push(name.clone());
        scalar(v, &mut parts);
        if p.profile() == crate::Spec::December {
            let f = &p.defs()[name];
            for k in ["typeId", "title", "description", "typeParents"] {
                scalar(&f[k], &mut parts);
            }
        }
    }
    for a in array(&e.raw()["aliases"]) {
        scalar(&a["key"], &mut parts);
    }
    let mut dicts = IndexSet::new();
    for target in e.resolved(&p.config, &p.dicts).targets.values() {
        for v in target.versions.values() {
            let shape = crate::resolver::Shape::new(p, target, v);
            for (name, f) in shape.fields {
                parts.push(name.to_owned());
                let field = &f.field;
                if p.profile() == crate::Spec::December {
                    named_field(field, &mut parts, &mut dicts, false);
                    continue;
                }
                for k in ["name", "title", "description"] {
                    scalar(&field[k], &mut parts);
                }
                if !crate::inspection::protected(field) {
                    for def in [field.as_ref(), &field["items"]] {
                        for k in ["value", "enum", "dict"] {
                            scalar(&def[k], &mut parts);
                        }
                        if let Some(id) = def["dict"].as_str() {
                            dicts.insert(id.to_owned());
                        }
                    }
                }
            }
        }
    }
    for id in dicts {
        if let Some(values) = p.dicts.get(&id)
            && (p.profile() != crate::Spec::December || values.len() <= 128)
        {
            parts.extend(values.iter().map(display));
        }
    }
    parts
        .into_iter()
        .collect::<IndexSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join("\n")
}

fn named_field(
    f: &Value,
    parts: &mut Vec<String>,
    domains: &mut IndexSet<String>,
    parent_private: bool,
) {
    for k in ["name", "title", "typeId", "typeParents", "description"] {
        scalar(&f[k], parts);
    }
    let private = parent_private || f["pii"].is_object();
    if !private {
        if !crate::inspection::protected(f) {
            scalar(&f["value"], parts);
        }
        if array(&f["enum"]).len() <= 128 {
            scalar(&f["enum"], parts);
        }
        if let Some(id) = f["dict"].as_str() {
            domains.insert(id.into());
        }
    }
    if let Some(item) = f.get("items") {
        named_field(item, parts, domains, private);
    }
    for k in ["properties", "fragments"] {
        for (name, child) in entries(&f[k]) {
            parts.push(name.clone());
            named_field(child, parts, domains, private);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prefer_a_close_key_over_repeated_suffix_variants() {
        let index = TrigramIndex::new([
            "auth::login_view\nlogin_view\nlogin_view",
            "auth::login\nlogin\nuser session device name account required",
            "checkout::pay\npayment",
        ]);
        assert_eq!(index.search("logni", 1)[0].index, 1);
        assert_eq!(index.search("login view", 1)[0].index, 0);
        assert_eq!(index.search("payment", 1)[0].index, 2);
        assert!(index.search("zxy", 3).is_empty());
    }

    #[test]
    fn ranking_and_unicode() {
        let index = TrigramIndex::new([
            "a button",
            "a button",
            "BUTTON",
            "Café",
            "Ｃａｆｅ",
            "other",
        ]);
        assert_eq!(
            index
                .search("button", 2)
                .iter()
                .map(|hit| hit.index)
                .collect::<Vec<_>>(),
            [0, 1]
        );
        assert_eq!(index.search("cafe", 10).len(), 2);
        assert!(index.search("button", 0).is_empty());
        assert_eq!(trigrams("𐐨𐐩"), ["_𐐨𐐩", "𐐨𐐩_"]);
        let doc = serde_json::json!({"schema":{"x":{"value":true}}});
        assert_eq!(document("key", &Value::Null, &doc), "key\nx\ntrue");
    }
}
