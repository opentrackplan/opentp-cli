//! Small, read-only view over the same import proposal as the CLI.
use super::{MAX_BYTES, Snapshot};
use crate::{import, model::numbers::encode};
use serde_json::{Value, json};

pub fn review(s: &Snapshot, args: &Value) -> Result<Value, String> {
    if args.as_object().is_none_or(|map| {
        map.keys()
            .any(|k| !matches!(k.as_str(), "yaml" | "allowReplacements"))
    }) {
        return Err("A batch preview accepts only yaml and allowReplacements.".into());
    }
    if s.plan.pinned.is_some() {
        return Err("Preview event changes in the source plan repository. This application consumes a pinned plan.".into());
    }
    let source = args["yaml"]
        .as_str()
        .filter(|v| !v.is_empty() && v.encode_utf16().count() <= 1_000_000)
        .ok_or("Supply up to 1,000,000 UTF-16 code units or use opentp import --dry-run --json.")?;
    let replace = args
        .get("allowReplacements")
        .map_or(Some(false), Value::as_bool)
        .ok_or("allowReplacements must be a boolean")?;
    let proposal = import::preview(&s.plan, source, replace, &s.fail_on, &s.revision)?;
    let mut data = json!({
        "documents":proposal.documents,
        "eventCount":proposal.events.len(),
        "errorCount":proposal.errors.len(),
        "warningCount":proposal.warnings.len(),
        "localValid":proposal.errors.is_empty(),
        "complete":proposal.skipped_checks.is_empty(),
        "valid":proposal.errors.is_empty() && proposal.skipped_checks.is_empty(),
        "skippedCheckCount":proposal.skipped_checks.len(),
        "truncated":false,
    });
    if let Some(id) = &proposal.preview_id {
        data["previewId"] = json!(id);
    }
    let mut budget = MAX_BYTES - 1024;
    let mut truncated = false;
    for (field,rows) in [
        ("skippedChecks",proposal.skipped_checks),
        ("errors",proposal.errors.iter().map(|p|json!(p)).collect()),
        ("warnings",proposal.warnings.iter().map(|p|json!(p)).collect()),
        ("events",proposal.events.iter().map(|e|json!({
            "document":e.document,"line":e.line,"key":e.key,"file":e.file,"replaces":e.replaces,
            "action":if e.replaces {"replace"} else {"create"}
        })).collect()),
    ] {
        let mut output=vec![];
        for row in rows {
            let item=encode(&row,true);
            let cost=item.len()+item.lines().count()*4+6;
            if cost>budget {truncated=true;break;}
            budget-=cost;
            output.push(row);
        }
        data[field]=Value::Array(output);
    }
    if truncated {
        data["truncated"] = true.into();
        data["note"]="Incomplete review. Run opentp import <file> --dry-run --json locally for all decisions and diagnostics.".into();
    }
    Ok(data)
}
