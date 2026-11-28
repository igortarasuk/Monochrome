use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use mono_agents::policy::Gatekeeper;
use mono_agents::session_checkout::{self as checkout, Step};
use mono_core::domain::{CommentPart, RepoId, ReviewComment, SessionId};
use mono_core::events::Event;
use mono_core::redact::Redacted;
use mono_core::store::{review_comments, sessions};
use mono_git::ops::{self, OpOutcome, OpRequest, Policy};
use mono_git::parse::diff::FileDiff;
use mono_git::read::{self, ReadError};
use mono_git::repo::RepoHandle;
use mono_git::state::Snapshot;
use mono_git::sync;
use mono_git::watch::Watcher;

use super::super::diff::{self, DiffDoc, DiffKey, HunkOp};
use super::super::model::{
    CommentAct, CommentCard, ErrorCard, OpEnd, RangeRow, ReviewDoc, SyncEnd, SyncPlan, line_rows,
    place,
};
use super::{Session, long_line, refreshed_at, with_store};

pub(crate) struct Watched {
    pub handle: Arc<RepoHandle>,
    _watcher: Option<Watcher>,
}

impl std::fmt::Debug for Watched {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Watched({})", self.handle.path().display())
    }
}

pub(crate) fn watch(s: &Session, path: &Path) -> Result<Watched, ErrorCard> {
    let title = "Cannot open the session's worktree";
    let handle = RepoHandle::open(RepoId::new(), path.to_owned(), &s.git)
        .map_err(|e| ErrorCard::snapshot(title, &e))?;
    let watcher = Watcher::start(handle.clone(), s.git.clone(), s.bus.clone())
        .inspect_err(|e| tracing::warn!(path = %path.display(), "worktree not watched: {e}"))
        .ok();
    Ok(Watched {
        handle,
        _watcher: watcher,
    })
}

const READ: &str = "Cannot read the session's work";

fn plain(why: &str) -> ErrorCard {
    ErrorCard::plain(READ, why)
}

fn tip_of(s: &Session, root: &Path, missing: &str) -> Result<String, ErrorCard> {
    let fail = |e: ReadError| ErrorCard::read(READ, &e);
    sync::resolve(&s.git, root, "HEAD")
        .map_err(fail)?
        .ok_or_else(|| plain(missing))
}

pub(crate) fn review(
    s: &Session,
    session: SessionId,
    path: &Path,
    (main, wt): (&Snapshot, &Snapshot),
    draft: Option<(u64, ReviewComment)>,
) -> Result<ReviewDoc, ErrorCard> {
    let (git, root) = (&s.git, &s.root);
    let fail = |e: ReadError| ErrorCard::read(READ, &e);
    let tip = tip_of(s, path, "the worktree has no commit")?;
    let head = tip_of(s, root, "the main checkout has no commit")?;
    let base = sync::merge_base(git, root, &head, &tip)
        .map_err(fail)?
        .ok_or_else(|| plain("the worktree shares no history with the main checkout"))?;
    let marks = sync::cherry(git, root, &head, &tip).map_err(fail)?;
    let applied: BTreeSet<&str> = marks
        .iter()
        .filter(|m| m.applied)
        .map(|m| m.oid.as_str())
        .collect();
    let now = super::now_unix();
    let commits: Vec<RangeRow> = sync::range(git, root, &base, &tip)
        .map_err(fail)?
        .into_iter()
        .map(|c| RangeRow {
            applied: applied.contains(c.id.as_str()),
            merge: c.parents.len() > 1,
            author: c.author,
            age: super::super::model::age(now, c.time.unix_timestamp()),
            subject: c.subject,
            empty: false,
            id: c.id,
        })
        .collect();
    let mut commits = commits;
    for c in commits.iter_mut().filter(|c| !c.merge) {
        c.empty = sync::is_empty(git, root, &c.id).map_err(fail)?;
        c.applied &= !c.empty;
    }
    let mut files: Vec<(FileDiff, HunkOp)> = sync::diff_range(git, root, &base, &tip)
        .map_err(fail)?
        .into_iter()
        .map(|f| (f, HunkOp::None))
        .collect();
    let own = own_changes(git, path, wt).map_err(fail)?;
    let parts = parts_of(files.len(), &own);
    files.extend(own);
    if !commits.is_empty() && commits.iter().all(|c| c.applied) {
        record(s, session, &tip, &head);
    }
    let key = DiffKey::Session(session);
    let diff = diff::build_review(key, files, long_line(s));
    let comments = cards(s, session, &diff, &parts)?;
    let draft = draft.map(|(seq, c)| {
        let placed = place(std::slice::from_ref(&c), &diff, &parts);
        (seq, placed.into_iter().next())
    });
    Ok(ReviewDoc {
        main_gen: main.generation,
        wt_gen: wt.generation,
        ancestor: base == head,
        uncommitted: uncommitted(wt),
        commits,
        line_rows: Arc::new(line_rows(&diff)),
        diff: Arc::new(diff),
        wt_head: tip,
        parts,
        comments,
        draft: draft.and_then(|(seq, p)| Some((seq, p?))),
    })
}

fn parts_of(range: usize, own: &[(FileDiff, HunkOp)]) -> Vec<CommentPart> {
    let mut out = vec![CommentPart::Range; range];
    out.extend(own.iter().map(|(_, op)| match op {
        HunkOp::Unstage => CommentPart::Staged,
        HunkOp::Stage | HunkOp::None => CommentPart::Unstaged,
    }));
    out
}

const COMMENTS: &str = "Cannot read or write the review's comments";

fn store_card(why: &str) -> ErrorCard {
    ErrorCard::plain(COMMENTS, why)
}

fn cards(
    s: &Session,
    session: SessionId,
    diff: &DiffDoc,
    parts: &[CommentPart],
) -> Result<Vec<CommentCard>, ErrorCard> {
    let read = with_store(s, |st| review_comments::for_session(st.conn(), session));
    let list = match read {
        None => return Ok(Vec::new()),
        Some(r) => r.map_err(|e| store_card(&e.to_string()))?,
    };
    let placed = place(&list, diff, parts);
    let moved: Vec<_> = placed
        .iter()
        .zip(&list)
        .filter(|(p, c)| p.moved(c))
        .map(|(p, _)| p)
        .collect();
    if !moved.is_empty() {
        let write = |st: &mono_core::store::Store| {
            for p in &moved {
                let outdated = matches!(p.at, super::super::model::Place::Outdated { .. });
                review_comments::reanchor(st.conn(), p.id, p.line, &p.hunk, outdated)?;
            }
            Ok::<(), mono_core::store::Error>(())
        };
        if let Some(Err(e)) = with_store(s, write) {
            tracing::warn!("comments not re-anchored: {e}");
        }
    }
    let now = super::now_unix();
    let age = |c: &ReviewComment| super::super::model::age(now, c.created_at.unix_timestamp());
    let out = list.into_iter().zip(&placed).map(|(c, p)| {
        let a = age(&c);
        CommentCard::new(c, p, a)
    });
    Ok(out.collect())
}

pub(crate) fn comment(
    s: &Session,
    session: SessionId,
    act: CommentAct,
    doc: &ReviewDoc,
) -> Result<Vec<CommentCard>, ErrorCard> {
    let now = time::OffsetDateTime::now_utc();
    let write = |st: &mono_core::store::Store| {
        let c = st.conn();
        match act {
            CommentAct::Add(mut n) => {
                n.at = now;
                review_comments::add(c, &n).map(|_| ())
            }
            CommentAct::Edit(id, body) => {
                review_comments::edit(c, id, &Redacted::precise(&body), now).map(|_| ())
            }
            CommentAct::Delete(id) => review_comments::delete(c, id).map(|_| ()),
            CommentAct::Sent(ids) => review_comments::mark_sent(c, &ids, now).map(|_| ()),
        }
    };
    with_store(s, write)
        .ok_or_else(|| store_card("the store is not open"))?
        .map_err(|e| store_card(&e.to_string()))?;
    cards(s, session, &doc.diff, &doc.parts)
}

pub(crate) fn uncommitted(wt: &Snapshot) -> usize {
    let staged = wt
        .staged
        .iter()
        .chain(&wt.unstaged)
        .map(|c| c.path.as_str());
    let rest = wt.untracked.iter().map(String::as_str);
    let conflicted = wt.conflicted.iter().map(|c| c.path.as_str());
    let all: BTreeSet<&str> = staged.chain(rest).chain(conflicted).collect();
    all.len()
}

pub(crate) fn own_changes(
    git: &mono_git::run::Git,
    path: &Path,
    wt: &Snapshot,
) -> Result<Vec<(FileDiff, HunkOp)>, ReadError> {
    let mut out: Vec<(FileDiff, HunkOp)> = Vec::new();
    let staged = sync::uncommitted(git, path, true)?;
    out.extend(staged.into_iter().map(|f| (f, HunkOp::Unstage)));
    let unstaged = sync::uncommitted(git, path, false)?;
    out.extend(unstaged.into_iter().map(|f| (f, HunkOp::Stage)));
    for p in &wt.untracked {
        out.push((read::untracked_file(path, p)?, HunkOp::None));
    }
    Ok(out)
}

fn record(s: &Session, session: SessionId, tip: &str, head: &str) {
    let Some(repo) = s.repo_row.as_ref().map(|r| r.id) else {
        return;
    };
    let write = |st: &mono_core::store::Store| {
        let open = sessions::open_worktrees(st.conn(), repo)?;
        let row = open.iter().find(|w| w.session == session);
        if row.is_some_and(|w| w.synced_tip.as_deref() != Some(tip)) {
            let now = time::OffsetDateTime::now_utc();
            sessions::set_synced(st.conn(), session, tip, head, now)?;
        }
        Ok::<(), mono_core::store::Error>(())
    };
    if let Some(Err(e)) = with_store(s, write) {
        tracing::warn!("sync not recorded: {e}");
    }
}

pub(crate) fn hunk(
    s: &Session,
    w: &Watched,
    (snapshot, policy): (&Snapshot, &Policy),
    doc: &DiffDoc,
    (file, hunk): (usize, usize),
) -> Result<(), ErrorCard> {
    let patch = doc
        .files
        .get(file)
        .and_then(|f| f.hunk_patch(hunk))
        .ok_or_else(|| ErrorCard::plain("Nothing to apply", "no such hunk"))?;
    let req = match doc.op_of(file) {
        HunkOp::Stage => OpRequest::StagePatch { patch },
        HunkOp::Unstage => OpRequest::UnstagePatch { patch },
        HunkOp::None => {
            return Err(ErrorCard::plain("Nothing to apply", "a committed file"));
        }
    };
    let title = format!("{:?} failed", req.op());
    s.apply_audited(w.handle.path(), snapshot, policy, &req)
        .map_err(|e| ErrorCard::op(&title, &e))?;
    match w.handle.refresh(&s.git) {
        Ok(Some(generation)) => s.bus.publish(Event::RepoChanged {
            repo: w.handle.id(),
            generation,
        }),
        Ok(None) => {}
        Err(e) => return Err(ErrorCard::snapshot("The worktree could not be re-read", &e)),
    }
    Ok(())
}

fn audit(gate: Option<&Gatekeeper>, session: SessionId, step: Step) {
    if let Some(g) = gate {
        checkout::audit(g, session, &[step]);
    }
}

pub(crate) fn refused(
    s: &Session,
    gate: Option<&Gatekeeper>,
    session: SessionId,
    (argv, why): (Vec<String>, &str),
) {
    let step = Step {
        argv,
        cwd: s.root.clone(),
        exit: None,
        outcome: format!("refused: {why}"),
    };
    audit(gate, session, step);
}

const ID: usize = 12;

fn id(oid: &str) -> &str {
    let hex = oid.len() >= 40 && oid.bytes().all(|b| b.is_ascii_hexdigit());
    if hex { &oid[..ID] } else { oid }
}

fn picks(s: &Session, before: Option<&str>, oids: &[String]) -> (Vec<String>, Vec<String>) {
    let (git, root) = (&s.git, &s.root);
    let span = before.map(|b| format!("{b}..HEAD"));
    let landed = span
        .and_then(|r| sync::patch_ids(git, root, &[r.as_str()], true).ok())
        .unwrap_or_default();
    let wanted: Vec<&str> = oids.iter().map(String::as_str).collect();
    let sources = sync::patch_ids(git, root, &wanted, false).unwrap_or_default();
    let (mut pairs, mut missing) = (Vec::new(), Vec::new());
    for old in oids {
        let patch = sources.iter().find(|(_, c)| c == old).map(|(p, _)| p);
        let new = patch.and_then(|p| landed.iter().find(|(q, _)| q == p));
        match new {
            Some((_, n)) => pairs.push(format!("{}->{}", id(old), id(n))),
            None => missing.push(old.clone()),
        }
    }
    (pairs, missing)
}

fn pick_words(pairs: &[String], missing: &[String], empty: &[String]) -> String {
    let mut out = format!("picked {}", pairs.join(", "));
    let left: Vec<&str> = missing.iter().chain(empty).map(|o| id(o)).collect();
    if !left.is_empty() {
        let _ = write!(out, "; {} not applied: {}", left.len(), left.join(", "));
    }
    out
}

fn stop_reason(stderr: &str) -> String {
    let files = sync::in_the_way(stderr);
    if files.is_empty() {
        stderr.lines().next().unwrap_or("git refused").to_owned()
    } else {
        format!("in the way of the pick: {}", files.join(", "))
    }
}

pub(crate) fn run(
    s: &Session,
    gate: Option<&Gatekeeper>,
    session: SessionId,
    (main, policy): (&Snapshot, &Policy),
    (plan, tip): (&SyncPlan, &str),
) -> SyncEnd {
    let signed = s.signed_git();
    let (git, root) = (&signed, &s.root);
    let before = sync::resolve(git, root, "HEAD").ok().flatten();
    let (oids, empty) = match plan {
        SyncPlan::Pick { oids, empty } => (oids.clone(), empty.clone()),
        SyncPlan::FastForward { .. } => (Vec::new(), Vec::new()),
    };
    let landed = || picks(s, before.as_deref(), &oids);
    let stopped = |at: Option<String>, why: Option<String>, missing: &[String]| {
        let cherry = sync::resolve(git, root, "CHERRY_PICK_HEAD").ok().flatten();
        let at = at.or(cherry).or_else(|| missing.first().cloned());
        let at = at.unwrap_or_default();
        SyncEnd::Stopped { at, why, after: 0 }
    };
    let (end, outcome, exit) = match ops::apply(git, root, main, policy, &plan.request()) {
        Ok(OpOutcome::Done | OpOutcome::Skipped(_)) => {
            let head = sync::resolve(git, root, "HEAD").ok().flatten();
            if let Some(h) = &head {
                record(s, session, tip, h);
            }
            let words = match plan {
                SyncPlan::FastForward { to } => format!("fast-forwarded to {}", id(to)),
                SyncPlan::Pick { .. } => {
                    let (pairs, missing) = landed();
                    pick_words(&pairs, &missing, &empty)
                }
            };
            (SyncEnd::Done, words, Some(0))
        }
        Ok(OpOutcome::Conflicted(_)) => {
            let (pairs, missing) = landed();
            let end = stopped(None, None, &missing);
            let SyncEnd::Stopped { at, .. } = &end else {
                unreachable!("built just above")
            };
            let done = pick_words(&pairs, &missing, &empty);
            let words = format!("stopped on {} (conflict); {done}", id(at));
            (end, words, Some(1))
        }
        Err(ops::Error::NotAllowed { head, .. }) => {
            let now = super::super::model::head_words(&head, |_| None);
            let words = format!("refused: HEAD is {now} now");
            (SyncEnd::Stale, words, None)
        }
        Err(ops::Error::Git(mono_git::run::GitError::Failed { stderr, code, .. }))
            if !oids.is_empty() =>
        {
            let (pairs, missing) = landed();
            let why = stop_reason(&stderr);
            let end = stopped(None, Some(why.clone()), &missing);
            let done = pick_words(&pairs, &missing, &empty);
            (end, format!("stopped: {why}; {done}"), code)
        }
        Err(e) => {
            let words = format!("failed: {e}");
            let card = ErrorCard::op("Sync failed", &e);
            (SyncEnd::Failed(card), words, None)
        }
    };
    let step = Step {
        argv: plan.argv().iter().map(|a| id(a).to_owned()).collect(),
        cwd: root.clone(),
        exit,
        outcome,
    };
    audit(gate, session, step);
    let refreshed = refreshed_at(s, "Sync", OpEnd::Done).0;
    match end {
        SyncEnd::Done => match refreshed {
            OpEnd::Failed(card) => SyncEnd::Failed(card),
            _ => SyncEnd::Done,
        },
        SyncEnd::Stopped { at, why, .. } => SyncEnd::Stopped {
            at,
            why,
            after: s.handle.latest().generation,
        },
        other => other,
    }
}

#[cfg(test)]
mod tests;
