use rusqlite::{Connection, Row, params};
use time::OffsetDateTime;

use super::codec::{Result, enum_col, enum_text, opt_ts_col, ts_col, ts_text, uuid_col, uuid_text};
use crate::domain::{CommentPart, CommentSide, ReviewComment, ReviewCommentId, SessionId};
use crate::redact::Redacted;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct New {
    pub session: SessionId,
    pub path: String,
    pub side: CommentSide,
    pub line: u32,
    pub part: CommentPart,
    pub hunk: String,
    pub anchor: String,
    pub anchor_before: Option<String>,
    pub anchor_after: Option<String>,
    pub body: String,
    pub at: OffsetDateTime,
}

const COLUMNS: &str = "id, session, path, side, line, part, hunk, anchor, body, \
                       created_at, edited_at, sent_at, outdated, anchor_before, anchor_after";

fn from_row(row: &Row) -> Result<ReviewComment> {
    Ok(ReviewComment {
        id: ReviewCommentId(row.get(0)?),
        session: SessionId(uuid_col(row, 1, "review_comment.session")?),
        path: row.get(2)?,
        side: enum_col(row, 3, "review_comment.side")?,
        line: row.get(4)?,
        part: enum_col(row, 5, "review_comment.part")?,
        hunk: row.get(6)?,
        anchor: row.get(7)?,
        body: row.get(8)?,
        created_at: ts_col(row, 9, "review_comment.created_at")?,
        edited_at: opt_ts_col(row, 10, "review_comment.edited_at")?,
        sent_at: opt_ts_col(row, 11, "review_comment.sent_at")?,
        outdated: row.get(12)?,
        anchor_before: row.get(13)?,
        anchor_after: row.get(14)?,
    })
}

pub fn add(conn: &Connection, c: &New) -> Result<ReviewComment> {
    let body = Redacted::precise(&c.body);
    let hunk = Redacted::precise(&c.hunk);
    let anchor = Redacted::precise(&c.anchor);
    let before = c.anchor_before.as_deref().map(Redacted::precise);
    let after = c.anchor_after.as_deref().map(Redacted::precise);
    conn.execute(
        "INSERT INTO review_comment \
         (session, path, side, line, part, hunk, anchor, body, created_at, \
          anchor_before, anchor_after) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            uuid_text(c.session.0),
            c.path,
            enum_text(&c.side)?,
            c.line,
            enum_text(&c.part)?,
            hunk,
            anchor,
            body,
            ts_text(c.at)?,
            before,
            after
        ],
    )?;
    let id = ReviewCommentId(conn.last_insert_rowid());
    Ok(ReviewComment {
        id,
        session: c.session,
        path: c.path.clone(),
        side: c.side,
        line: c.line,
        part: c.part,
        hunk: hunk.into_string(),
        anchor: anchor.into_string(),
        anchor_before: before.map(Redacted::into_string),
        anchor_after: after.map(Redacted::into_string),
        body: body.into_string(),
        created_at: c.at,
        edited_at: None,
        sent_at: None,
        outdated: false,
    })
}

pub fn for_session(conn: &Connection, session: SessionId) -> Result<Vec<ReviewComment>> {
    let sql = format!("SELECT {COLUMNS} FROM review_comment WHERE session = ?1 ORDER BY id");
    let mut stmt = conn.prepare(&sql)?;
    stmt.query_and_then(params![uuid_text(session.0)], from_row)?
        .collect()
}

pub fn edit(
    conn: &Connection,
    id: ReviewCommentId,
    body: &Redacted,
    at: OffsetDateTime,
) -> Result<bool> {
    let n = conn.execute(
        "UPDATE review_comment SET body = ?2, edited_at = ?3, sent_at = NULL WHERE id = ?1",
        params![id.0, body, ts_text(at)?],
    )?;
    Ok(n > 0)
}

pub fn delete(conn: &Connection, id: ReviewCommentId) -> Result<bool> {
    let n = conn.execute("DELETE FROM review_comment WHERE id = ?1", params![id.0])?;
    Ok(n > 0)
}

pub fn reanchor(
    conn: &Connection,
    id: ReviewCommentId,
    line: u32,
    hunk: &str,
    outdated: bool,
) -> Result<bool> {
    let n = conn.execute(
        "UPDATE review_comment SET line = ?2, hunk = ?3, outdated = ?4 WHERE id = ?1",
        params![id.0, line, Redacted::precise(hunk), outdated],
    )?;
    Ok(n > 0)
}

pub fn mark_sent(conn: &Connection, ids: &[ReviewCommentId], at: OffsetDateTime) -> Result<usize> {
    let at = ts_text(at)?;
    let mut stmt = conn.prepare("UPDATE review_comment SET sent_at = ?2 WHERE id = ?1")?;
    let mut n = 0;
    for id in ids {
        n += stmt.execute(params![id.0, at])?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Session;
    use crate::store::{Store, sessions};
    use time::macros::datetime;

    fn session(s: &Store) -> SessionId {
        let row = Session {
            id: SessionId::new(),
            workstream: None,
            harness: "harness-a".into(),
            model: "model-a".into(),
            started_at: datetime!(2026-01-02 03:04:05 UTC),
            ended_at: None,
            transcript_path: "/data/t/1.jsonl".into(),
        };
        sessions::insert(s.conn(), &row).unwrap();
        row.id
    }

    fn new(session: SessionId, line: u32, body: &str) -> New {
        New {
            session,
            path: "src/a.rs".into(),
            side: CommentSide::New,
            line,
            part: CommentPart::Unstaged,
            hunk: "@@ -1,3 +1,4 @@ fn main".into(),
            anchor: "let x = 1;".into(),
            anchor_before: Some("fn main() {".into()),
            anchor_after: None,
            body: body.into(),
            at: datetime!(2026-01-03 00:00:00 UTC),
        }
    }

    #[test]
    fn comments_are_added_listed_edited_and_deleted() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let (a, b) = (session(&s), session(&s));
        let one = add(c, &new(a, 3, "why?")).unwrap();
        let two = add(c, &new(a, 7, "rename")).unwrap();
        add(c, &new(b, 1, "other")).unwrap();
        let mine = for_session(c, a).unwrap();
        assert_eq!(mine, vec![one.clone(), two.clone()], "oldest first");
        assert!(one.id < two.id);
        let at = datetime!(2026-01-04 00:00:00 UTC);
        assert!(edit(c, one.id, &Redacted::precise("why not?"), at).unwrap());
        let got = &for_session(c, a).unwrap()[0];
        assert_eq!((got.body.as_str(), got.edited_at), ("why not?", Some(at)));
        assert!(delete(c, two.id).unwrap());
        assert!(!delete(c, two.id).unwrap());
        assert!(!edit(c, two.id, &Redacted::precise("x"), at).unwrap());
        assert_eq!(for_session(c, a).unwrap().len(), 1);
        assert_eq!(for_session(c, b).unwrap().len(), 1);
    }

    #[test]
    fn the_diff_copies_are_stored_masked_and_ordinary_lines_are_byte_identical() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let a = session(&s);
        let plain = new(a, 3, "why?");
        let kept = add(c, &plain).unwrap();
        assert_eq!(
            (
                kept.hunk,
                kept.anchor,
                kept.anchor_before,
                kept.anchor_after
            ),
            (
                plain.hunk,
                plain.anchor,
                plain.anchor_before,
                plain.anchor_after
            )
        );
        let key = "ghp_FAKEfakeFAKEfake0123456789abcdefABCD";
        let mut keyed = new(a, 4, "key?");
        keyed.hunk = format!("@@ -1,3 +1,4 @@ fn f() {{ {key}");
        keyed.anchor = format!("let k = \"{key}\";");
        keyed.anchor_before = Some(format!("// {key}"));
        keyed.anchor_after = Some(format!("// {key}"));
        let added = add(c, &keyed).unwrap();
        assert!(reanchor(c, added.id, 4, &keyed.hunk, false).unwrap());
        for got in [added, for_session(c, a).unwrap().remove(1)] {
            let all = [
                Some(&got.hunk),
                Some(&got.anchor),
                got.anchor_before.as_ref(),
                got.anchor_after.as_ref(),
            ];
            for text in all.into_iter().flatten() {
                assert!(!text.contains("FAKEfake"), "{text}");
            }
        }
        assert!(for_session(c, a).unwrap()[1].anchor.starts_with("let k = "));
    }

    #[test]
    fn a_reanchor_moves_line_hunk_and_mark_in_one_write() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let a = session(&s);
        let one = add(c, &new(a, 3, "why?")).unwrap();
        assert!(reanchor(c, one.id, 9, "@@ -5,3 +6,4 @@ fn other", true).unwrap());
        let got = &for_session(c, a).unwrap()[0];
        assert_eq!((got.line, got.outdated), (9, true));
        assert_eq!(got.hunk, "@@ -5,3 +6,4 @@ fn other");
        assert!(reanchor(c, one.id, 9, &got.hunk, false).unwrap());
        assert!(!for_session(c, a).unwrap()[0].outdated, "back again");
        assert!(!reanchor(c, ReviewCommentId(999), 1, "", false).unwrap());
    }

    #[test]
    fn sent_comments_are_marked_and_an_edit_clears_the_mark() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let a = session(&s);
        let one = add(c, &new(a, 3, "why?")).unwrap();
        let two = add(c, &new(a, 4, "and?")).unwrap();
        let at = datetime!(2026-01-05 00:00:00 UTC);
        let n = mark_sent(c, &[one.id, two.id, ReviewCommentId(999)], at).unwrap();
        assert_eq!(n, 2);
        assert!(
            for_session(c, a)
                .unwrap()
                .iter()
                .all(|x| x.sent_at == Some(at))
        );
        edit(c, one.id, &Redacted::precise("why, really?"), at).unwrap();
        let got = for_session(c, a).unwrap();
        assert_eq!((got[0].sent_at, got[1].sent_at), (None, Some(at)));
    }

    #[test]
    fn deleting_the_session_takes_its_comments_and_a_stray_one_is_refused() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let a = session(&s);
        add(c, &new(a, 3, "why?")).unwrap();
        assert!(sessions::delete(c, a).unwrap());
        let left: i64 = c
            .query_row("SELECT count(*) FROM review_comment", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0, "cascade");
        let err = add(c, &new(SessionId::new(), 1, "x")).unwrap_err();
        assert!(err.is_foreign_key_violation());
    }
}
