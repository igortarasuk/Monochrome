use std::path::Path;
use std::sync::Arc;

use mono_core::domain::{RepoId, SessionId};
use std::collections::HashMap;

use mono_core::redact::Redacted;
use mono_core::store::profiles::Profiled;
use mono_core::store::{Store, notes, repos, sessions, shares, tenancy};
use mono_core::zone::LocalZone;
use time::OffsetDateTime;

use super::model::{NoteRow, NotesDoc, Op, Query, Rendered};
use crate::views::board::jobs::open;
use crate::views::secrets::model::stamp;
use crate::views::session::transcript::{self, Entry, Transcript};
use crate::views::share::{self, Mark};
use crate::wiring::Trust;

fn line(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn known(store: &Store, id: RepoId) -> Result<(), String> {
    repos::get(store.conn(), id)
        .map_err(line)?
        .map(|_| ())
        .ok_or_else(|| "the project is gone".to_owned())
}

pub(crate) fn row(n: &notes::Note, zone: &LocalZone) -> NoteRow {
    NoteRow {
        id: n.id,
        title: n.title.clone(),
        body: n.body.clone(),
        kind: n.kind.clone(),
        source: n.source,
        session: n.session,
        pinned: n.pinned,
        updated: stamp(n.updated_at, zone),
        mark: crate::views::share::Mark::default(),
    }
}

fn marks(store: &Store, repo: RepoId) -> Result<HashMap<String, Mark>, String> {
    let incoming = tenancy::notes(store.conn(), repo)
        .map_err(line)?
        .into_iter()
        .map(|(id, m)| (id.to_string(), m))
        .collect();
    share::marks(store, "note", incoming)
}

pub(crate) fn load(
    db: Option<&Path>,
    (repo, who): (RepoId, &Profiled),
    query: &Query,
    zone: &LocalZone,
) -> Result<Arc<NotesDoc>, String> {
    let store = open(db)?;
    known(&store, repo)?;
    let f = notes::Filter {
        text: query.text.clone(),
        kind: query.kind.clone(),
    };
    let found = notes::list_as(store.conn(), repo, who, &f).map_err(line)?;
    let mut marks = marks(&store, repo)?;
    let rows = found
        .iter()
        .map(|n| NoteRow {
            mark: marks.remove(&n.id.to_string()).unwrap_or_default(),
            ..row(n, zone)
        })
        .collect();
    Ok(Arc::new(NotesDoc {
        repo,
        query: query.clone(),
        rows,
        kinds: notes::kinds(store.conn(), repo).map_err(line)?,
    }))
}

pub(crate) fn render(id: i64, generation: u64, body: &str, cols: usize) -> Rendered {
    let entries = [Arc::new(Entry::Text(body.to_owned()))];
    let (_, open) = Transcript::default().input();
    Rendered {
        id,
        generation,
        cols,
        laid: Arc::new(transcript::layout(&entries, &open, cols)),
    }
}

pub(crate) fn run(
    db: Option<&Path>,
    (repo, who): (RepoId, &Profiled),
    id: i64,
    op: Op,
    trust: &Trust,
) -> Result<String, String> {
    let store = open(db)?;
    known(&store, repo)?;
    let c = store.conn();
    let (ok, text) = match op {
        Op::Pin => (notes::set_pinned(c, id, true).map_err(line)?, "pinned"),
        Op::Unpin => (notes::set_pinned(c, id, false).map_err(line)?, "unpinned"),
        Op::Delete => {
            let live: Vec<_> = shares::live_out(c, "note", &id.to_string())
                .map_err(line)?
                .into_iter()
                .map(|s| s.id)
                .collect();
            if !notes::delete(c, id).map_err(line)? {
                return Err("the note is gone".into());
            }
            let word = if share::retract(db, (repo, who), &live, trust)? > 0 {
                "deleted here and in the tenant"
            } else {
                "deleted"
            };
            (true, word)
        }
        Op::Edit | Op::Copy | Op::OpenSession | Op::Share => {
            return Err("not a store press".into());
        }
    };
    if ok {
        Ok(text.to_owned())
    } else {
        Err("the note is gone".into())
    }
}

pub(crate) fn save(
    db: Option<&Path>,
    repo: RepoId,
    id: Option<i64>,
    (title, body, kind): (&str, &str, &str),
) -> Result<String, String> {
    let store = open(db)?;
    known(&store, repo)?;
    let now = OffsetDateTime::now_utc();
    if let Some(id) = id {
        let ok = notes::edit(
            store.conn(),
            id,
            &Redacted::archive(title),
            &Redacted::archive(body),
            &Redacted::archive(kind),
            now,
        )
        .map_err(line)?;
        return if ok {
            Ok("saved".into())
        } else {
            Err("the note is gone".into())
        };
    }
    let n = notes::NewNote {
        title: Redacted::archive(title),
        body: Redacted::archive(body),
        kind: Redacted::archive(kind),
        source: notes::Source::Engineer,
        session: None,
        event: None,
    };
    notes::insert(store.conn(), repo, now, &n).map_err(line)?;
    Ok("added".into())
}

pub(crate) fn capture(
    db: Option<&Path>,
    repo: Option<RepoId>,
    session: Option<SessionId>,
    text: &str,
) -> Result<String, String> {
    if text.trim().is_empty() {
        return Err("nothing to save".into());
    }
    let store = open(db)?;
    let stored = match session {
        Some(s) => sessions::repo_of(store.conn(), s).map_err(line)?,
        None => None,
    };
    let repo = stored
        .or(repo)
        .ok_or_else(|| "the session has no project".to_owned())?;
    known(&store, repo)?;
    let n = notes::NewNote {
        title: Redacted::default(),
        body: Redacted::archive(text),
        kind: Redacted::archive(notes::DEFAULT_KIND),
        source: notes::Source::Session,
        session,
        event: None,
    };
    let id = notes::insert(store.conn(), repo, OffsetDateTime::now_utc(), &n).map_err(line)?;
    let title = notes::get(store.conn(), id)
        .map_err(line)?
        .map_or_else(String::new, |n| n.title);
    Ok(format!("Saved to notes: {title}"))
}

pub(crate) fn last_answer(entries: &[Arc<Entry>]) -> Option<String> {
    let from = entries
        .iter()
        .rposition(|e| matches!(**e, Entry::User(_)))
        .map_or(0, |ix| ix + 1);
    let parts: Vec<&str> = entries[from..]
        .iter()
        .filter_map(|e| match &**e {
            Entry::Text(t) if !t.trim().is_empty() => Some(t.trim()),
            _ => None,
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

#[cfg(test)]
mod tests;
