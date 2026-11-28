use std::path::Path;

use mono_core::redact::{Ctx, Rules};
use mono_git::base;
use mono_git::read::{self, RangeText, StagedText};
use mono_git::run::Git;
use serde_json::{Map, Value};

use crate::memory::gc::{PassSpec, ask_fork};

type Record = Map<String, Value>;

const KEYS: [&str; 5] = ["subject", "title", "message", "body", "branch"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    pub branch: Option<String>,
    pub summary: String,
    pub patch: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Range {
    pub base: String,
    pub head: String,
    pub commits: String,
    pub stat: String,
    pub patch: String,
}

pub fn staged(git: &Git, cwd: &Path) -> Result<Staged, String> {
    let StagedText {
        stat: summary,
        patch,
    } = read::staged_text(git, cwd);
    if summary.trim().is_empty() && patch.trim().is_empty() {
        return Err("Nothing is staged to describe".into());
    }
    Ok(Staged {
        branch: read::current_branch(git, cwd),
        summary,
        patch,
    })
}

pub fn range(git: &Git, cwd: &Path, default: &str) -> Result<Range, String> {
    let head = read::current_branch(git, cwd).ok_or("Not on a branch")?;
    let remote = base::remote_for(git, cwd, default);
    let base_ref = base::compare_ref(git, cwd, remote.as_deref(), default);
    let RangeText {
        subjects: commits,
        stat,
        patch,
    } = read::range_text(git, cwd, &base_ref);
    if commits.trim().is_empty() && patch.trim().is_empty() {
        return Err("No commits to describe in a merge request".into());
    }
    Ok(Range {
        base: default.to_owned(),
        head,
        commits,
        stat,
        patch,
    })
}

fn masked(rules: &Rules, text: &str) -> String {
    rules.apply(text, &Ctx::wire()).text
}

/// How much more than a section's limit is masked, so a secret that straddles the cut is still
/// seen whole while a 32 MiB patch is not run through every rule.
const WINDOW: usize = 4;

fn whole_lines<'a>(cut: &'a str, of: &str) -> &'a str {
    if cut.len() == of.len() {
        return cut;
    }
    cut.rfind('\n').map_or(cut, |i| &cut[..i])
}

fn window(text: &str, max: usize) -> &str {
    whole_lines(prefix(text, max.saturating_mul(WINDOW)), text)
}

fn masked_section(rules: &Rules, text: &str, max: usize) -> String {
    let window = window(text, max);
    let clean = masked(rules, window);
    if window.len() == text.len() && units(&clean) <= max {
        return clean;
    }
    format!(
        "{}\n\n[truncated]",
        whole_lines(prefix(&clean, max), &clean)
    )
}

pub fn commit_prompt(s: &Staged, rules: &Rules) -> String {
    [
        "You write concise git commit messages.",
        "Return a JSON object with keys: subject, body.",
        "Do not call tools. Reply with JSON only.",
        "Rules:",
        "- subject must be imperative, <= 72 chars, and no trailing period",
        "- body can be empty string or short bullet points",
        "- capture the primary user-visible or developer-visible change",
        "",
        &format!("Branch: {}", s.branch.as_deref().unwrap_or("(detached)")),
        "",
        "Staged files:",
        &limit(&masked(rules, &s.summary), 6_000),
        "",
        "Staged patch:",
        &masked_section(rules, &s.patch, 40_000),
    ]
    .join("\n")
}

pub fn mr_prompt(r: &Range, rules: &Rules) -> String {
    [
        "You write source control change request content.",
        "Return a JSON object with keys: title, body.",
        "Do not call tools. Reply with JSON only.",
        "Rules:",
        "- title should be concise and specific",
        "- body must be markdown and include headings '## Summary' and '## Testing'",
        "- under Summary, provide short bullet points",
        "- under Testing, include bullet points with concrete checks or 'Not run' where appropriate",
        "",
        &format!("Base branch: {}", r.base),
        &format!("Head branch: {}", r.head),
        "",
        "Commits:",
        &limit(&masked(rules, &r.commits), 12_000),
        "",
        "Diff stat:",
        &limit(&masked(rules, &r.stat), 12_000),
        "",
        "Diff patch:",
        &masked_section(rules, &r.patch, 40_000),
    ]
    .join("\n")
}

pub fn parse_commit(raw: &str) -> Option<String> {
    let rec = parse_object(raw)?;
    let subject = ["subject", "title", "message"]
        .into_iter()
        .map(|k| field(&rec, k))
        .find(|v| !v.is_empty())
        .unwrap_or("");
    let subject = subject_line(subject);
    if subject.is_empty() {
        return None;
    }
    let body = commit_body(&rec);
    Some(if body.is_empty() {
        subject
    } else {
        format!("{subject}\n\n{body}")
    })
}

pub fn parse_mr(raw: &str) -> Option<(String, String)> {
    let rec = parse_object(raw)?;
    let title = first_line(trim(field(&rec, "title"))).to_owned();
    if title.is_empty() {
        return None;
    }
    Some((title, trim(field(&rec, "body")).to_owned()))
}

fn unusable(what: &str, said: &str) -> String {
    let snippet: String = said
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(240)
        .collect();
    if snippet.is_empty() {
        format!("Could not generate {what}. The session returned no text.")
    } else {
        format!("Could not generate {what}. Model replied: {snippet}")
    }
}

pub fn fork_commit_message(spec: &PassSpec<'_>) -> Result<String, String> {
    let staged = staged(spec.git, spec.cwd)?;
    let said = ask_fork(spec, &commit_prompt(&staged, spec.rules))?;
    parse_commit(&said).ok_or_else(|| unusable("a commit message", &said))
}

pub fn fork_mr_text(spec: &PassSpec<'_>, default: &str) -> Result<(String, String), String> {
    let range = range(spec.git, spec.cwd, default)?;
    let said = ask_fork(spec, &mr_prompt(&range, spec.rules))?;
    parse_mr(&said).ok_or_else(|| unusable("the merge request text", &said))
}

fn commit_body(rec: &Record) -> String {
    match rec.get("body") {
        Some(Value::String(v)) => trim(v).to_owned(),
        Some(Value::Array(items)) => trim(
            &items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .to_owned(),
        _ => String::new(),
    }
}

fn subject_line(raw: &str) -> String {
    let line = trim(first_line(trim(raw)).trim_end_matches('.'));
    if units(line) <= 72 {
        return line.to_owned();
    }
    prefix(line, 72).trim_end_matches(space).to_owned()
}

fn first_line(text: &str) -> &str {
    let line = text.split('\n').next().unwrap_or("");
    trim(line.strip_suffix('\r').unwrap_or(line))
}

fn limit(value: &str, max: usize) -> String {
    if units(value) <= max {
        return value.to_owned();
    }
    format!("{}\n\n[truncated]", prefix(value, max))
}

fn object_at(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let mut depth = 0i64;
    let mut in_string = false;
    let mut escaping = false;
    for (i, ch) in text[start..].char_indices() {
        if in_string {
            if escaping {
                escaping = false;
            } else if ch == '\\' {
                escaping = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[start..=start + i]);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_object(raw: &str) -> Option<Record> {
    let text = trim(raw);
    let mut from = 0;
    let mut fallback: Option<Record> = None;
    while from < text.len() {
        let Some(offset) = text[from..].find('{') else {
            break;
        };
        let start = from + offset;
        from = start + 1;
        let Some(json) = object_at(&text[start..]) else {
            continue;
        };
        let Ok(Value::Object(rec)) = serde_json::from_str::<Value>(json) else {
            continue;
        };
        if KEYS
            .iter()
            .any(|k| matches!(rec.get(*k), Some(Value::String(_))))
        {
            return Some(rec);
        }
        if fallback.is_none() {
            fallback = Some(rec);
        }
    }
    fallback
}

fn field<'a>(rec: &'a Record, key: &str) -> &'a str {
    rec.get(key).and_then(Value::as_str).unwrap_or("")
}

fn space(ch: char) -> bool {
    ch.is_whitespace() || ch == '\u{feff}'
}

fn trim(text: &str) -> &str {
    text.trim_matches(space)
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

fn prefix(text: &str, max: usize) -> &str {
    let mut count = 0;
    for (i, ch) in text.char_indices() {
        count += ch.len_utf16();
        if count > max {
            return &text[..i];
        }
    }
    text
}

#[cfg(test)]
mod tests;
