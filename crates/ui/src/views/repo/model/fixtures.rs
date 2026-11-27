use std::collections::HashSet;
use std::sync::Arc;

use std::path::PathBuf;

use mono_core::domain::{
    CommentSide, MergeRequest, MergeRequestState, ReviewComment, ReviewCommentId, SessionId, TaskId,
};
use mono_git::ops::Policy;
use mono_git::parse::branch::Branch;
use mono_git::state::{Change, ChangeKind, Conflict, ConflictKind, HeadState, Snapshot};

use super::super::diff::{self as d, DiffDoc, DiffKey, HunkOp};
use super::super::log::{self as lg, LogDoc};
use super::branches::{Binding, BranchDoc, CardCtx, OrphanRow, RemoteBranch, RootTask, card};
use super::stashes::{StashDoc, StashRow};
use super::tree::{Layout, Section, tree_doc};
use super::{CommentCard, Effect, Msg, RepoModel, ReviewDoc, ReviewMsg, line_rows, place};

pub(crate) fn snap() -> Snapshot {
    let ch = |p: &str, kind| Change {
        path: p.into(),
        kind,
        from: None,
    };
    Snapshot {
        generation: 3,
        head: HeadState::OnBranch {
            name: "feat/x".into(),
        },
        staged: vec![
            ch("src/a.rs", ChangeKind::Modified),
            Change {
                path: "src/new.rs".into(),
                kind: ChangeKind::Renamed,
                from: Some("src/old.rs".into()),
            },
        ],
        unstaged: vec![
            ch("src/a.rs", ChangeKind::Modified),
            ch("crates/ui/src/views/x.rs", ChangeKind::Deleted),
        ],
        untracked: vec!["notes.txt".into()],
        conflicted: vec![Conflict {
            path: "c.txt".into(),
            kind: ConflictKind::DeletedByThem,
        }],
        ahead: 2,
        behind: 1,
        upstream_gone: false,
        upstream: Some("origin/feat/x".into()),
        stamps: std::collections::BTreeMap::default(),
    }
}

pub(crate) fn branch(name: &str, head: bool) -> Branch {
    let raw = format!(
        "refs/heads/{name}\0{}\0origin/{name}\0[ahead 1]\02026-10-15T10:00:00+03:00\0tip\0{}\n",
        "a".repeat(40),
        if head { "*" } else { " " }
    );
    mono_git::parse::branch::parse_branches(raw.as_bytes())
        .unwrap()
        .remove(0)
}

pub(crate) fn ctx(merged: Option<bool>, binding: Binding) -> CardCtx<'static> {
    CardCtx {
        default: Some("main"),
        merged,
        binding,
        delete_allowed: true,
        now_unix: 1_791_000_000,
    }
}

pub(crate) const CACHED: &[u8] =
    include_bytes!("../../../../../../tests/fixtures/git/diff/diff-cached.txt");
pub(crate) const WORKTREE: &[u8] =
    include_bytes!("../../../../../../tests/fixtures/git/diff/diff-worktree.txt");
pub(crate) const GAPS: &[u8] =
    include_bytes!("../../../../../../tests/fixtures/git/diff/diff-gaps.txt");
pub(crate) const LOG: &[u8] = include_bytes!("../../../../../../tests/fixtures/git/log.txt");

pub(crate) fn at(g: u64) -> Arc<Snapshot> {
    let mut s = snap();
    s.generation = g;
    s.conflicted.clear();
    s.unstaged = vec![Change {
        path: "letters.txt".into(),
        kind: ChangeKind::Modified,
        from: None,
    }];
    Arc::new(s)
}

pub(crate) fn unstaged_key() -> DiffKey {
    DiffKey::Path {
        section: Section::Unstaged,
        path: "letters.txt".into(),
    }
}

pub(crate) fn staged_key() -> DiffKey {
    DiffKey::Path {
        section: Section::Staged,
        path: "src/a.rs".into(),
    }
}

pub(crate) fn doc(key: DiffKey, raw: &[u8], op: HunkOp) -> Arc<DiffDoc> {
    let files = mono_git::parse::diff::parse_diff(raw).unwrap();
    Arc::new(d::build(key, None, files, op, d::LONG_LINE))
}

pub(crate) fn log_doc() -> Arc<LogDoc> {
    let commits = mono_git::parse::log::parse_log(LOG).unwrap();
    Arc::new(lg::build(commits, "main", &["origin".into()]))
}

pub(crate) fn long_log(times: usize) -> Arc<LogDoc> {
    let mut big = (*log_doc()).clone();
    let one = big.clone();
    for _ in 1..times {
        big.commits.extend_from_slice(&one.commits);
        big.dates.extend_from_slice(&one.dates);
        big.short.extend_from_slice(&one.short);
        big.refs.extend_from_slice(&one.refs);
        big.graph.rows.extend_from_slice(&one.graph.rows);
    }
    Arc::new(big)
}

pub(crate) fn detail() -> Arc<super::DetailDoc> {
    let raw = include_bytes!("../../../../../../tests/fixtures/git/show-numstat.txt");
    let d = mono_git::read::parse_commit_detail(raw).unwrap();
    Arc::new(super::detail_doc(d))
}

pub(crate) fn detail_as(id: &str) -> Arc<super::DetailDoc> {
    let mut d = (*detail()).clone();
    d.detail.id = id.to_owned();
    Arc::new(d)
}

pub(crate) fn branch_doc(offer_delete: bool) -> Arc<BranchDoc> {
    let mut b = card(&branch("old", false), ctx(Some(true), Binding::Orphan));
    b.offer_delete = offer_delete;
    Arc::new(BranchDoc {
        cards: vec![b],
        remotes: vec![remote("origin/feature/login"), remote("origin/old")],
        remote_error: None,
        policy: Policy {
            default_branch: "main".into(),
            direct_commits_allowed: false,
            ..Policy::default()
        },
        names: [("c0ffee".to_string(), "main".to_string())].into(),
        no_store: false,
        read: 0,
        registered: true,
        orphans: vec![orphan("old", true), orphan("wip", false)],
        orphan_error: None,
        roots: vec![RootTask {
            id: mono_core::domain::TaskId::new(),
            label: "[ENG-1] fix the thing".into(),
        }],
        roots_more: 0,
    })
}

pub(crate) fn remote(name: &str) -> RemoteBranch {
    RemoteBranch {
        name: name.into(),
        local: name.split_once('/').map_or(name, |(_, l)| l).into(),
        age: "2 d ago".into(),
        date: "2026-10-14 09:00".into(),
        subject: "remote tip".into(),
    }
}

pub(crate) fn stash_doc() -> Arc<StashDoc> {
    let row = |index: u32, c: char, message: &str| StashRow {
        index,
        oid: c.to_string().repeat(40),
        message: message.into(),
        age: "3 h ago".into(),
    };
    Arc::new(StashDoc {
        rows: vec![
            row(0, 'e', "On main: second"),
            row(1, '3', "On main: first"),
        ],
    })
}

pub(crate) fn orphan(name: &str, merged: bool) -> OrphanRow {
    OrphanRow {
        branch: name.into(),
        oid: "a".repeat(40),
        merged,
        last: "2026-10-15".into(),
        delete_blocked: (!merged).then(|| "not merged into main".to_owned()),
        checked_out: None,
    }
}

pub(crate) fn linear(mr: Option<MergeRequest>) -> Binding {
    Binding::Task {
        task: TaskId::new(),
        identifier: Some("ENG-1".into()),
        title: "fix the thing".into(),
        stage: "doing".into(),
        mr,
    }
}

pub(crate) fn open_mr() -> MergeRequest {
    MergeRequest {
        url: "https://forge.example.com/acme/x/-/merge_requests/12".into(),
        number: 12,
        state: MergeRequestState::Open,
    }
}

pub(crate) fn on_feature(binding: Binding) -> RepoModel {
    let mut m = RepoModel::default();
    let policy = Policy {
        default_branch: "main".into(),
        direct_commits_allowed: false,
        remote: None,
    };
    m.update(Msg::Opened {
        snapshot: at(1),
        policy: Some(policy.clone()),
        watch_error: None,
    });
    let mut doc = (*branch_doc(true)).clone();
    doc.policy = policy;
    doc.cards
        .push(card(&branch("feat/x", true), ctx(Some(false), binding)));
    m.update(Msg::Branches(1, Ok(Arc::new(doc))));
    m
}

pub(crate) fn opened() -> (RepoModel, Vec<Effect>) {
    let mut m = RepoModel::default();
    let fx = m.update(Msg::Opened {
        snapshot: at(1),
        policy: None,
        watch_error: None,
    });
    (m, fx)
}

pub(crate) fn loaded() -> RepoModel {
    let (mut m, _) = opened();
    let tree = Arc::new(tree_doc(&at(1), &HashSet::new(), Layout::Tree));
    m.update(Msg::Tree(1, tree));
    m.update(Msg::Log(1, Ok(log_doc())));
    m.update(Msg::Branches(1, Ok(branch_doc(true))));
    m.update(Msg::Select(unstaged_key()));
    m.update(Msg::Diff(
        1,
        unstaged_key(),
        Ok(doc(unstaged_key(), WORKTREE, HunkOp::Stage)),
    ));
    m
}

pub(crate) fn kinds(fx: &[Effect]) -> Vec<&'static str> {
    fx.iter()
        .filter(|e| !matches!(e, Effect::SaveLayout(_)))
        .map(|e| match e {
            Effect::LoadTree(..) => "tree",
            Effect::Refold(..) => "refold",
            Effect::LoadLog(..) => "log",
            Effect::LoadBranches(..) => "branches",
            Effect::ReadPolicy => "read-policy",
            Effect::LoadDiff(..) => "diff",
            Effect::DrawPdf { .. } => "draw-pdf",
            Effect::AllocPdf { .. } => "alloc-pdf",
            Effect::OpenPdf(_) => "open-pdf",
            Effect::KeepPdfs(_) => "keep-pdfs",
            Effect::Op(..) => "op",
            Effect::PanelOp(..) => "panel-op",
            Effect::Resolve(..) => "resolve",
            Effect::HunkPatch { .. } => "hunk",
            Effect::Copy(_) => "copy",
            Effect::CopyText(_) => "copy-text",
            Effect::Why(_) => "why",
            Effect::ShowIgnored(_) => "show ignored",
            Effect::Fs(_) => "fs",
            Effect::OpenPath(_) => "open-path",
            Effect::OpenTerminal(_) => "open-terminal",
            Effect::ScrollDiff(..) => "scroll",
            Effect::ListDir(..) => "list",
            Effect::LayoutExplorer(_) => "layout",
            Effect::IgnoreRules(..) => "ignore-rules",
            Effect::LoadDoc(_) => "load-doc",
            Effect::LoadStep(..) => "load-step",
            Effect::ReadBase(..) => "read-base",
            Effect::Parse(..) => "parse",
            Effect::Hunks(..) => "hunks",
            Effect::Minimap(..) => "minimap",
            Effect::Blame(_) => "blame",
            Effect::CommitMessage(_) => "commit-message",
            Effect::Save(..) => "save",
            Effect::SaveLayout(_) => unreachable!("filtered"),
            Effect::Numstat(_) => "numstat",
            Effect::ReadCommitted(..) => "read-committed",
            Effect::Find(..) => "find",
            Effect::Check(..) => "check",
            Effect::Focus(_) => "focus",
            Effect::RevealHistory(..) => "reveal-history",
            Effect::LoadDetail(_) => "detail",
            Effect::FilterLog(_) => "filter-log",
            Effect::PushMr(_) => "push-mr",
            Effect::Generate(_) => "generate",
            Effect::OpenUrl(_) => "open-url",
            Effect::Attach { .. } => "attach",
            Effect::LoadStashes(_) => "stashes",
            Effect::StashStat(_) => "stash-stat",
            Effect::Stash(_) => "stash",
            Effect::ListFiles(_) => "list-files",
            Effect::Search(_) => "search",
            Effect::Expand { .. } => "expand",
            Effect::DiffFind { .. } => "diff-find",
            Effect::PreviewParse(_) => "preview-parse",
            Effect::PreviewCheck { .. } => "preview-check",
            Effect::ReadContext(_) => "read-context",
            Effect::Replace(_) => "replace",
            Effect::RevealSearch(_) => "reveal-search",
            Effect::Rank(_) => "rank",
            Effect::RevealFinder(..) => "reveal-finder",
            Effect::Lint(_) => "lint",
            Effect::Review(fx) => match fx {
                super::ReviewFx::Watch { .. } => "watch",
                super::ReviewFx::Unwatch(_) => "unwatch",
                super::ReviewFx::Load { .. } => "review",
                super::ReviewFx::Hunk { .. } => "review-hunk",
                super::ReviewFx::Sync { .. } => "sync",
                super::ReviewFx::Refused { .. } => "sync-refused",
                super::ReviewFx::Comment { .. } => "comment",
                super::ReviewFx::Send { .. } => "send",
            },
        })
        .collect()
}

pub(crate) const PAIR: (u64, u64) = (2, 5);

pub(crate) fn clean(head: &str, g: u64) -> Snapshot {
    let mut s = snap();
    s.generation = g;
    s.head = HeadState::OnBranch { name: head.into() };
    s.staged.clear();
    s.unstaged.clear();
    s.conflicted.clear();
    s
}

pub(crate) fn comment(id: i64, side: CommentSide, line: u32, anchor: &str) -> ReviewComment {
    ReviewComment {
        id: ReviewCommentId(id),
        session: SessionId::new(),
        path: "letters.txt".into(),
        side,
        line,
        part: mono_core::domain::CommentPart::Unstaged,
        hunk: "@@ -1,6 +1,6 @@".into(),
        anchor: anchor.into(),
        anchor_before: None,
        anchor_after: None,
        body: format!("note {id}"),
        created_at: time::OffsetDateTime::UNIX_EPOCH,
        edited_at: None,
        sent_at: None,
        outdated: false,
    }
}

pub(crate) fn doc_with(
    session: SessionId,
    pair: (u64, u64),
    comments: Vec<ReviewComment>,
) -> ReviewDoc {
    let files = mono_git::parse::diff::parse_diff(WORKTREE).unwrap();
    let files: Vec<_> = files.into_iter().map(|f| (f, HunkOp::Stage)).collect();
    let parts = vec![mono_core::domain::CommentPart::Unstaged; files.len()];
    let diff = d::build_review(DiffKey::Session(session), files, d::LONG_LINE);
    let placed = place(&comments, &diff, &parts);
    let cards = comments
        .into_iter()
        .zip(&placed)
        .map(|(c, p)| CommentCard::new(c, p, "1 h ago".into()))
        .collect();
    ReviewDoc {
        session,
        main_gen: pair.0,
        wt_gen: pair.1,
        wt_head: String::new(),
        ancestor: false,
        commits: Vec::new(),
        uncommitted: 0,
        line_rows: Arc::new(line_rows(&diff)),
        diff: Arc::new(diff),
        parts,
        comments: cards,
        draft: None,
    }
}

pub(crate) fn load(m: &mut RepoModel, id: SessionId, doc: ReviewDoc) -> Vec<Effect> {
    let pair = doc.pair();
    let written = m.review(id).map_or(0, |r| r.written);
    m.update(Msg::Review(ReviewMsg::Loaded {
        session: id,
        pair,
        written,
        out: Ok(Arc::new(doc)),
    }))
}

pub(crate) fn reviewing(comments: Vec<ReviewComment>) -> (RepoModel, SessionId) {
    let mut m = loaded();
    m.update(Msg::Changed(Arc::new(clean("feat/x", PAIR.0))));
    let id = SessionId::new();
    let path = PathBuf::from("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d");
    m.update(Msg::Review(ReviewMsg::Open {
        session: id,
        path,
        file: None,
    }));
    m.update(Msg::Review(ReviewMsg::Watched {
        session: id,
        out: Ok(Arc::new(clean("task", PAIR.1))),
    }));
    let comments = comments.into_iter().map(|mut c| {
        c.session = id;
        c
    });
    load(&mut m, id, doc_with(id, PAIR, comments.collect()));
    assert!(m.review_shown().is_some());
    (m, id)
}

pub(crate) fn land(m: &mut RepoModel, msg: Msg) -> Vec<Effect> {
    let fx = m.update(msg);
    for e in &fx {
        if let Effect::AllocPdf { rel, page, handle } = e {
            let gone = Err("no renderer in a model test".to_owned());
            m.update(Msg::PdfAllocated(rel.clone(), *page, handle.id(), gone));
        }
    }
    fx
}
