use std::fmt::Write as _;

use mono_agents::audit::{AuditStore, Sent};
use mono_agents::harness::Usage;
use serde_json::Value;

use crate::views::projects::abbrev;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Gate {
    Pending,
    Missing,
    Unread(String),
    Seen { masked: Vec<String>, body: String },
}

impl Gate {
    pub(crate) fn asked_again(&self) -> bool {
        match self {
            Self::Pending => true,
            Self::Unread(why) => why != NO_ARCHIVE,
            Self::Missing | Self::Seen { .. } => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) n: usize,
    pub(crate) usage: Usage,
    pub(crate) gate: Gate,
}

pub(crate) const PENDING: &str = "the gateway has not stored this request yet";
pub(crate) const UNREAD: &str = "the gateway's archive could not be read";
pub(crate) const STOPPED: &str = "the read stopped before it finished";
pub(crate) const NO_ARCHIVE: &str = "no audit archive is open";

pub(crate) const MISSING: &str = "this request did not go through the gateway";

pub(crate) const TURN: &str = "→ API · turn";

pub(crate) fn turn_label(reqs: &[&Request]) -> String {
    let prompt = |u: &Usage| u.input + u.cache_read + u.cache_write;
    let n = reqs.len();
    let mut s = format!("{TURN}: {n} request{}", if n == 1 { "" } else { "s" });
    if let Some(last) = reqs.last() {
        let _ = write!(s, " · {} ctx", abbrev(prompt(&last.usage)));
    }
    let all: u64 = reqs.iter().map(|r| prompt(&r.usage)).sum();
    let read: u64 = reqs.iter().map(|r| r.usage.cache_read).sum();
    if let Some(p) = (read * 100).checked_div(all) {
        let _ = write!(s, " · cache {p}%");
    }
    let masked: usize = reqs.iter().filter_map(|r| r.masked()).sum();
    if masked > 0 {
        let _ = write!(s, " · {masked} masked");
    }
    s
}

impl Request {
    pub(crate) fn label(&self) -> String {
        let u = &self.usage;
        let prompt = u.input + u.cache_read + u.cache_write;
        let mut s = format!(
            "#{} · {} in · {} cached",
            self.n,
            abbrev(prompt),
            abbrev(u.cache_read)
        );
        if let Some(o) = u.output {
            let _ = write!(s, " · {} out", abbrev(o));
        }
        if let Some(n) = self.masked() {
            let _ = write!(s, " · {n} masked");
        }
        s
    }

    pub(crate) fn masked(&self) -> Option<usize> {
        match &self.gate {
            Gate::Seen { masked, .. } => Some(masked.len()),
            Gate::Pending | Gate::Missing | Gate::Unread(_) => None,
        }
    }
}

fn block(b: &Value) -> String {
    let text = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    match b["type"].as_str().unwrap_or_default() {
        "text" => text(&b["text"]),
        "tool_result" => format!("[tool result]\n{}", text(&b["content"])),
        "tool_use" => format!("[tool call {}]", b["name"].as_str().unwrap_or("?")),
        "thinking" => "[thinking]".to_owned(),
        other => format!("[{other}]"),
    }
}

pub(crate) fn gate_of(stored: &Sent) -> Gate {
    let masked = stored
        .hits
        .iter()
        .map(|h| format!("{} · {}", h.rule, h.excerpt.replace('\n', " ")))
        .collect();
    let sent: Value = stored
        .body
        .as_deref()
        .and_then(|b| serde_json::from_str(b).ok())
        .unwrap_or(Value::Null);
    let mut parts: Vec<String> = Vec::new();
    if let Some(n) = stored.omitted {
        parts.push(format!("… {n} earlier messages, as in the request before"));
    }
    for m in sent["messages"].as_array().into_iter().flatten() {
        let role = m["role"].as_str().unwrap_or("?");
        let content = match &m["content"] {
            Value::String(s) => s.clone(),
            Value::Array(blocks) => blocks.iter().map(block).collect::<Vec<_>>().join("\n"),
            _ => String::new(),
        };
        parts.push(format!("{role}:\n{content}"));
    }
    Gate::Seen {
        masked,
        body: parts.join("\n\n"),
    }
}

pub(crate) fn read(
    store: &AuditStore,
    session: &str,
    ids: &[String],
) -> Result<Vec<(String, Option<Gate>)>, String> {
    let mut out = Vec::new();
    for id in ids {
        let gate = store
            .sent(session, id)
            .map_err(mono_core::err::text)?
            .map(|s| gate_of(&s));
        out.push((id.clone(), gate));
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
