use std::io::Read as _;

use mono_core::redact::{Action, Ctx, Rules, Surface, class};
use serde_json::{Value, json};

use super::rewrite::{BodyHit, Part, excerpt};
use crate::audit::{AuditStore, Entry, Kind, Redacted, Source, ToolUse};

pub(crate) const DECODED_MAX: usize = 16 * 1024 * 1024;

pub(crate) fn credential(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    matches!(
        n.as_str(),
        "authorization" | "proxy-authorization" | "cookie" | "set-cookie" | "x-api-key"
    ) || ["token", "secret", "key", "auth"]
        .iter()
        .any(|w| n.contains(w))
}

pub(crate) fn headers(map: &hyper::HeaderMap) -> Vec<(String, String)> {
    map.iter()
        .map(|(k, v)| {
            let value = if credential(k.as_str()) {
                "*".repeat(class(v.len()))
            } else {
                String::from_utf8_lossy(v.as_bytes()).into_owned()
            };
            (k.as_str().to_owned(), value)
        })
        .collect()
}

pub(crate) fn decode(bytes: &[u8], encoding: Option<&str>) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let limit = DECODED_MAX as u64;
    let read = match encoding.map(str::trim) {
        None | Some("" | "identity") => {
            out.extend_from_slice(&bytes[..bytes.len().min(DECODED_MAX)]);
            return Some(out);
        }
        Some("gzip" | "x-gzip") => flate2::read::GzDecoder::new(bytes)
            .take(limit)
            .read_to_end(&mut out),
        Some("deflate") => flate2::read::ZlibDecoder::new(bytes)
            .take(limit)
            .read_to_end(&mut out),
        Some(_) => return None,
    };
    if read.is_err() && out.is_empty() {
        return None;
    }
    Some(out)
}

pub(crate) struct Who<'a> {
    pub session: &'a str,
    pub repo: Option<&'a str>,
}

fn base(who: &Who<'_>, kind: Kind, subject: &str, outcome: &str) -> Entry {
    let mut e = Entry::new(kind, "agent", subject, outcome).with_source(Source::Proxy);
    e.session = Some(who.session.to_owned());
    e.repo = who.repo.map(str::to_owned);
    e
}

fn append(archive: Option<&AuditStore>, e: Entry) -> Option<i64> {
    archive?
        .append(e)
        .map_err(|err| tracing::warn!("proxy row not archived: {err}"))
        .ok()
}

fn outcome_of(action: Action) -> &'static str {
    match action {
        Action::Mask => "masked",
        Action::Deny => "denied",
        Action::Allow => "allowed",
    }
}

pub(crate) fn hits(
    archive: Option<&AuditStore>,
    who: &Who<'_>,
    parent: Option<i64>,
    hits: &[BodyHit],
) {
    for h in hits {
        let mut e = base(who, Kind::Redaction, &h.excerpt, outcome_of(h.hit.action));
        e.policy_rule = Some(h.hit.rule.clone());
        e.parent = parent;
        e.tool_use_id.clone_from(&h.tool_use_id);
        e.payload = Some(
            json!({
                "rule": h.hit.rule,
                "action": h.hit.action,
                "class": h.hit.class,
                "part": h.part,
                "excerpt": h.excerpt,
            })
            .to_string(),
        );
        append(archive, e);
    }
}

pub(crate) struct Sent<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub headers: Vec<(String, String)>,
    pub body: Option<&'a str>,
    pub hits: &'a [BodyHit],
    pub omitted: Option<(usize, i64)>,
    pub size: usize,
    pub outcome: &'a str,
    pub rule: Option<&'a str>,
    pub thinking_unmasked: usize,
    pub parts: Option<super::parts::Parts>,
}

pub(crate) fn request(archive: Option<&AuditStore>, who: &Who<'_>, s: &Sent<'_>) -> Option<i64> {
    let subject = format!("{} {}", s.method, s.path);
    let mut e = base(who, Kind::Request, &subject, s.outcome);
    e.policy_rule = s.rule.map(str::to_owned);
    e.wire_bytes = Some(u64::try_from(s.size).unwrap_or(u64::MAX));
    e.hits = Some(u32::try_from(s.hits.len()).unwrap_or(u32::MAX));
    let payload = json!({
        "method": s.method,
        "path": s.path,
        "headers": s.headers,
        "body": s.body,
        "hits": s.hits,
        "omitted": s.omitted.map(|(n, previous)| json!({"messages": n, "previous": previous})),
        "size": s.size,
        "thinking_unmasked": s.thinking_unmasked,
        "parts": s.parts,
    });
    e.redacted = Some(Redacted::new(payload.to_string()));
    append(archive, e)
}

pub(crate) struct Got {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub encoding: Option<String>,
    pub request_id: Option<String>,
    pub kept: Vec<u8>,
    pub total: u64,
    pub failed: Option<String>,
}

pub(crate) const INPUT_MAX: usize = 1024 * 1024;

#[derive(serde::Serialize)]
struct Shown {
    kind: String,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

pub(crate) fn response(
    archive: Option<&AuditStore>,
    who: &Who<'_>,
    parent: Option<i64>,
    got: Got,
    rules: &Rules,
) -> Option<i64> {
    let decoded = decode(&got.kept, got.encoding.as_deref());
    let raw = decoded
        .as_deref()
        .map(|d| String::from_utf8_lossy(d).into_owned());
    let ctx = Ctx {
        surface: Surface::Wire,
        ..Ctx::default()
    };
    let message = raw.as_deref().map(super::sse::read).unwrap_or_default();
    let mut found: Vec<BodyHit> = Vec::new();
    let mut blocks = Vec::new();
    let mut tool_uses = Vec::new();
    for b in &message.blocks {
        let masked = rules.apply(&b.text, &ctx);
        found.extend(masked.hits.iter().map(|h| BodyHit {
            hit: h.clone(),
            part: Part::Text,
            tool_use_id: b.id.clone(),
            excerpt: excerpt(&masked.text, h.start, h.len),
        }));
        if b.kind == "tool_use"
            && let (Some(id), Some(name)) = (&b.id, &b.name)
        {
            let input = crate::audit::store::cut(&masked.text, INPUT_MAX);
            tool_uses.push(ToolUse {
                id: id.clone(),
                name: name.clone(),
                input: input.to_owned(),
                size: masked.text.len(),
            });
        }
        blocks.push(Shown {
            kind: b.kind.clone(),
            text: masked.text,
            id: b.id.clone(),
            name: b.name.clone(),
        });
    }
    let body = raw
        .as_deref()
        .map(|t| rules.apply(t, &ctx).text)
        .filter(|m| {
            super::sse::read(m)
                .blocks
                .iter()
                .all(|b| rules.find(&b.text, &ctx).spans.iter().all(|s| s.class == 0))
        });
    let outcome = match &got.failed {
        Some(_) if got.status == 0 => "error".to_owned(),
        _ => format!("status:{}", got.status),
    };
    let subject = format!("{} {}", got.status, message.id.as_deref().unwrap_or(""));
    let mut e = base(who, Kind::Response, &subject, &outcome);
    e.parent = parent;
    e.request_id = got.request_id;
    e.wire_bytes = Some(got.total);
    e.hits = Some(u32::try_from(found.len()).unwrap_or(u32::MAX));
    e.tool_uses = tool_uses;
    e.model.clone_from(&message.model);
    e.tokens = message.tokens;
    let kept = u64::try_from(got.kept.len()).unwrap_or(u64::MAX);
    let payload = json!({
        "status": got.status,
        "headers": got.headers,
        "encoding": got.encoding,
        "blocks": blocks,
        "body": body,
        "raw_omitted": raw.is_some() && body.is_none(),
        "decoded": decoded.is_some(),
        "hits": found,
        "size": got.total,
        "cut": kept < got.total,
        "error": got.failed,
        "usage": message.usage,
    });
    e.redacted = Some(Redacted::new(payload.to_string()));
    let id = append(archive, e);
    hits(archive, who, id, &found);
    id
}

pub(crate) fn failure(
    archive: Option<&AuditStore>,
    who: &Who<'_>,
    parent: Option<i64>,
    why: &str,
) -> Option<i64> {
    let mut e = base(who, Kind::Response, "no response", "error");
    e.parent = parent;
    e.payload = Some(json!({"error": why}).to_string());
    append(archive, e)
}

pub(crate) fn stored_texts(payload: &str) -> Vec<String> {
    let v: Value = serde_json::from_str(payload).unwrap_or_default();
    v["blocks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["kind"] == "text")
        .filter_map(|b| b["text"].as_str().map(str::to_owned))
        .collect()
}

#[cfg(test)]
pub(crate) mod tests;
