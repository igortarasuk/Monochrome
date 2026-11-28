use std::collections::HashSet;

use rusqlite::{Connection, Row, params};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use super::codec::{
    Result, atomic, json_col, json_text, now_text, opt, opt_json_col, opt_ts_col, uuid_col,
    uuid_text,
};
use super::skills;
use crate::domain::{RepoId, Skill, SkillId, SkillSource, WorkstreamId};
use crate::redact::{Redacted, Surface};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub body: String,
    pub sources: Vec<SkillSource>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    pub skill: SkillId,
    pub workstreams: Vec<WorkstreamId>,
    pub proposal: Option<Proposal>,
    pub proposed: bool,
    pub reviewed_at: Option<OffsetDateTime>,
    pub regenerated_at: Option<OffsetDateTime>,
}

impl Review {
    pub fn empty(skill: SkillId) -> Self {
        Self {
            skill,
            workstreams: Vec::new(),
            proposal: None,
            proposed: false,
            reviewed_at: None,
            regenerated_at: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Done,
    Gone,
    Changed,
}

const COLUMNS: &str = "skill, workstreams, proposal, proposed, reviewed_at, regenerated_at";

fn from_row(row: &Row) -> Result<Review> {
    Ok(Review {
        skill: SkillId(uuid_col(row, 0, "skill_review.skill")?),
        workstreams: json_col(row, 1, "skill_review.workstreams")?,
        proposal: opt_json_col(row, 2, "skill_review.proposal")?,
        proposed: row.get(3)?,
        reviewed_at: opt_ts_col(row, 4, "skill_review.reviewed_at")?,
        regenerated_at: opt_ts_col(row, 5, "skill_review.regenerated_at")?,
    })
}

fn ensure(conn: &Connection, skill: SkillId) -> Result<bool> {
    conn.execute(
        "INSERT INTO skill_review (skill) SELECT id FROM skill WHERE id = ?1 \
         ON CONFLICT (skill) DO NOTHING",
        params![uuid_text(skill.0)],
    )?;
    let n: i64 = conn.query_row(
        "SELECT count(*) FROM skill_review WHERE skill = ?1",
        params![uuid_text(skill.0)],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

pub fn get(conn: &Connection, skill: SkillId) -> Result<Review> {
    let row = opt(conn.query_row_and_then(
        &format!("SELECT {COLUMNS} FROM skill_review WHERE skill = ?1"),
        params![uuid_text(skill.0)],
        from_row,
    ))?;
    Ok(row.unwrap_or_else(|| Review::empty(skill)))
}

pub fn for_repo(conn: &Connection, repo: RepoId) -> Result<Vec<Review>> {
    let mut stmt = conn.prepare(
        "SELECT r.skill, r.workstreams, r.proposal, r.proposed, r.reviewed_at, \
         r.regenerated_at FROM skill_review r JOIN skill s ON s.id = r.skill \
         WHERE s.repo = ?1",
    )?;
    stmt.query_and_then(params![uuid_text(repo.0)], from_row)?
        .collect()
}

pub fn proposed(conn: &Connection) -> Result<HashSet<SkillId>> {
    let mut stmt = conn.prepare("SELECT skill FROM skill_review WHERE proposed = 1")?;
    stmt.query_and_then([], |r| Ok(SkillId(uuid_col(r, 0, "skill_review.skill")?)))?
        .collect()
}

pub fn insert_draft(
    conn: &Connection,
    skill: &Skill,
    workstream: Option<WorkstreamId>,
) -> Result<()> {
    atomic(conn, || {
        skills::insert(conn, skill)?;
        let ws: Vec<WorkstreamId> = workstream.into_iter().collect();
        conn.execute(
            "INSERT INTO skill_review (skill, workstreams, proposed, regenerated_at) \
             VALUES (?1, ?2, 1, ?3)",
            params![uuid_text(skill.id.0), json_text(&ws)?, now_text()?],
        )?;
        Ok(())
    })
}

pub fn propose(conn: &Connection, skill: SkillId, p: &Proposal) -> Result<bool> {
    if !ensure(conn, skill)? {
        return Ok(false);
    }
    conn.execute(
        "UPDATE skill_review SET proposal = ?2, regenerated_at = ?3 WHERE skill = ?1",
        params![
            uuid_text(skill.0),
            Redacted::json(&json_text(p)?, &["body"], Surface::Precise),
            now_text()?
        ],
    )?;
    Ok(true)
}

pub fn accept(conn: &Connection, skill: SkillId, seen: &str) -> Result<Answer> {
    atomic(conn, || {
        let Some(mut s) = skills::get(conn, skill)? else {
            return Ok(Answer::Gone);
        };
        let Some(p) = get(conn, skill)?.proposal.filter(|p| p.body == seen) else {
            return Ok(Answer::Changed);
        };
        s.body = p.body;
        s.sources = p.sources;
        s.stale = false;
        skills::update(conn, &s)?;
        conn.execute(
            "UPDATE skill_review SET proposal = NULL, proposed = 0, reviewed_at = ?2 \
             WHERE skill = ?1",
            params![uuid_text(skill.0), now_text()?],
        )?;
        Ok(Answer::Done)
    })
}

pub fn reject(conn: &Connection, skill: SkillId, seen: &str) -> Result<Answer> {
    atomic(conn, || {
        if skills::get(conn, skill)?.is_none() {
            return Ok(Answer::Gone);
        }
        if get(conn, skill)?.proposal.is_none_or(|p| p.body != seen) {
            return Ok(Answer::Changed);
        }
        conn.execute(
            "UPDATE skill_review SET proposal = NULL WHERE skill = ?1",
            params![uuid_text(skill.0)],
        )?;
        Ok(Answer::Done)
    })
}

pub fn mark_reviewed(conn: &Connection, pinned: &Skill, seen: &str) -> Result<Answer> {
    atomic(conn, || {
        let Some(now) = skills::get(conn, pinned.id)? else {
            return Ok(Answer::Gone);
        };
        if now.body != seen {
            return Ok(Answer::Changed);
        }
        let mut s = pinned.clone();
        s.body = now.body;
        s.stale = false;
        skills::update(conn, &s)?;
        ensure(conn, s.id)?;
        conn.execute(
            "UPDATE skill_review SET proposed = 0, reviewed_at = ?2 WHERE skill = ?1",
            params![uuid_text(s.id.0), now_text()?],
        )?;
        Ok(Answer::Done)
    })
}

#[cfg(test)]
mod tests;
