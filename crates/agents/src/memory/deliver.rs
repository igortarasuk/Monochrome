use std::collections::BTreeSet;
use std::fmt::Write as _;

use mono_core::domain::RepoId;
use mono_core::memory::{Record, RecordId, fts_query};
use mono_core::redact::redact_text;
use mono_core::store::profiles::Profiled;
use mono_core::store::{Result, Store, memory};

pub const OPENING_MAX: usize = 3;
pub const OPENING_CHARS: usize = 1_200;
pub const TOOL_MAX: usize = 2;
pub const TOOL_CHARS: usize = 600;
const TEXT_MAX: usize = 300;
pub const TOOL_CHANNEL_ON: bool = false;

pub fn opening(store: &Store, repo: RepoId, query: &str) -> Result<String> {
    opening_as(store, repo, &Profiled::Any, query)
}

pub fn opening_as(store: &Store, repo: RepoId, who: &Profiled, query: &str) -> Result<String> {
    let q = memory::Query {
        text: query.to_owned(),
        paths: Vec::new(),
        limit: OPENING_MAX,
        fresh_only: true,
    };
    let mut found = memory::recall_as(store.conn(), repo, who, &q)?;
    if fts_query(query).is_none() {
        found.retain(|r| r.pinned);
    }
    let (text, shown) = render("## Project memory (recalled)", &found, OPENING_CHARS);
    memory::bump_uses(store.conn(), &shown)?;
    Ok(text)
}

pub fn after_tool(
    store: &Store,
    repo: RepoId,
    paths: &[String],
    seen: &mut BTreeSet<RecordId>,
    on: bool,
) -> Result<Option<String>> {
    if !on || paths.is_empty() {
        return Ok(None);
    }
    let q = memory::Query {
        text: String::new(),
        paths: paths.to_vec(),
        limit: TOOL_MAX + seen.len(),
        fresh_only: true,
    };
    let fresh: Vec<Record> = memory::recall(store.conn(), repo, &q)?
        .into_iter()
        .filter(|r| r.links.iter().any(|l| paths.contains(&l.path)))
        .filter(|r| !seen.contains(&r.id))
        .take(TOOL_MAX)
        .collect();
    let (text, shown) = render("Project memory about this file:", &fresh, TOOL_CHARS);
    seen.extend(shown.iter().cloned());
    memory::bump_uses(store.conn(), &shown)?;
    Ok((!shown.is_empty()).then_some(text))
}

pub(crate) fn render(heading: &str, records: &[Record], cap: usize) -> (String, Vec<RecordId>) {
    let mut out = heading.to_owned();
    let mut shown = Vec::new();
    for r in records {
        let line = line(r);
        if out.chars().count() + 1 + line.chars().count() > cap {
            break;
        }
        out.push('\n');
        out.push_str(&line);
        shown.push(r.id.clone());
    }
    if shown.is_empty() {
        return (String::new(), shown);
    }
    (out, shown)
}

fn line(r: &Record) -> String {
    let text: String = r.text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = format!("- {}: {}", r.kind.as_str(), clip(&redact_text(&text)));
    if !r.links.is_empty() {
        let paths: Vec<&str> = r.links.iter().map(|l| l.path.as_str()).collect();
        let _ = write!(out, " (files: {})", paths.join(", "));
    }
    out
}

fn clip(text: &str) -> String {
    if text.chars().count() <= TEXT_MAX {
        return text.to_owned();
    }
    let head: String = text.chars().take(TEXT_MAX - 1).collect();
    format!("{}…", head.trim_end())
}

#[cfg(test)]
mod tests;
