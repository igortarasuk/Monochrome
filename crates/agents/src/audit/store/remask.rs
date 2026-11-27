use std::sync::OnceLock;

use mono_core::redact::{Ctx, Named, Rule, Rules, builtin_rules};
use rusqlite::{Connection, params};

use super::{FTS_MAX, cut, digest_hex};

fn list() -> Vec<Rule> {
    builtin_rules()
        .into_iter()
        .map(|mut r| {
            if r.id == "long-word" {
                r.enabled = false;
            }
            r
        })
        .collect()
}

fn rules() -> &'static Rules {
    static ONE: OnceLock<Rules> = OnceLock::new();
    ONE.get_or_init(|| {
        let (rules, failed) = Rules::compile_or_none(&list());
        if let Some(e) = failed {
            tracing::error!("re-mask rules do not compile: {e}");
        }
        rules
    })
}

fn rules_with(values: &[Named]) -> Option<Rules> {
    if values.is_empty() {
        return None;
    }
    Rules::compile(&list(), values)
        .inspect_err(|e| tracing::error!("re-mask rules with values do not compile: {e}"))
        .ok()
}

fn redact_text(rules: &Rules, text: &str) -> String {
    let found = rules.find(text, &Ctx::archive());
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for s in found.spans.iter().filter(|s| s.class > 0) {
        out.push_str(&text[at..s.start]);
        out.extend(std::iter::repeat_n('*', s.end - s.start));
        at = s.end;
    }
    out.push_str(&text[at..]);
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Remasked {
    pub payloads: usize,
    pub changed: usize,
    pub subjects: usize,
}

pub(super) fn remask(conn: &mut Connection, values: &[Named]) -> rusqlite::Result<Remasked> {
    let own = rules_with(values);
    let rules = own.as_ref().unwrap_or_else(|| rules());
    let redact_text = |t: &str| redact_text(rules, t);
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut out = Remasked::default();
    let rows: Vec<(i64, Vec<u8>)> = tx
        .prepare("SELECT id, bytes FROM audit_payload")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (id, bytes) in rows {
        out.payloads += 1;
        let Ok(plain) = zstd::stream::decode_all(&bytes[..]) else {
            continue;
        };
        let text = String::from_utf8_lossy(&plain);
        let clean = redact_text(&text);
        if clean == text {
            continue;
        }
        out.changed += 1;
        let packed = super::pack(clean.as_bytes())?;
        tx.execute(
            "UPDATE audit_payload SET bytes = ?2, sha256 = ?3 WHERE id = ?1",
            params![id, packed, digest_hex(clean.as_bytes())],
        )?;
        let events: Vec<(i64, String)> = tx
            .prepare("SELECT id, subject FROM audit_event WHERE payload_ref = ?1")?
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for (event, subject) in events {
            tx.execute("DELETE FROM audit_fts WHERE rowid = ?1", [event])?;
            tx.execute(
                "INSERT INTO audit_fts (rowid, subject, body) VALUES (?1, ?2, ?3)",
                params![event, redact_text(&subject), cut(&clean, FTS_MAX)],
            )?;
        }
    }
    let events: Vec<(i64, String, Option<String>)> = tx
        .prepare("SELECT id, subject, cwd FROM audit_event")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    for (id, subject, cwd) in events {
        let s = redact_text(&subject);
        let c = cwd.as_deref().map(redact_text);
        if s == subject && c == cwd {
            continue;
        }
        out.subjects += 1;
        tx.execute(
            "UPDATE audit_event SET subject = ?2, cwd = ?3 WHERE id = ?1",
            params![id, s, c],
        )?;
        if s != subject {
            let body: Option<String> = tx
                .query_row(
                    "SELECT p.bytes FROM audit_event e JOIN audit_payload p
                     ON p.id = e.payload_ref WHERE e.id = ?1",
                    [id],
                    |r| r.get::<_, Vec<u8>>(0),
                )
                .ok()
                .and_then(|b| zstd::stream::decode_all(&b[..]).ok())
                .map(|p| cut(&String::from_utf8_lossy(&p), FTS_MAX).to_owned());
            tx.execute("DELETE FROM audit_fts WHERE rowid = ?1", [id])?;
            tx.execute(
                "INSERT INTO audit_fts (rowid, subject, body) VALUES (?1, ?2, ?3)",
                params![id, s, body.unwrap_or_default()],
            )?;
        }
    }
    tx.commit()?;
    Ok(out)
}
