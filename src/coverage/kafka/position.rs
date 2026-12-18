use super::super::{
    Timestamp,
    config::{Request, Source, seconds},
    report::stamp,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub type Offsets = BTreeMap<i32, i64>;

fn partition(s: &str) -> Result<i32, String> {
    s.parse::<i32>()
        .ok()
        .filter(|n| *n >= 0 && s.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| "Expected nonnegative partition IDs".into())
}
fn offsets(data: &str) -> Result<Offsets, String> {
    let mut result = BTreeMap::new();
    for token in data.split(',') {
        let (p, v) = token
            .split_once('=')
            .ok_or("Expected per-partition offsets such as 0=123,1=456")?;
        let n = v
            .parse::<i64>()
            .ok()
            .filter(|n| *n >= 0 && v.bytes().all(|b| b.is_ascii_digit()))
            .ok_or("Offsets must be nonnegative integers")?;
        if result.insert(partition(p)?, n).is_some() {
            return Err("Duplicate partition offset".into());
        }
    }
    Ok(result)
}

#[derive(Debug)]
pub struct Range {
    selected: Option<BTreeSet<i32>>,
    from: Option<Offsets>,
    until: Option<Offsets>,
    pub lower: Option<Timestamp>,
    upper: Option<Timestamp>,
    latest: bool,
    pub follow: bool,
}

impl Range {
    pub fn parse(req: &Request, now: Timestamp, resuming: bool) -> Result<Self, String> {
        let Source::Kafka { since, start, .. } = &req.source else {
            unreachable!()
        };
        let o = &req.options;
        let follow = o.follow;
        let selected = if let Some(raw) = &o.partitions {
            let mut ids = BTreeSet::new();
            for s in raw.split(',') {
                if !ids.insert(partition(s)?) {
                    return Err("Duplicate partition selection".into());
                }
            }
            Some(ids)
        } else {
            None
        };
        let explicit = o.from.is_some() || o.since.is_some() || o.until.is_some();
        if resuming && explicit {
            return Err("A checkpoint already fixes the range. Omit --from, --until and --since when resuming".into());
        }
        let until = o.until.as_deref().map(offsets).transpose()?;
        let duration = o.since.as_ref().or_else(|| {
            if follow || o.from.is_some() || resuming {
                None
            } else {
                since.as_ref()
            }
        });
        let lower = duration
            .map(|d| {
                let ts = now - seconds(d)? * 1000;
                if ts < 0 {
                    Err("Kafka --since predates the Unix epoch".to_owned())
                } else {
                    Ok(ts)
                }
            })
            .transpose()?;
        let mut latest = false;
        let from =
            if lower.is_some() || resuming {
                None
            } else {
                let initial = o
                    .from
                    .as_deref()
                    .or_else(|| follow.then(|| start.as_deref().unwrap_or("latest")));
                match initial {
                    Some("earliest") => None,
                    Some("latest") if follow => {
                        latest = true;
                        None
                    }
                    Some("latest") => return Err("--from latest requires --follow".into()),
                    Some(s) => Some(offsets(s)?),
                    None => return Err(
                        "Choose --since, --from earliest, explicit offsets or --follow for Kafka"
                            .into(),
                    ),
                }
            };
        Ok(Self {
            selected,
            from,
            until,
            lower,
            upper: (!follow && lower.is_some()).then_some(now),
            latest,
            follow,
        })
    }

    pub fn select(&self, available: &BTreeSet<i32>) -> Result<BTreeSet<i32>, String> {
        let selected = self.selected.as_ref().unwrap_or(available);
        if selected.is_empty() || !selected.is_subset(available) {
            return Err("Unknown or empty Kafka partition selection".into());
        }
        for map in [&self.from, &self.until].into_iter().flatten() {
            if !map.keys().eq(selected.iter()) {
                return Err("Offset maps must cover exactly the selected partitions".into());
            }
        }
        Ok(selected.clone())
    }

    pub fn initial(
        &self,
        id: i32,
        low: i64,
        high: i64,
        time_seek: Option<i64>,
    ) -> Result<Cursor, String> {
        let start = if let Some(offset) = time_seek {
            if offset == -1 { high } else { offset.min(high) }
        } else if self.latest {
            high
        } else if let Some(offsets) = &self.from {
            offsets[&id]
        } else {
            low
        };
        let stop = self.until.as_ref().map_or(high, |ends| ends[&id]);
        if low < 0 || start < low || start > stop || stop > high {
            return Err(format!(
                "Range for partition {id} is outside the retained, committed interval or reversed"
            ));
        }
        Ok(Cursor {
            low,
            start,
            next: start,
            end: (!self.follow).then_some(stop),
            visible: high,
            epoch: None,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cursor {
    pub low: i64,
    pub start: i64,
    pub next: i64,
    pub end: Option<i64>,
    pub visible: i64,
    pub epoch: Option<i32>,
}
impl Cursor {
    pub fn done(&self) -> bool {
        self.end == Some(self.next)
    }
    pub fn clamp(&self, n: i64) -> i64 {
        self.end.map_or(n, |e| e.min(n))
    }
    pub fn validate(&self, id: i32, low: i64, high: i64) -> Result<(), String> {
        if self.start < 0
            || self.start > self.next
            || self.next < low
            || self.next > high
            || self.end.is_some_and(|end| end > high || self.next > end)
        {
            return Err(format!(
                "Kafka partition {id} lost required offsets or changed history. Start a new session"
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cut {
    pub partitions: BTreeMap<i32, Cursor>,
    pub lower: Option<Timestamp>,
    pub upper: Option<Timestamp>,
}
impl Cut {
    pub fn new(range: &Range) -> Self {
        Self {
            partitions: BTreeMap::new(),
            lower: range.lower,
            upper: range.upper,
        }
    }
    pub fn complete(&self) -> bool {
        self.partitions.values().all(Cursor::done)
    }
    pub fn selected_time(&self, ts: Timestamp) -> Result<bool, String> {
        if self.lower.is_some() && ts < 0 {
            return Err("Kafka timestamp unavailable for a time-bounded scan".into());
        }
        Ok(self.lower.is_none_or(|t| ts >= t) && self.upper.is_none_or(|t| ts < t))
    }
    pub fn report(&self, source: &mut Value) {
        source["partitions"]=Value::Array(self.partitions.iter().map(|(id,p)|json!({
            "partition":id,"start":p.start.to_string(),"next":p.next.to_string(),
            "end":p.end.map(|e|e.to_string()),"retainedFrom":p.low.to_string(),
            "visibleEnd":p.visible.to_string(),"lagOffsets":(p.visible-p.next).max(0).to_string()
        })).collect());
        if let Some(start) = self.lower {
            source["timestampFrom"] = json!(stamp(start));
            source["timestampUntil"] = json!(self.upper.and_then(stamp));
            source["retentionMayLimitHistory"] = json!(
                self.partitions
                    .values()
                    .any(|c| c.low > 0 && c.start <= c.low)
            );
        }
    }
}
