use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

pub mod sources;
pub mod store;

pub use store::{AuditError, AuditStore, CacheState, Remasked, Ttl, ttl_of};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Command,
    FileRead,
    FileWrite,
    ToolCall,
    ToolResult,
    Thinking,
    Text,
    SecretUse,
    Policy,
    Net,
    Child,
    Redaction,
    Request,
    Response,
    Output,
    Audit,
}

impl Kind {
    pub const ALL: [Kind; 16] = [
        Kind::Command,
        Kind::FileRead,
        Kind::FileWrite,
        Kind::ToolCall,
        Kind::ToolResult,
        Kind::Thinking,
        Kind::Text,
        Kind::SecretUse,
        Kind::Policy,
        Kind::Net,
        Kind::Child,
        Kind::Redaction,
        Kind::Request,
        Kind::Response,
        Kind::Output,
        Kind::Audit,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Command => "command",
            Kind::FileRead => "file_read",
            Kind::FileWrite => "file_write",
            Kind::ToolCall => "tool_call",
            Kind::ToolResult => "tool_result",
            Kind::Thinking => "thinking",
            Kind::Text => "text",
            Kind::SecretUse => "secret_use",
            Kind::Policy => "policy",
            Kind::Net => "net",
            Kind::Child => "child",
            Kind::Redaction => "redaction",
            Kind::Request => "request",
            Kind::Response => "response",
            Kind::Output => "output",
            Kind::Audit => "audit",
        }
    }

    pub fn parse(text: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.as_str() == text)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    PreHook,
    PostHook,
    Shim,
    Gate,
    Secret,
    Proxy,
    Transcript,
    Engineer,
    App,
    #[default]
    Unknown,
}

impl Source {
    pub const ALL: [Source; 10] = [
        Source::PreHook,
        Source::PostHook,
        Source::Shim,
        Source::Gate,
        Source::Secret,
        Source::Proxy,
        Source::Transcript,
        Source::Engineer,
        Source::App,
        Source::Unknown,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Source::PreHook => "pre_hook",
            Source::PostHook => "post_hook",
            Source::Shim => "shim",
            Source::Gate => "gate",
            Source::Secret => "secret",
            Source::Proxy => "proxy",
            Source::Transcript => "transcript",
            Source::Engineer => "engineer",
            Source::App => "app",
            Source::Unknown => "unknown",
        }
    }

    pub fn parse(text: &str) -> Option<Source> {
        Source::ALL.into_iter().find(|s| s.as_str() == text)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Redacted {
    text: String,
    full: usize,
}

impl Redacted {
    pub(crate) fn new(text: String) -> Self {
        let full = text.len();
        Self { text, full }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn full(&self) -> usize {
        self.full
    }
}

impl std::fmt::Debug for Redacted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Redacted({} of {} bytes)", self.text.len(), self.full)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolUse {
    pub id: String,
    pub name: String,
    pub input: String,
    pub size: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub at: OffsetDateTime,
    pub session: Option<String>,
    pub repo: Option<String>,
    pub kind: Kind,
    pub actor: String,
    pub subject: String,
    pub cwd: Option<String>,
    pub outcome: String,
    pub payload: Option<String>,
    pub policy_rule: Option<String>,
    pub parent: Option<i64>,
    pub source: Source,
    pub tool_use_id: Option<String>,
    pub request_id: Option<String>,
    pub wire_bytes: Option<u64>,
    pub hits: Option<u32>,
    pub redacted: Option<Redacted>,
    pub tool_uses: Vec<ToolUse>,
    pub model: Option<String>,
    pub tokens: Option<u64>,
}

impl Entry {
    pub fn new(kind: Kind, actor: &str, subject: &str, outcome: &str) -> Self {
        Self {
            at: OffsetDateTime::now_utc(),
            session: None,
            repo: None,
            kind,
            actor: actor.to_owned(),
            subject: subject.to_owned(),
            cwd: None,
            outcome: outcome.to_owned(),
            payload: None,
            policy_rule: None,
            parent: None,
            source: Source::Unknown,
            tool_use_id: None,
            request_id: None,
            wire_bytes: None,
            hits: None,
            redacted: None,
            tool_uses: Vec::new(),
            model: None,
            tokens: None,
        }
    }

    #[must_use]
    pub fn with_source(mut self, source: Source) -> Self {
        self.source = source;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TraceRow {
    pub id: i64,
    pub at: String,
    pub kind: String,
    pub actor: String,
    pub subject: String,
    pub outcome: String,
    pub parent: Option<i64>,
    pub tool_use_id: Option<String>,
    pub hits: Option<u32>,
    pub model: Option<String>,
    pub tokens: Option<u64>,
    pub asked_by: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Hit {
    pub id: i64,
    pub at: String,
    pub session: String,
    pub repo: Option<String>,
    pub kind: String,
    pub actor: String,
    pub subject: String,
    pub cwd: Option<String>,
    pub outcome: String,
    pub policy_rule: Option<String>,
    pub parent: Option<i64>,
    pub source: String,
    pub excerpt: Option<String>,
    pub truncated: bool,
    pub tool_use_id: Option<String>,
    pub tool: Option<String>,
    pub wire_bytes: Option<u64>,
    pub hits: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detail {
    pub hit: Hit,
    pub payload: Option<String>,
    pub cut: bool,
    pub unreadable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Why {
    pub response: i64,
    pub request: Option<i64>,
    pub text: Vec<String>,
    pub tool: String,
    pub input: String,
    pub inferred: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exchange {
    pub request: Detail,
    pub response: Option<Detail>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    pub body: Option<String>,
    pub hits: Vec<SentHit>,
    pub omitted: Option<u64>,
    pub parts: Option<SentParts>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentHit {
    pub rule: String,
    pub excerpt: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SentParts {
    pub system: u64,
    pub tools: u64,
    pub messages: u64,
    pub cached: Option<u64>,
}

impl Sent {
    pub fn of(payload: &serde_json::Value) -> Self {
        let hits = payload["hits"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|h| {
                Some(SentHit {
                    rule: h["rule"].as_str()?.to_owned(),
                    excerpt: h["excerpt"].as_str().unwrap_or_default().to_owned(),
                })
            })
            .collect();
        let p = &payload["parts"];
        let parts = (|| {
            Some(SentParts {
                system: p["system"].as_u64()?,
                tools: p["tools"].as_u64()?,
                messages: p["messages"].as_u64()?,
                cached: p["cached"].as_u64(),
            })
        })();
        Self {
            body: payload["body"].as_str().map(str::to_owned),
            hits,
            omitted: payload["omitted"]["messages"].as_u64(),
            parts,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Traffic {
    pub requests: u64,
    pub bytes_out: u64,
    pub bytes_in: u64,
    pub hits: u64,
    pub denials: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filters {
    pub session: Option<String>,
    pub repo: Option<String>,
    pub kind: Option<String>,
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default)]
    pub parent: Option<i64>,
    #[serde(default)]
    pub tool_use_id: Option<String>,
    #[serde(default)]
    pub has_hits: bool,
    #[serde(default)]
    pub actor: Option<String>,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub after: Option<i64>,
    #[serde(skip)]
    pub ascending: bool,
    pub since: Option<String>,
    pub until: Option<String>,
    pub limit: Option<u32>,
}

impl mono_core::audit::Trail for AuditStore {
    fn engineer(&self, subject: &str, outcome: &str) -> Result<(), mono_core::audit::TrailError> {
        self.append(Entry::new(Kind::Audit, "engineer", subject, outcome))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
