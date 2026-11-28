//! The registry of columns that hold masked text, and the re-mask that walks it.
//!
//! A writer binds a registered column only through `Redacted`, built for the column's surface:
//! `Precise` for text the product executes, compares, turns into names or shows as the
//! engineer's own words, `Archive` for text that is only kept. When a rule or a vault value is
//! added later, `all` masks what is stored again with the same surface. The test in `tests.rs`
//! compares this registry with the schema, so a new text column has to be declared here or named
//! as not free text.

use std::collections::BTreeMap;

use rusqlite::{Connection, params, params_from_iter};

use super::codec::{Result, atomic};
use crate::redact::{Redacted, Rules, Surface};

const BATCH: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    Plain,
    /// A JSON document; the values under these keys are text, every string when empty.
    Json(&'static [&'static str]),
    /// A JSON list of command line words.
    Argv,
}

/// A column, how its text is laid out, and the surface its writers mask it for.
pub(crate) type Column = (&'static str, Shape, Surface);

pub(crate) struct Masked {
    pub(crate) table: &'static str,
    pub(crate) columns: &'static [Column],
    /// The full-text index over the table; rebuilt after a change so the old tokens go too.
    pub(crate) index: Option<&'static str>,
}

const fn plain(table: &'static str, columns: &'static [Column]) -> Masked {
    Masked {
        table,
        columns,
        index: None,
    }
}

use Shape::{Argv, Json, Plain};
use Surface::{Archive, Precise};

pub(crate) const MASKED: &[Masked] = &[
    plain(
        "task",
        &[("title", Plain, Precise), ("purpose", Plain, Precise)],
    ),
    plain("session", &[("title", Plain, Precise)]),
    plain(
        "infra_node",
        &[
            ("location", Plain, Precise),
            ("access", Plain, Precise),
            ("check_cmd", Plain, Precise),
            ("logs", Plain, Precise),
            ("notes", Plain, Precise),
        ],
    ),
    plain("secret", &[("note", Plain, Precise)]),
    plain(
        "secret_audit",
        &[("argv", Argv, Archive), ("reason", Plain, Archive)],
    ),
    plain("planning_time_entries", &[("note", Plain, Precise)]),
    plain(
        "review_comment",
        &[
            ("body", Plain, Precise),
            ("hunk", Plain, Precise),
            ("anchor", Plain, Precise),
            ("anchor_before", Plain, Precise),
            ("anchor_after", Plain, Precise),
        ],
    ),
    Masked {
        table: "memory",
        columns: &[("text", Plain, Archive)],
        index: Some("memory_fts"),
    },
    plain("memory_evidence", &[("excerpt", Plain, Archive)]),
    plain("memory_gc", &[("removed", Json(&["text"]), Archive)]),
    plain("skill", &[("body", Plain, Precise)]),
    plain("skill_review", &[("proposal", Json(&["body"]), Precise)]),
    plain("mono", &[("soul", Plain, Precise)]),
    plain("mono_schedule", &[("prompt", Plain, Precise)]),
    plain(
        "mono_run",
        &[("prompt", Plain, Precise), ("error", Plain, Precise)],
    ),
    Masked {
        table: "note",
        columns: &[
            ("title", Plain, Archive),
            ("body", Plain, Archive),
            ("kind", Plain, Archive),
        ],
        index: Some("note_fts"),
    },
    plain("event", &[("body", Plain, Archive)]),
];

/// What `all` changed: rows per table, only the tables that changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Remasked {
    tables: BTreeMap<&'static str, usize>,
}

impl Remasked {
    pub fn rows(&self, table: &str) -> usize {
        self.tables.get(table).copied().unwrap_or(0)
    }

    pub fn total(&self) -> usize {
        self.tables.values().sum()
    }

    pub fn tables(&self) -> impl Iterator<Item = (&'static str, usize)> + '_ {
        self.tables.iter().map(|(t, n)| (*t, *n))
    }
}

fn masked_value(rules: &Rules, (_, shape, surface): Column, text: &str) -> Redacted {
    match shape {
        Shape::Plain => rules.mask(text, surface),
        Shape::Json(keys) => rules.mask_json(text, keys, surface),
        Shape::Argv => rules.mask_argv(text),
    }
}

fn table(conn: &Connection, rules: &Rules, t: &Masked) -> Result<usize> {
    let names: Vec<&str> = t.columns.iter().map(|c| c.0).collect();
    let read = format!(
        "SELECT rowid, {} FROM {} WHERE rowid > ?1 ORDER BY rowid LIMIT {BATCH}",
        names.join(", "),
        t.table
    );
    let sets: Vec<String> = names
        .iter()
        .enumerate()
        .map(|(i, n)| format!("{n} = ?{}", i + 2))
        .collect();
    let write = format!(
        "UPDATE {} SET {} WHERE rowid = ?1",
        t.table,
        sets.join(", ")
    );
    let mut changed = 0;
    let mut after = i64::MIN;
    loop {
        let done = atomic(conn, || -> Result<Option<(i64, usize)>> {
            let mut stmt = conn.prepare(&read)?;
            let rows = stmt
                .query_map(params![after], |r| {
                    let cols = (1..=names.len())
                        .map(|i| r.get::<_, Option<String>>(i))
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    Ok((r.get::<_, i64>(0)?, cols))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let Some(last) = rows.last().map(|r| r.0) else {
                return Ok(None);
            };
            let mut put = conn.prepare(&write)?;
            let mut n = 0;
            for (rowid, cols) in rows {
                let now: Vec<Option<String>> = t
                    .columns
                    .iter()
                    .zip(&cols)
                    .map(|(column, v)| {
                        v.as_deref()
                            .map(|v| masked_value(rules, *column, v).into_string())
                    })
                    .collect();
                if now != cols {
                    put.execute(params_from_iter(
                        std::iter::once(rusqlite::types::Value::Integer(rowid)).chain(
                            now.into_iter()
                                .map(|v| v.map_or(rusqlite::types::Value::Null, Into::into)),
                        ),
                    ))?;
                    n += 1;
                }
            }
            Ok(Some((last, n)))
        })?;
        let Some((last, n)) = done else { break };
        after = last;
        changed += n;
    }
    if changed > 0
        && let Some(fts) = t.index
    {
        super::notes::rebuild_index(conn, fts)?;
    }
    Ok(changed)
}

/// Masks every registered column again with `rules`, a bounded batch of rows per transaction.
/// Freed pages are overwritten and the WAL truncated when anything changed, so the old text does
/// not stay in the files.
pub fn all(conn: &Connection, rules: &Rules) -> Result<Remasked> {
    let before: bool = conn.query_row("PRAGMA secure_delete", [], |r| r.get(0))?;
    conn.pragma_update(None, "secure_delete", true)?;
    let done = (|| -> Result<Remasked> {
        let mut out = Remasked::default();
        for t in MASKED {
            let n = table(conn, rules, t)?;
            if n > 0 {
                out.tables.insert(t.table, n);
            }
        }
        if out.total() > 0 {
            super::secrets::truncate_wal(conn)?;
        }
        Ok(out)
    })();
    let restored = conn.pragma_update(None, "secure_delete", before);
    let out = done?;
    restored?;
    Ok(out)
}

#[cfg(test)]
mod tests;
