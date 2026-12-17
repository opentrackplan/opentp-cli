use super::Issue;
use crate::{checks::UNMATCHED_EVENT_PATH, validation::overlap::weight};
use indexmap::IndexMap;
use std::fmt::Write;

fn block(s: &mut String, file: &str, lines: impl IntoIterator<Item = impl AsRef<Issue>>) {
    if !s.is_empty() {
        s.push('\n')
    }
    write!(s, "\n[{file}]").unwrap();
    for issue in lines {
        let issue = issue.as_ref();
        s.push_str(if issue.is_error() {
            "\n  ✗ "
        } else {
            "\n  ⚠ "
        });
        if !issue.path.is_empty() {
            write!(s, "{}: ", issue.path).unwrap()
        }
        s.push_str(&issue.message)
    }
}
impl AsRef<Issue> for Issue {
    fn as_ref(&self) -> &Issue {
        self
    }
}
/// Text groups skipped files even when CI promotes them to errors.
/// Keep the original issue list intact for counts and JSON reports.
pub fn validation(issues: &[&Issue]) -> String {
    let Some(first) = issues.first() else {
        return String::new();
    };
    let render = |items: &[&Issue]| {
        if first.is_error() {
            errors(items)
        } else {
            warnings(items, 20)
        }
    };
    let skipped = |issue: &&Issue| issue.rule.as_deref() == Some(UNMATCHED_EVENT_PATH);
    if !issues.iter().any(skipped) {
        return render(issues);
    }
    let (paths, other): (Vec<_>, Vec<_>) = issues.iter().copied().partition(skipped);
    let count = paths.len();
    let icon = if first.is_error() { "✗" } else { "⚠" };
    let noun = if count == 1 { "file" } else { "files" };
    let mut output = format!(
        "\n{icon} {count} YAML {noun} skipped ({UNMATCHED_EVENT_PATH})\n  {}",
        paths[0].message
    );
    const EXAMPLES: usize = 3;
    for issue in paths.iter().take(EXAMPLES) {
        write!(output, "\n  {:?}", issue.event).unwrap();
    }
    if count > EXAMPLES {
        write!(
            output,
            "\n  … {} more (--json lists all paths)",
            count - EXAMPLES
        )
        .unwrap();
    }
    if !other.is_empty() {
        output.push('\n');
        output.push_str(&render(&other));
    }
    output
}

type Groups<'a> = IndexMap<&'a str, Vec<&'a Issue>>;
pub fn errors(issues: &[&Issue]) -> String {
    let mut grouped = Groups::new();
    for issue in issues {
        grouped.entry(&issue.event).or_default().push(issue)
    }
    let mut output = String::new();
    for (file, list) in grouped {
        block(&mut output, file, list)
    }
    output
}
pub fn warnings(issues: &[&Issue], limit: usize) -> String {
    let (mut other, mut overlap) = (Groups::new(), Groups::new());
    let mut hidden = 0;
    for &issue in issues {
        let groups = if issue.rule.as_deref() == Some("overlap") {
            hidden += 1;
            &mut overlap
        } else {
            &mut other
        };
        groups.entry(&issue.event).or_default().push(issue)
    }
    let mut sorted: Vec<_> = overlap
        .into_iter()
        .map(|(k, list)| {
            (
                list.iter().map(|w| weight(&w.message)).sum::<usize>(),
                k,
                list,
            )
        })
        .collect();
    sorted.sort_by(|(a, k, _), (b, l, _)| {
        b.cmp(a)
            .then_with(|| k.encode_utf16().cmp(l.encode_utf16()))
    });
    let mut left = limit;
    for (_, file, list) in sorted {
        if left == 0 {
            break;
        }
        let n = left.min(list.len());
        other.entry(file).or_default().extend_from_slice(&list[..n]);
        left -= n;
        hidden -= n;
    }
    let mut output = String::new();
    for (file, list) in other {
        block(&mut output, file, list)
    }
    if hidden > 0 {
        if !output.is_empty() {
            output.push('\n')
        }
        write!(output,"… {hidden} more overlap warnings (--json lists all; set checks.severity.overlap in opentp.cli.yaml)").unwrap();
    }
    output
}
