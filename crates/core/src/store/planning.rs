use std::collections::{BTreeMap, HashMap};

use rusqlite::{Connection, Row, params};
use time::Date;
use uuid::Uuid;

use super::codec::{Error, Result, uuid_col, uuid_text};
use crate::redact::Redacted;
use crate::rules::sprint::{format_date, parse_date};

pub type EntryId = Uuid;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: Uuid,
    pub issue_id: String,
    pub identifier: String,
    pub day: Date,
    pub hours: f64,
    pub note: String,
    pub created_at: i64,
}

pub fn set_plan(
    conn: &Connection,
    issue_id: &str,
    identifier: &str,
    hours: f64,
    now_ms: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO planning_plans (issue_id, identifier, planned_hours, updated_at) \
         VALUES (?1, ?2, ?3, ?4) ON CONFLICT (issue_id) DO UPDATE SET \
         identifier = excluded.identifier, planned_hours = excluded.planned_hours, \
         updated_at = excluded.updated_at",
        params![issue_id, identifier, hours, now_ms],
    )?;
    Ok(())
}

pub fn delete_plan(conn: &Connection, issue_id: &str) -> Result<bool> {
    Ok(conn.execute(
        "DELETE FROM planning_plans WHERE issue_id = ?1",
        params![issue_id],
    )? > 0)
}

pub fn plans(conn: &Connection, issue_ids: &[String]) -> Result<HashMap<String, f64>> {
    let mut stmt = conn.prepare("SELECT planned_hours FROM planning_plans WHERE issue_id = ?1")?;
    let mut out = HashMap::new();
    for id in issue_ids {
        let mut rows = stmt.query(params![id])?;
        if let Some(row) = rows.next()? {
            out.insert(id.clone(), row.get(0)?);
        }
    }
    Ok(out)
}

pub fn add_entry(conn: &Connection, e: &Entry) -> Result<()> {
    conn.execute(
        "INSERT INTO planning_time_entries \
         (id, issue_id, identifier, day, hours, note, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            uuid_text(e.id),
            e.issue_id,
            e.identifier,
            format_date(e.day),
            e.hours,
            Redacted::precise(&e.note),
            e.created_at
        ],
    )?;
    Ok(())
}

pub fn log(
    conn: &Connection,
    issue: (&str, &str),
    day: Date,
    hours: f64,
    note: &str,
    now_ms: i64,
) -> Result<Entry> {
    let (issue_id, identifier) = issue;
    let e = Entry {
        id: Uuid::now_v7(),
        issue_id: issue_id.to_owned(),
        identifier: identifier.to_owned(),
        day,
        hours,
        note: Redacted::precise(note).into_string(),
        created_at: now_ms,
    };
    add_entry(conn, &e)?;
    Ok(e)
}

pub fn delete_entry(conn: &Connection, id: Uuid) -> Result<bool> {
    Ok(conn.execute(
        "DELETE FROM planning_time_entries WHERE id = ?1",
        params![uuid_text(id)],
    )? > 0)
}

fn day_col(row: &Row, idx: usize) -> Result<Date> {
    let text: String = row.get(idx)?;
    parse_date(&text).ok_or(Error::Corrupt {
        column: "planning_time_entries.day",
        detail: text,
    })
}

fn entry(row: &Row) -> Result<Entry> {
    Ok(Entry {
        id: uuid_col(row, 0, "planning_time_entries.id")?,
        issue_id: row.get(1)?,
        identifier: row.get(2)?,
        day: day_col(row, 3)?,
        hours: row.get(4)?,
        note: row.get(5)?,
        created_at: row.get(6)?,
    })
}

pub fn entries(conn: &Connection, issue_ids: &[String]) -> Result<Vec<Entry>> {
    let mut stmt = conn.prepare(
        "SELECT id, issue_id, identifier, day, hours, note, created_at \
         FROM planning_time_entries WHERE issue_id = ?1",
    )?;
    let mut out = Vec::new();
    for id in issue_ids {
        let mut rows = stmt.query(params![id])?;
        while let Some(row) = rows.next()? {
            out.push(entry(row)?);
        }
    }
    out.sort_by(|a, b| {
        b.day
            .cmp(&a.day)
            .then(b.created_at.cmp(&a.created_at))
            .then(a.id.cmp(&b.id))
    });
    Ok(out)
}

pub fn spent_by_day(conn: &Connection, from: Date, to: Date) -> Result<BTreeMap<Date, f64>> {
    let mut stmt = conn.prepare(
        "SELECT day, SUM(hours) FROM planning_time_entries \
         WHERE day >= ?1 AND day <= ?2 GROUP BY day",
    )?;
    let mut rows = stmt.query(params![format_date(from), format_date(to)])?;
    let mut out = BTreeMap::new();
    while let Some(row) = rows.next()? {
        out.insert(day_col(row, 0)?, row.get(1)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use time::macros::date;

    fn made(issue: &str, day: Date, hours: f64, at: i64) -> Entry {
        Entry {
            id: Uuid::now_v7(),
            issue_id: issue.into(),
            identifier: format!("ENG-{issue}"),
            day,
            hours,
            note: "done".into(),
            created_at: at,
        }
    }

    #[test]
    fn a_plan_is_set_replaced_read_and_deleted() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        set_plan(c, "i1", "ENG-1", 3.0, 10).unwrap();
        set_plan(c, "i1", "ENG-1", 4.5, 20).unwrap();
        set_plan(c, "i2", "ENG-2", 1.0, 20).unwrap();
        let ids = ["i1".to_owned(), "i3".to_owned()];
        assert_eq!(plans(c, &ids).unwrap(), HashMap::from([("i1".into(), 4.5)]));
        assert!(delete_plan(c, "i1").unwrap());
        assert!(!delete_plan(c, "i1").unwrap());
        assert!(plans(c, &ids).unwrap().is_empty());
    }

    #[test]
    fn entries_come_back_newest_day_then_newest_and_delete() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let old = made("1", date!(2026 - 10 - 12), 1.0, 5);
        let late = made("1", date!(2026 - 10 - 13), 2.0, 1);
        let later = made("1", date!(2026 - 10 - 13), 0.5, 9);
        let other = made("2", date!(2026 - 10 - 13), 7.0, 9);
        for e in [&old, &late, &later, &other] {
            add_entry(c, e).unwrap();
        }
        let got = entries(c, &["1".to_owned()]).unwrap();
        assert_eq!(got, [later.clone(), late.clone(), old.clone()]);
        assert!(delete_entry(c, late.id).unwrap());
        assert!(!delete_entry(c, late.id).unwrap());
        assert_eq!(entries(c, &["1".to_owned()]).unwrap(), [later, old]);
    }

    #[test]
    fn a_logged_entry_gets_an_id_and_is_stored() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let e = super::log(c, ("i", "ENG-1"), date!(2026 - 10 - 12), 1.5, "fix", 7).unwrap();
        assert_eq!(entries(c, &["i".to_owned()]).unwrap(), [e]);
    }

    #[test]
    fn spent_is_summed_per_day_within_the_range() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        add_entry(c, &made("1", date!(2026 - 10 - 12), 1.0, 1)).unwrap();
        add_entry(c, &made("2", date!(2026 - 10 - 12), 2.5, 2)).unwrap();
        add_entry(c, &made("1", date!(2026 - 10 - 16), 1.0, 3)).unwrap();
        add_entry(c, &made("1", date!(2026 - 10 - 19), 4.0, 4)).unwrap();
        let got = spent_by_day(c, date!(2026 - 10 - 12), date!(2026 - 10 - 16)).unwrap();
        assert_eq!(
            got,
            BTreeMap::from([(date!(2026 - 10 - 12), 3.5), (date!(2026 - 10 - 16), 1.0)])
        );
    }

    #[test]
    fn a_corrupt_day_is_an_error_not_a_guess() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        c.execute(
            "INSERT INTO planning_time_entries VALUES (?1, 'i', 'ENG-1', 'soon', 1, '', 1)",
            params![uuid_text(Uuid::now_v7())],
        )
        .unwrap();
        assert!(matches!(
            entries(c, &["i".to_owned()]),
            Err(Error::Corrupt { .. })
        ));
    }
}
