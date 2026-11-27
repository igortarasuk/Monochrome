use std::sync::PoisonError;

use rusqlite::params;
use serde::Serialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::{AuditError, AuditStore, whole};

const LOOK_BACK: u32 = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Ttl {
    FiveMinutes,
    OneHour,
}

impl Ttl {
    pub fn duration(self) -> time::Duration {
        match self {
            Ttl::FiveMinutes => time::Duration::minutes(5),
            Ttl::OneHour => time::Duration::hours(1),
        }
    }

    fn parse(word: Option<&str>) -> Option<Self> {
        match word {
            None | Some("5m") => Some(Ttl::FiveMinutes),
            Some("1h") => Some(Ttl::OneHour),
            Some(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CacheState {
    pub ttl: Option<Ttl>,
    #[serde(with = "time::serde::rfc3339")]
    pub last_response_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    pub model: Option<String>,
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub rewrite_tokens: u64,
}

impl CacheState {
    pub fn expired(&self, now: OffsetDateTime) -> Option<bool> {
        self.expires_at.map(|at| now >= at)
    }
}

pub fn ttl_of(request: &str) -> Option<Ttl> {
    let plain = request.replace("\\\"", "\"");
    let mut found: Option<Ttl> = None;
    let mut rest = plain.as_str();
    while let Some(at) = rest.find("\"cache_control\":{") {
        rest = &rest[at + "\"cache_control\":{".len()..];
        let end = rest.find('}').unwrap_or(rest.len());
        let inside = &rest[..end];
        let word = inside.find("\"ttl\":\"").map(|t| {
            let v = &inside[t + "\"ttl\":\"".len()..];
            &v[..v.find('"').unwrap_or(v.len())]
        });
        if let Some(t) = Ttl::parse(word) {
            found = Some(found.map_or(t, |f| f.min(t)));
        }
    }
    found
}

struct Usage {
    input: u64,
    cache_read: u64,
    cache_write: u64,
}

fn usage_of(payload: &str) -> Option<Usage> {
    let v: serde_json::Value = serde_json::from_str(payload).ok()?;
    let u = &v["usage"];
    let n = |k: &str| u[k].as_u64();
    Some(Usage {
        input: n("input")?,
        cache_read: n("cache_read").unwrap_or(0),
        cache_write: n("cache_write").unwrap_or(0),
    })
}

fn full(bytes: &[u8]) -> String {
    let plain = zstd::stream::decode_all(bytes).unwrap_or_default();
    String::from_utf8_lossy(&plain).into_owned()
}

type Row = (String, Option<String>, Option<Vec<u8>>, Option<Vec<u8>>);

impl AuditStore {
    pub fn cache(&self, session: &str) -> Result<Option<CacheState>, AuditError> {
        let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        let mut stmt = conn.prepare(
            "SELECT r.at, r.model, rp.bytes, qp.bytes
             FROM audit_event r
             LEFT JOIN audit_payload rp ON rp.id = r.payload_ref
             LEFT JOIN audit_event q ON q.id = r.parent
             LEFT JOIN audit_payload qp ON qp.id = q.payload_ref
             WHERE r.session = ?1 AND r.kind = 'response' AND r.outcome = 'status:200'
               AND r.source = 'proxy'
             ORDER BY r.id DESC LIMIT ?2",
        )?;
        let rows: Vec<Row> = stmt
            .query_map(params![session, LOOK_BACK], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<Result<_, _>>()?;
        let read: Vec<(Row, Usage)> = rows
            .into_iter()
            .filter_map(|row| {
                let usage = usage_of(&full(row.2.as_deref()?))?;
                Some((row, usage))
            })
            .collect();
        let cached = |u: &Usage| u.cache_read + u.cache_write > 0;
        let picked = read
            .iter()
            .position(|(_, u)| cached(u))
            .or((!read.is_empty()).then_some(0));
        let Some(((at, model, _, request), u)) = picked.map(|i| &read[i]) else {
            return Ok(None);
        };
        let Ok(at) = OffsetDateTime::parse(at, &Rfc3339) else {
            return Ok(None);
        };
        let ttl = request
            .as_deref()
            .and_then(whole)
            .and_then(|(text, _)| ttl_of(&text));
        Ok(Some(CacheState {
            ttl,
            last_response_at: at,
            expires_at: ttl.map(|t| at + t.duration()),
            model: model.clone(),
            input: u.input,
            cache_read: u.cache_read,
            cache_write: u.cache_write,
            rewrite_tokens: u.input + u.cache_read + u.cache_write,
        }))
    }
}

#[cfg(test)]
mod tests;
