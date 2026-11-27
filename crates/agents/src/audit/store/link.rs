use std::sync::PoisonError;

use rusqlite::{OptionalExtension as _, params};

use super::{AuditError, AuditStore, whole};
use crate::audit::{Exchange, Kind, Sent, Traffic, Why};

const INFER_SCAN: u32 = 200;

struct Link {
    response: i64,
    request: Option<i64>,
    tool: String,
    input: String,
}

fn runs(input: &str, argv: &[String]) -> bool {
    let command: String = serde_json::from_str::<serde_json::Value>(input)
        .ok()
        .and_then(|v| v["command"].as_str().map(str::to_owned))
        .unwrap_or_default();
    let words: Vec<&str> = command.split_whitespace().collect();
    let Some((program, rest)) = argv.split_first() else {
        return false;
    };
    let name = program.rsplit('/').next().unwrap_or(program);
    let has = |w: &str| words.iter().any(|x| x.trim_matches(['\'', '"']) == w);
    (has(name) || has(program)) && rest.iter().all(|a| has(a))
}

impl AuditStore {
    fn link_of(&self, tool_use_id: &str) -> Result<Option<Link>, AuditError> {
        let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(conn
            .query_row(
                "SELECT response_event, request_event, tool, input
                 FROM audit_tool_use WHERE tool_use_id = ?1",
                params![tool_use_id],
                |r| {
                    Ok(Link {
                        response: r.get(0)?,
                        request: r.get(1)?,
                        tool: r.get(2)?,
                        input: r.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    fn inferred(
        &self,
        session: &str,
        event: i64,
        argv: &[String],
    ) -> Result<Option<Link>, AuditError> {
        let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        let mut stmt = conn.prepare(
            "SELECT t.response_event, t.request_event, t.tool, t.input
             FROM audit_tool_use t JOIN audit_event r ON r.id = t.response_event
             WHERE r.session = ?1 AND r.id < ?2 AND t.tool = 'Bash'
             ORDER BY r.id DESC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![session, event, INFER_SCAN], |r| {
            Ok(Link {
                response: r.get(0)?,
                request: r.get(1)?,
                tool: r.get(2)?,
                input: r.get(3)?,
            })
        })?;
        for row in rows {
            let link = row?;
            if runs(&link.input, argv) {
                return Ok(Some(link));
            }
        }
        Ok(None)
    }

    fn response_texts(&self, id: i64) -> Result<Vec<String>, AuditError> {
        let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        let bytes: Option<Vec<u8>> = conn
            .query_row(
                "SELECT p.bytes FROM audit_event e
                 JOIN audit_payload p ON p.id = e.payload_ref WHERE e.id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(bytes
            .and_then(|b| whole(&b))
            .map(|(t, _)| crate::proxy::record::stored_texts(&t))
            .unwrap_or_default())
    }

    pub fn why(&self, id: i64) -> Result<Option<Why>, AuditError> {
        let row: Option<(String, String, String, String, Option<String>)> = {
            let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
            conn.query_row(
                "SELECT kind, source, session, subject, tool_use_id
                 FROM audit_event WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?
        };
        let Some((kind, source, session, subject, tool_use_id)) = row else {
            return Ok(None);
        };
        let (link, inferred) = match tool_use_id {
            Some(t) => (self.link_of(&t)?, false),
            None if source == "shim" && kind == Kind::Command.as_str() => {
                let argv: Vec<String> = serde_json::from_str(&subject).unwrap_or_default();
                (self.inferred(&session, id, &argv)?, true)
            }
            None => (None, false),
        };
        let Some(link) = link else {
            return Ok(None);
        };
        Ok(Some(Why {
            response: link.response,
            request: link.request,
            text: self.response_texts(link.response)?,
            tool: link.tool,
            input: link.input,
            inferred,
        }))
    }

    pub fn exchange(&self, id: i64) -> Result<Option<Exchange>, AuditError> {
        let pair: Option<(String, Option<i64>)> = {
            let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
            conn.query_row(
                "SELECT kind, parent FROM audit_event WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
        };
        let request = match pair {
            Some((k, _)) if k == Kind::Request.as_str() => id,
            Some((k, Some(parent))) if k == Kind::Response.as_str() => parent,
            _ => return Ok(None),
        };
        let response: Option<i64> = {
            let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
            conn.query_row(
                "SELECT id FROM audit_event WHERE parent = ?1 AND kind = 'response'
                 ORDER BY id LIMIT 1",
                params![request],
                |r| r.get(0),
            )
            .optional()?
        };
        let Some(request) = self.detail(request)? else {
            return Ok(None);
        };
        let response = match response {
            Some(r) => self.detail(r)?,
            None => None,
        };
        Ok(Some(Exchange { request, response }))
    }

    pub fn request_of(&self, session: &str, request_id: &str) -> Result<Option<i64>, AuditError> {
        let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        let found = conn
            .query_row(
                "SELECT parent FROM audit_event
                 WHERE kind = 'response' AND request_id = ?1 AND session = ?2
                 ORDER BY id DESC LIMIT 1",
                params![request_id, session],
                |r| r.get::<_, Option<i64>>(0),
            )
            .optional()?;
        Ok(found.flatten())
    }

    pub fn sent(&self, session: &str, request_id: &str) -> Result<Option<Sent>, AuditError> {
        let Some(row) = self.request_of(session, request_id)? else {
            return Ok(None);
        };
        let payload = self
            .payload(row)?
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .unwrap_or(serde_json::Value::Null);
        Ok(Some(Sent::of(&payload)))
    }

    pub fn payload(&self, id: i64) -> Result<Option<String>, AuditError> {
        use std::io::Read as _;
        let bytes: Option<Option<Vec<u8>>> = {
            let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
            conn.query_row(
                "SELECT p.bytes FROM audit_event e
                 LEFT JOIN audit_payload p ON p.id = e.payload_ref
                 WHERE e.id = ?1 AND e.kind != 'secret_use'",
                params![id],
                |r| r.get(0),
            )
            .optional()?
        };
        let Some(bytes) = bytes.flatten() else {
            return Ok(None);
        };
        let mut plain = Vec::new();
        let cap = super::PAYLOAD_MAX as u64;
        let read = zstd::stream::read::Decoder::new(&bytes[..])
            .and_then(|d| d.take(cap).read_to_end(&mut plain));
        Ok(read
            .ok()
            .map(|_| String::from_utf8_lossy(&plain).into_owned()))
    }

    pub fn traffic(&self, session: &str) -> Result<Traffic, AuditError> {
        let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        let n = |v: i64| u64::try_from(v).unwrap_or(0);
        Ok(conn.query_row(
            "SELECT
               COALESCE(SUM(kind = 'request'), 0),
               COALESCE(SUM(CASE WHEN kind = 'request' THEN wire_bytes END), 0),
               COALESCE(SUM(CASE WHEN kind = 'response' THEN wire_bytes END), 0),
               COALESCE(SUM(CASE WHEN kind IN ('request', 'response') THEN hits END), 0),
               COALESCE(SUM(kind = 'request' AND outcome = 'denied'), 0)
             FROM audit_event WHERE session = ?1 AND source = 'proxy'",
            params![session],
            |r| {
                Ok(Traffic {
                    requests: n(r.get(0)?),
                    bytes_out: n(r.get(1)?),
                    bytes_in: n(r.get(2)?),
                    hits: n(r.get(3)?),
                    denials: n(r.get(4)?),
                })
            },
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::runs;

    #[test]
    fn an_argv_matches_a_command_holding_each_word() {
        let input = r#"{"command":"cd /srv && ssh deploy@db.example.com 'uptime'"}"#;
        let argv = |w: &[&str]| w.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(runs(
            input,
            &argv(&["/usr/bin/ssh", "deploy@db.example.com", "uptime"])
        ));
        assert!(!runs(input, &argv(&["/usr/bin/ssh", "other.example.com"])));
        assert!(!runs(input, &[]));
        assert!(!runs("not json", &argv(&["ssh"])));
    }
}
