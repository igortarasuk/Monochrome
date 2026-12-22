use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use mono_core::domain::{CommentPart, CommentSide, ReviewComment, ReviewCommentId, SessionId};
use mono_core::store::review_comments::New;
use mono_git::ops::{OpRequest, Policy};
use mono_git::state::{HeadState, Op, Snapshot};

use super::super::diff::{DiffDoc, DiffKey, HunkOp};
use super::comments::{CommentCard, Place, Placed};
use super::{Effect, ErrorCard, RepoModel, WorkspaceTab};

pub(crate) const MOVED: &str = "changed underneath, look again";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RangeRow {
    pub id: String,
    pub merge: bool,
    pub author: String,
    pub age: String,
    pub subject: String,
    pub applied: bool,
    pub empty: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ReviewDoc {
    pub main_gen: u64,
    pub wt_gen: u64,
    pub wt_head: String,
    pub ancestor: bool,
    pub commits: Vec<RangeRow>,
    pub uncommitted: usize,
    pub diff: Arc<DiffDoc>,
    pub parts: Vec<CommentPart>,
    pub line_rows: Arc<[Vec<usize>; 2]>,
    pub comments: Vec<CommentCard>,
    pub draft: Option<(u64, Placed)>,
}

impl ReviewDoc {
    pub(crate) fn pair(&self) -> (u64, u64) {
        (self.main_gen, self.wt_gen)
    }

    pub(crate) fn unsent(&self) -> impl Iterator<Item = &CommentCard> {
        let open = |c: &&CommentCard| c.comment.sent_at.is_none();
        self.comments
            .iter()
            .filter(|c| matches!(c.at, Place::Row(_)))
            .filter(open)
    }

    pub(crate) fn outdated(&self) -> usize {
        let gone = |c: &&CommentCard| matches!(c.at, Place::Outdated { .. });
        self.comments.iter().filter(gone).count()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CommentAct {
    Add(Box<New>),
    Edit(ReviewCommentId, String),
    Delete(ReviewCommentId),
    Sent(Vec<ReviewCommentId>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    New(Box<ReviewComment>),
    Edit(ReviewCommentId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Draft {
    pub seq: u64,
    pub target: Target,
    pub text: String,
    pub placed: Option<((u64, u64), Place)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SyncPlan {
    FastForward {
        to: String,
    },
    Pick {
        oids: Vec<String>,
        empty: Vec<String>,
    },
}

impl SyncPlan {
    pub(crate) fn request(&self) -> OpRequest {
        match self {
            SyncPlan::FastForward { to } => OpRequest::FastForward { to: to.clone() },
            SyncPlan::Pick { oids, .. } => OpRequest::CherryPick { oids: oids.clone() },
        }
    }

    pub(crate) fn argv(&self) -> Vec<String> {
        mono_git::ops::sync_argv(&self.request()).unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    Detached,
    Busy(&'static str),
    DefaultBranch(String),
    Dirty,
    Nothing,
    Merge(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Detached => {
                f.write_str("the main checkout is detached: switch it to a branch first")
            }
            Refusal::Busy(w) => write!(f, "the main checkout is {w}: finish or abort it first"),
            Refusal::DefaultBranch(b) => write!(
                f,
                "{b} is the default branch and direct commits are off (repo setting)"
            ),
            Refusal::Dirty => {
                f.write_str("the main checkout has uncommitted changes: commit or stash them first")
            }
            Refusal::Nothing => f.write_str("nothing to sync: every commit is applied"),
            Refusal::Merge(id) => write!(
                f,
                "{} is a merge commit: Sync brings plain commits only",
                super::short_id(id)
            ),
        }
    }
}

fn busy(head: &HeadState) -> &'static str {
    match head {
        HeadState::Rebasing { .. } => "mid-rebase",
        HeadState::Merging { .. } => "mid-merge",
        HeadState::Applying => "applying patches",
        HeadState::CherryPicking => "mid-cherry-pick",
        HeadState::Reverting => "mid-revert",
        HeadState::Sequencing { .. } => "stopped between picks",
        HeadState::Bisecting => "bisecting",
        HeadState::NoRepo => "without a repository",
        HeadState::OnBranch { .. } | HeadState::Detached { .. } => "busy",
    }
}

pub(crate) fn plan(main: &Snapshot, policy: &Policy, doc: &ReviewDoc) -> Result<SyncPlan, Refusal> {
    if !policy.allowed(main).contains(&Op::Sync) {
        return Err(match &main.head {
            HeadState::Detached { .. } => Refusal::Detached,
            HeadState::OnBranch { name } => Refusal::DefaultBranch(name.clone()),
            other => Refusal::Busy(busy(other)),
        });
    }
    let dirty = !(main.staged.is_empty() && main.unstaged.is_empty());
    if dirty || !main.conflicted.is_empty() {
        return Err(Refusal::Dirty);
    }
    if doc.commits.iter().all(|c| c.applied || c.empty) {
        return Err(Refusal::Nothing);
    }
    if let Some(m) = doc.commits.iter().find(|c| c.merge) {
        return Err(Refusal::Merge(m.id.clone()));
    }
    if doc.ancestor {
        return Ok(SyncPlan::FastForward {
            to: doc.wt_head.clone(),
        });
    }
    let open = doc.commits.iter().filter(|c| !c.applied);
    let (empty, oids): (Vec<&RangeRow>, Vec<&RangeRow>) = open.partition(|c| c.empty);
    let ids = |v: Vec<&RangeRow>| v.into_iter().map(|c| c.id.clone()).collect();
    Ok(SyncPlan::Pick {
        oids: ids(oids),
        empty: ids(empty),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SyncEnd {
    Done,
    Stopped {
        at: String,
        why: Option<String>,
        after: u64,
    },
    Stale,
    Failed(ErrorCard),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stop {
    pub at: String,
    pub why: Option<String>,
    pub after: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct Review {
    pub session: SessionId,
    pub path: PathBuf,
    pub worktree: Option<Arc<Snapshot>>,
    pub doc: Option<Arc<ReviewDoc>>,
    pub error: Option<ErrorCard>,
    pub syncing: bool,
    pub hunking: bool,
    pub stopped: Option<Stop>,
    pub notice: Option<((u64, u64), String)>,
    pub draft: Option<Draft>,
    pub writing: bool,
    pub(super) drafts: u64,
    pub(super) written: u64,
}

impl Review {
    fn new(session: SessionId, path: PathBuf) -> Self {
        Self {
            session,
            path,
            worktree: None,
            doc: None,
            error: None,
            syncing: false,
            hunking: false,
            stopped: None,
            notice: None,
            draft: None,
            writing: false,
            drafts: 0,
            written: 0,
        }
    }

    pub(crate) fn wt_latest(&self) -> u64 {
        self.worktree.as_ref().map_or(0, |s| s.generation)
    }
}

#[derive(Clone, Debug)]
pub(crate) enum ReviewMsg {
    Open {
        session: SessionId,
        path: PathBuf,
        file: Option<String>,
    },
    Watched {
        session: SessionId,
        out: Result<Arc<Snapshot>, ErrorCard>,
    },
    Changed {
        session: SessionId,
        snapshot: Arc<Snapshot>,
    },
    Gutter {
        session: SessionId,
        pair: (u64, u64),
        row: usize,
        side: CommentSide,
    },
    EditComment {
        session: SessionId,
        pair: (u64, u64),
        id: ReviewCommentId,
    },
    DeleteComment {
        session: SessionId,
        pair: (u64, u64),
        id: ReviewCommentId,
    },
    DraftText {
        session: SessionId,
        text: String,
    },
    SaveDraft {
        session: SessionId,
        pair: (u64, u64),
    },
    CancelDraft(SessionId),
    Commented {
        session: SessionId,
        pair: (u64, u64),
        seq: Option<u64>,
        out: Result<Vec<CommentCard>, ErrorCard>,
    },
    Send {
        session: SessionId,
        pair: (u64, u64),
    },
    SendRefused {
        session: SessionId,
        why: String,
    },
    Loaded {
        session: SessionId,
        pair: (u64, u64),
        written: u64,
        out: Result<Arc<ReviewDoc>, ErrorCard>,
    },
    Sync {
        session: SessionId,
        pair: (u64, u64),
    },
    Synced {
        session: SessionId,
        end: SyncEnd,
    },
    HunkDone {
        session: SessionId,
        out: Result<(), ErrorCard>,
    },
}

#[derive(Clone, Debug)]
pub(crate) enum ReviewFx {
    Watch {
        session: SessionId,
        path: PathBuf,
    },
    Unwatch(SessionId),
    Load {
        session: SessionId,
        path: PathBuf,
        main: Arc<Snapshot>,
        worktree: Arc<Snapshot>,
        draft: Option<(u64, ReviewComment)>,
        written: u64,
    },
    Comment {
        session: SessionId,
        seq: Option<u64>,
        act: CommentAct,
        doc: Arc<ReviewDoc>,
    },
    Send {
        session: SessionId,
        block: String,
        ids: Vec<ReviewCommentId>,
        doc: Arc<ReviewDoc>,
    },
    Hunk {
        session: SessionId,
        worktree: Arc<Snapshot>,
        policy: Policy,
        doc: Arc<DiffDoc>,
        file: usize,
        hunk: usize,
    },
    Sync {
        session: SessionId,
        main: Arc<Snapshot>,
        policy: Policy,
        plan: SyncPlan,
        tip: String,
    },
    Refused {
        session: SessionId,
        argv: Vec<String>,
        why: String,
    },
}

impl RepoModel {
    pub(crate) fn review(&self, session: SessionId) -> Option<&Review> {
        self.reviews.iter().find(|r| r.session == session)
    }

    pub(super) fn review_mut(&mut self, session: SessionId) -> Option<&mut Review> {
        self.reviews.iter_mut().find(|r| r.session == session)
    }

    pub(crate) fn review_live(&self, session: SessionId) -> Option<&Arc<ReviewDoc>> {
        let r = self.review(session)?;
        let doc = r.doc.as_ref()?;
        let live = doc.main_gen == self.latest() && doc.wt_gen == r.wt_latest();
        live.then_some(doc)
    }

    pub(super) fn load_review(&self, session: SessionId) -> Option<Effect> {
        let r = self.review(session)?;
        let draft = r.draft.as_ref().and_then(|d| match &d.target {
            Target::New(c) => Some((d.seq, ReviewComment::clone(c))),
            Target::Edit(_) => None,
        });
        Some(Effect::Review(ReviewFx::Load {
            session,
            path: r.path.clone(),
            main: self.snapshot.clone()?,
            worktree: r.worktree.clone()?,
            draft,
            written: r.written,
        }))
    }

    pub(crate) fn sync_offer(&self, session: SessionId) -> Option<Result<SyncPlan, Refusal>> {
        let doc = self.review(session)?.doc.as_ref()?;
        Some(plan(self.snapshot.as_ref()?, &self.policy(), doc))
    }

    pub(super) fn close_review(&mut self, session: SessionId) -> Vec<Effect> {
        let before = self.reviews.len();
        self.reviews.retain(|r| r.session != session);
        if self.reviews.len() == before {
            return Vec::new();
        }
        vec![Effect::Review(ReviewFx::Unwatch(session))]
    }

    pub(super) fn reviews_snapshot(&mut self, snap: &Snapshot) {
        let on_branch = matches!(snap.head, HeadState::OnBranch { .. });
        for r in &mut self.reviews {
            if on_branch
                && r.stopped
                    .as_ref()
                    .is_some_and(|s| snap.generation > s.after)
            {
                r.stopped = None;
            }
            if r.notice
                .as_ref()
                .is_some_and(|((m, _), _)| snap.generation > *m)
            {
                r.notice = None;
            }
        }
    }

    pub(super) fn review_msg(&mut self, msg: ReviewMsg) -> Vec<Effect> {
        match msg {
            ReviewMsg::Open {
                session,
                path,
                file,
            } => self.open_review(session, path, file),
            ReviewMsg::Watched { session, out } => {
                let Some(r) = self.review_mut(session) else {
                    return vec![Effect::Review(ReviewFx::Unwatch(session))];
                };
                match out {
                    Ok(s) => self.worktree_changed(session, s),
                    Err(e) => {
                        r.error = Some(e);
                        Vec::new()
                    }
                }
            }
            ReviewMsg::Changed { session, snapshot } => self.worktree_changed(session, snapshot),
            ReviewMsg::Loaded {
                session,
                pair,
                written,
                out,
            } => self.review_loaded(session, pair, written, out),
            ReviewMsg::Sync { session, pair } => self.sync_press(session, pair),
            ReviewMsg::Synced { session, end } => self.synced(session, end),
            ReviewMsg::Gutter {
                session,
                pair,
                row,
                side,
            } => self.gutter(session, pair, row, side),
            ReviewMsg::EditComment { session, pair, id } => self.edit_press(session, pair, id),
            ReviewMsg::DeleteComment { session, pair, id } => {
                self.write_press(session, pair, None, CommentAct::Delete(id))
            }
            ReviewMsg::DraftText { session, text } => {
                if let Some(d) = self.review_mut(session).and_then(|r| r.draft.as_mut()) {
                    d.text = text;
                }
                Vec::new()
            }
            ReviewMsg::SaveDraft { session, pair } => self.save_draft(session, pair),
            ReviewMsg::CancelDraft(session) => {
                if let Some(r) = self.review_mut(session) {
                    r.draft = None;
                }
                Vec::new()
            }
            ReviewMsg::Commented {
                session,
                pair,
                seq,
                out,
            } => self.commented(session, pair, seq, out),
            ReviewMsg::Send { session, pair } => self.send_press(session, pair),
            ReviewMsg::SendRefused { session, why } => {
                let now = self.latest();
                if let Some(r) = self.review_mut(session) {
                    r.writing = false;
                    r.notice = Some(((now, r.wt_latest()), why));
                }
                Vec::new()
            }
            ReviewMsg::HunkDone { session, out } => {
                if let Some(r) = self.review_mut(session) {
                    r.hunking = false;
                }
                if let Err(e) = out {
                    self.error(e);
                }
                Vec::new()
            }
        }
    }

    fn open_review(
        &mut self,
        session: SessionId,
        path: PathBuf,
        file: Option<String>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        if self.review(session).is_none() {
            self.reviews.push(Review::new(session, path.clone()));
            fx.push(Effect::Review(ReviewFx::Watch { session, path }));
        }
        let key = DiffKey::Session(session);
        self.tabs.open(super::Tab::Diff(key.clone()));
        self.diff_state.diff_tabs.jump = file;
        fx.extend(self.choose(key));
        fx.extend(self.jump_pending());
        fx
    }

    fn worktree_changed(&mut self, session: SessionId, snap: Arc<Snapshot>) -> Vec<Effect> {
        let Some(r) = self.review_mut(session) else {
            return Vec::new();
        };
        if snap.generation <= r.wt_latest() {
            return Vec::new();
        }
        let g = snap.generation;
        r.worktree = Some(snap);
        r.error = None;
        if r.notice.as_ref().is_some_and(|((_, w), _)| g > *w) {
            r.notice = None;
        }
        if self.diff_state.selection == Some(DiffKey::Session(session)) {
            return self.load_review(session).into_iter().collect();
        }
        Vec::new()
    }

    fn review_loaded(
        &mut self,
        session: SessionId,
        (main, wt): (u64, u64),
        written: u64,
        out: Result<Arc<ReviewDoc>, ErrorCard>,
    ) -> Vec<Effect> {
        let latest = self.latest();
        let Some(r) = self.review_mut(session) else {
            return Vec::new();
        };
        if main != latest || wt != r.wt_latest() {
            return Vec::new();
        }
        if written < r.written {
            return self.load_review(session).into_iter().collect();
        }
        let doc = match out {
            Ok(d) => d,
            Err(e) => {
                r.error = Some(e.clone());
                let key = DiffKey::Session(session);
                if self.diff_state.selection.as_ref() == Some(&key) {
                    self.diff_state.diff_error = Some((key, e));
                }
                return Vec::new();
            }
        };
        r.error = None;
        r.doc = Some(doc.clone());
        let again = r.draft.as_mut().is_some_and(|d| redraft(d, &doc));
        let mut fx: Vec<Effect> = Vec::new();
        if again {
            fx.extend(self.load_review(session));
        }
        if self.diff_state.selection != Some(DiffKey::Session(session)) {
            self.close_lost_draft(session);
            return fx;
        }
        if self.diff_state.diff.offer(main, latest, doc.diff.clone()) {
            self.diff_state.diff_error = None;
            fx.extend(self.diff_state.diff_changed());
            fx.extend(self.jump_pending());
        }
        self.close_lost_draft(session);
        fx
    }

    fn sync_press(&mut self, session: SessionId, pair: (u64, u64)) -> Vec<Effect> {
        let latest = self.latest();
        let Some(r) = self.review(session) else {
            return Vec::new();
        };
        if r.syncing || self.pending.is_some() {
            return Vec::new();
        }
        let now = (latest, r.wt_latest());
        let live = self.review_live(session).cloned();
        let (Some(doc), Some(main)) = (live.filter(|_| pair == now), self.snapshot.clone()) else {
            self.review_moved(session);
            return Vec::new();
        };
        let policy = self.policy();
        let planned = plan(&main, &policy, &doc);
        let Some(r) = self.review_mut(session) else {
            return Vec::new();
        };
        match planned {
            Ok(plan) => {
                r.syncing = true;
                r.notice = None;
                vec![Effect::Review(ReviewFx::Sync {
                    session,
                    main,
                    policy,
                    plan,
                    tip: doc.wt_head.clone(),
                })]
            }
            Err(why) => {
                let why = why.to_string();
                r.notice = Some((now, why.clone()));
                let argv = vec!["sync".to_owned()];
                vec![Effect::Review(ReviewFx::Refused { session, argv, why })]
            }
        }
    }

    fn synced(&mut self, session: SessionId, end: SyncEnd) -> Vec<Effect> {
        let pair = self.latest();
        let Some(r) = self.review_mut(session) else {
            return Vec::new();
        };
        r.syncing = false;
        let now = (pair, r.wt_latest());
        match end {
            SyncEnd::Done => Vec::new(),
            SyncEnd::Stale => {
                self.review_moved(session);
                Vec::new()
            }
            SyncEnd::Stopped { at, why, after } => {
                r.stopped = Some(Stop { at, why, after });
                self.workspace = WorkspaceTab::Changes;
                Vec::new()
            }
            SyncEnd::Failed(e) => {
                r.notice = Some((now, e.title.clone()));
                self.error(e);
                Vec::new()
            }
        }
    }

    pub(super) fn review_hunk(
        &mut self,
        session: SessionId,
        file: usize,
        hunk: usize,
    ) -> Vec<Effect> {
        let Some(doc) = self.diff_state.diff.get().cloned() else {
            return Vec::new();
        };
        let wt = self.review(session).and_then(|r| r.worktree.clone());
        let (Some(_), Some(worktree)) = (self.review_live(session), wt) else {
            return Vec::new();
        };
        let Some(r) = self.review_mut(session).filter(|r| !r.hunking) else {
            return Vec::new();
        };
        r.hunking = true;
        vec![Effect::Review(ReviewFx::Hunk {
            session,
            worktree,
            policy: self.policy(),
            doc,
            file,
            hunk,
        })]
    }

    pub(super) fn review_moved(&mut self, session: SessionId) {
        let latest = self.latest();
        if let Some(r) = self.review_mut(session) {
            r.notice = Some(((latest, r.wt_latest()), MOVED.to_owned()));
        }
    }

    pub(super) fn review_offers(&self, session: SessionId, op: HunkOp) -> bool {
        let needed = match op {
            HunkOp::Stage => Op::Stage,
            HunkOp::Unstage => Op::Unstage,
            HunkOp::None => return false,
        };
        let Some(r) = self.review(session) else {
            return false;
        };
        let Some(wt) = r.worktree.as_ref().filter(|_| !r.hunking) else {
            return false;
        };
        self.review_live(session).is_some() && self.policy().allowed(wt).contains(&needed)
    }
}

fn redraft(d: &mut Draft, doc: &ReviewDoc) -> bool {
    let Target::New(c) = &mut d.target else {
        return false;
    };
    match &doc.draft {
        Some((seq, p)) if *seq == d.seq => {
            c.line = p.line;
            c.hunk.clone_from(&p.hunk);
            d.placed = Some((doc.pair(), p.at));
            false
        }
        _ => d.placed.is_none_or(|(pair, _)| pair != doc.pair()),
    }
}

#[cfg(test)]
mod tests;
