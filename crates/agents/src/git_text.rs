use std::path::Path;
use std::time::Duration;

use mono_core::redact::{Ctx, Rules};
use mono_git::run::Git;
use serde_json::{Map, Value};

use crate::memory::gc::{PassSpec, ask_fork};

type Record = Map<String, Value>;

const KEYS: [&str; 5] = ["subject", "title", "message", "body", "branch"];
const LOCAL: Duration = Duration::from_secs(30);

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

fn out(git: &Git, cwd: &Path, argv: &[&str]) -> String {
    git.run(cwd, argv, LOCAL)
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

fn branch(git: &Git, cwd: &Path) -> Option<String> {
    let name = out(git, cwd, &["symbolic-ref", "--short", "-q", "HEAD"]);
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

pub fn staged(git: &Git, cwd: &Path) -> Result<Staged, String> {
    let summary = out(git, cwd, &["diff", "--cached", "--stat", "--", "."]);
    let patch = out(git, cwd, &["diff", "--cached", "--no-ext-diff", "--", "."]);
    if summary.trim().is_empty() && patch.trim().is_empty() {
        return Err("Nothing is staged to describe".into());
    }
    Ok(Staged {
        branch: branch(git, cwd),
        summary,
        patch,
    })
}

pub fn range(git: &Git, cwd: &Path, default: &str) -> Result<Range, String> {
    let head = branch(git, cwd).ok_or("Not on a branch")?;
    let remote = mono_git::base::remote_for(git, cwd, default);
    let base_ref = match remote {
        Some(r)
            if git
                .run(
                    cwd,
                    &[
                        "rev-parse",
                        "--verify",
                        "--quiet",
                        &format!("refs/remotes/{r}/{default}"),
                    ],
                    LOCAL,
                )
                .is_ok() =>
        {
            format!("{r}/{default}")
        }
        _ => default.to_owned(),
    };
    let spec = format!("{base_ref}...HEAD");
    let commits = out(
        git,
        cwd,
        &["log", "--format=%s", &format!("{base_ref}..HEAD")],
    );
    let stat = out(git, cwd, &["diff", "--stat", &spec]);
    let patch = out(git, cwd, &["diff", "--no-ext-diff", &spec]);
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
        &limit(&masked(rules, &s.patch), 40_000),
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
        &limit(&masked(rules, &r.patch), 40_000),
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
