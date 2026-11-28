use std::path::PathBuf;
use std::time::Duration;

use mono_agents::audit::{AuditStore, Filters};
use mono_agents::policy::Gatekeeper;
use mono_core::domain::{Repo, RepoMeta, Session as Row};
use mono_core::events::Bus;
use mono_core::store::{Store, repos};
use mono_git::run::Git;
use mono_git::state::HeadState;

use super::*;
use crate::testing::{isolated_git, put};
use crate::views::repo::jobs::start;

struct Pair {
    _dir: tempfile::TempDir,
    root: PathBuf,
    wt: PathBuf,
    git: Git,
    s: Arc<Session>,
    id: SessionId,
}

impl Pair {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let git = isolated_git(&home);
        let sh = |argv: &[&str]| git.raw(&root, argv, Duration::from_secs(30)).unwrap();
        sh(&["init", "-q", "-b", "main"]);
        put(root.join("a.txt"), "one\ntwo\nthree\n");
        sh(&["add", "-A"]);
        sh(&["commit", "-q", "-m", "base"]);
        sh(&["switch", "-q", "-c", "feat"]);
        put(root.join(".git/info/exclude"), "/.monochrome-worktrees/\n");
        let wt = root.join(".monochrome-worktrees/0a0b0c0d");
        sh(&["worktree", "add", "-q", "-b", "task", wt.to_str().unwrap()]);
        let store = Store::open_in_memory().unwrap();
        let repo = Repo {
            id: RepoId::new(),
            path: root.clone(),
            name: "acme".into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: RepoMeta::default(),
        };
        repos::insert(store.conn(), &repo).unwrap();
        let id = SessionId::new();
        let row = Row {
            id,
            workstream: None,
            harness: "fake".into(),
            model: String::new(),
            started_at: time::OffsetDateTime::now_utc(),
            ended_at: None,
            transcript_path: "/data/t.jsonl".into(),
        };
        sessions::insert(store.conn(), &row).unwrap();
        let origin = sessions::Origin {
            repo: repo.id,
            branch: None,
            title: "t".into(),
            profile: None,
        };
        sessions::set_origin(store.conn(), id, &origin).unwrap();
        sessions::set_worktree(store.conn(), id, &wt, Some("task")).unwrap();
        let s = start(&root, Bus::new(), Some(store), None, git.clone(), None)
            .unwrap()
            .0;
        Self {
            _dir: dir,
            root,
            wt,
            git,
            s,
            id,
        }
    }

    fn sh(&self, at: &Path, argv: &[&str]) -> String {
        let out = self.git.raw(at, argv, Duration::from_secs(30)).unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn wt_commit(&self, file: &str, body: &str) -> String {
        put(self.wt.join(file), body);
        self.sh(&self.wt, &["add", "-A"]);
        self.sh(&self.wt, &["commit", "-q", "-m", file]);
        self.sh(&self.wt, &["rev-parse", "HEAD"])
    }

    fn main_snap(&self) -> Arc<Snapshot> {
        self.s.handle.refresh(&self.git).unwrap();
        self.s.handle.latest()
    }

    fn doc(&self, w: &Watched) -> ReviewDoc {
        w.handle.refresh(&self.git).unwrap();
        let wt = w.handle.latest();
        review(&self.s, self.id, &self.wt, (&self.main_snap(), &wt), None).unwrap()
    }

    fn synced(&self) -> Option<String> {
        let read = |st: &mono_core::store::Store| {
            let repo = self.s.repo_row.as_ref().unwrap().id;
            let open = sessions::open_worktrees(st.conn(), repo).unwrap();
            open.into_iter().find(|w| w.session == self.id)?.synced_tip
        };
        with_store(&self.s, read).flatten()
    }

    fn policy(&self) -> Policy {
        self.s.policy.clone()
    }
}

fn archive() -> (tempfile::TempDir, Arc<AuditStore>, Gatekeeper) {
    let dir = tempfile::tempdir().unwrap();
    let archive = Arc::new(AuditStore::open(&dir.path().join("audit.db"), None).unwrap());
    let gate = Gatekeeper::new(Some(archive.clone()));
    (dir, archive, gate)
}

fn events(archive: &AuditStore, id: SessionId) -> Vec<(String, String, String)> {
    archive.flush().unwrap();
    let only = Filters {
        session: Some(id.0.to_string()),
        ..Filters::default()
    };
    let hits = archive.search("", &only).unwrap();
    hits.into_iter()
        .map(|h| {
            let detail = archive.detail(h.id).unwrap().unwrap();
            let payload = detail.payload.unwrap_or_default();
            (h.subject, h.outcome, payload)
        })
        .collect()
}

#[test]
fn the_review_reads_the_range_its_marks_and_the_worktrees_own_files() {
    let p = Pair::new();
    let w = watch(&p.s, &p.wt).unwrap();
    let one = p.wt_commit("a.txt", "one\nTWO\nthree\n");
    let two = p.wt_commit("b.txt", "new\n");
    p.sh(
        &p.root,
        &["commit", "-q", "--allow-empty", "-m", "main moved"],
    );
    p.sh(&p.root, &["cherry-pick", &one]);
    put(p.wt.join("a.txt"), "one\nTWO\nthree\nfour\n");
    put(p.wt.join("c.txt"), "staged\n");
    p.sh(&p.wt, &["add", "c.txt"]);
    put(p.wt.join("d.txt"), "loose\n");
    let doc = p.doc(&w);
    let ids: Vec<(&str, bool)> = doc
        .commits
        .iter()
        .map(|c| (c.id.as_str(), c.applied))
        .collect();
    assert_eq!(ids, [(one.as_str(), true), (two.as_str(), false)]);
    assert_eq!(doc.wt_head, two);
    assert!(!doc.ancestor, "main moved with its own pick");
    assert_eq!(doc.uncommitted, 3);
    let files: Vec<(&str, HunkOp)> = (0..doc.diff.files.len())
        .map(|i| (doc.diff.files[i].path(), doc.diff.op_of(i)))
        .collect();
    assert_eq!(
        files,
        [
            ("a.txt", HunkOp::None),
            ("b.txt", HunkOp::None),
            ("c.txt", HunkOp::Unstage),
            ("a.txt", HunkOp::Stage),
            ("d.txt", HunkOp::None),
        ]
    );
    assert_eq!(doc.diff.key, DiffKey::Session(p.id));
    assert_eq!(p.synced(), None, "one commit is still to sync");
}

#[test]
fn a_review_that_finds_every_commit_applied_records_the_sync() {
    let p = Pair::new();
    let w = watch(&p.s, &p.wt).unwrap();
    let one = p.wt_commit("a.txt", "one\nTWO\nthree\n");
    p.sh(
        &p.root,
        &["commit", "-q", "--allow-empty", "-m", "main moved"],
    );
    p.sh(&p.root, &["cherry-pick", &one]);
    let doc = p.doc(&w);
    assert!(doc.commits.iter().all(|c| c.applied));
    assert_eq!(p.synced().as_deref(), Some(one.as_str()));
}

#[test]
fn a_hunk_stages_in_the_worktrees_own_index_and_publishes_its_snapshot() {
    let p = Pair::new();
    let w = watch(&p.s, &p.wt).unwrap();
    put(p.wt.join("a.txt"), "one\nTWO\nthree\n");
    put(p.root.join("a.txt"), "one\nmain\nthree\n");
    let doc = p.doc(&w);
    let file = (0..doc.diff.files.len())
        .find(|i| doc.diff.op_of(*i) == HunkOp::Stage)
        .unwrap();
    let before = w.handle.latest();
    let at = (&*before, &p.policy());
    hunk(&p.s, &w, at, &doc.diff, (file, 0)).unwrap();
    assert!(w.handle.latest().generation > before.generation);
    assert_eq!(w.handle.latest().staged.len(), 1, "the worktree's index");
    let main = p.sh(&p.root, &["diff", "--cached", "--name-only"]);
    assert!(main.is_empty(), "the main index is untouched: {main}");
    let stale = hunk(&p.s, &w, at, &doc.diff, (99, 0));
    assert!(stale.is_err(), "no such file");
}

#[test]
fn a_fast_forward_sync_moves_main_records_the_tip_and_is_audited() {
    let p = Pair::new();
    let w = watch(&p.s, &p.wt).unwrap();
    let tip = p.wt_commit("b.txt", "new\n");
    let doc = p.doc(&w);
    assert!(doc.ancestor);
    let main = p.main_snap();
    let policy = p.policy();
    let plan = super::super::super::model::plan(&main, &policy, &doc).unwrap();
    assert_eq!(plan, SyncPlan::FastForward { to: tip.clone() });
    let (_d, archive, gate) = archive();
    let end = run(&p.s, Some(&gate), p.id, (&main, &policy), (&plan, &tip));
    assert_eq!(end, SyncEnd::Done);
    assert_eq!(p.sh(&p.root, &["rev-parse", "HEAD"]), tip);
    assert_eq!(p.synced().as_deref(), Some(tip.as_str()));
    let got = events(&archive, p.id);
    assert_eq!(got.len(), 1, "{got:?}");
    let (subject, outcome, payload) = &got[0];
    assert!(
        subject.contains("--ff-only") && subject.contains(&tip[..12]),
        "{subject}"
    );
    assert_eq!(outcome, "exit:0");
    let words = format!("fast-forwarded to {}", &tip[..12]);
    assert!(payload.contains(&words), "{payload}");
}

#[test]
fn a_pick_keeps_the_oid_map_and_a_conflict_stops_on_its_commit() {
    let p = Pair::new();
    let w = watch(&p.s, &p.wt).unwrap();
    let one = p.wt_commit("b.txt", "new\n");
    p.sh(
        &p.root,
        &["commit", "-q", "--allow-empty", "-m", "main moved"],
    );
    let (_d, archive, gate) = archive();
    let main = p.main_snap();
    let plan = SyncPlan::Pick {
        oids: vec![one.clone()],
        empty: vec![],
    };
    let end = run(&p.s, Some(&gate), p.id, (&main, &p.policy()), (&plan, &one));
    assert_eq!(end, SyncEnd::Done);
    let picked = p.sh(&p.root, &["rev-parse", "HEAD"]);
    let got = events(&archive, p.id);
    let map = format!("{}->{}", &one[..12], &picked[..12]);
    assert!(got[0].2.contains(&map), "{got:?}");
    assert_eq!(p.synced().as_deref(), Some(one.as_str()));
    let two = p.wt_commit("a.txt", "one\nTHEIRS\nthree\n");
    put(p.root.join("a.txt"), "one\nOURS\nthree\n");
    p.sh(&p.root, &["commit", "-q", "-am", "ours"]);
    let main = p.main_snap();
    let plan = SyncPlan::Pick {
        oids: vec![two.clone()],
        empty: vec![],
    };
    let end = run(&p.s, Some(&gate), p.id, (&main, &p.policy()), (&plan, &two));
    let SyncEnd::Stopped { at, why, after } = &end else {
        panic!("{end:?}")
    };
    assert_eq!((at, why), (&two, &None));
    assert_eq!(*after, p.s.handle.latest().generation);
    assert_eq!(p.s.handle.latest().head, HeadState::CherryPicking);
    let got = events(&archive, p.id);
    assert!(
        got.iter()
            .any(|e| e.2.contains(&format!("stopped on {}", &two[..12]))),
        "{got:?}"
    );
    drop(w);
}

#[test]
fn a_sync_on_a_moved_head_is_stale_and_a_refusal_is_audited() {
    let p = Pair::new();
    let tip = p.wt_commit("b.txt", "new\n");
    let main = p.main_snap();
    p.sh(&p.root, &["checkout", "-q", "--detach"]);
    let plan = SyncPlan::FastForward { to: tip.clone() };
    let (_d, archive, gate) = archive();
    let end = run(&p.s, Some(&gate), p.id, (&main, &p.policy()), (&plan, &tip));
    assert_eq!(end, SyncEnd::Stale);
    assert_ne!(p.sh(&p.root, &["rev-parse", "HEAD"]), tip);
    refused(
        &p.s,
        Some(&gate),
        p.id,
        (vec!["sync".into()], "nothing to sync"),
    );
    let got = events(&archive, p.id);
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got.iter().all(|(_, o, _)| o == "error"), "{got:?}");
    let said = |w: &str| got.iter().any(|(_, _, p)| p.contains(w));
    assert!(said("refused: nothing to sync"), "{got:?}");
    assert!(said("refused: HEAD is detached at"), "{got:?}");
}

#[test]
fn a_worktree_that_is_gone_cannot_be_watched_or_read() {
    let p = Pair::new();
    let w = watch(&p.s, &p.wt).unwrap();
    assert!(format!("{w:?}").contains("0a0b0c0d"));
    let wt = w.handle.latest();
    let main = p.main_snap();
    std::fs::remove_dir_all(&p.wt).unwrap();
    assert!(watch(&p.s, &p.wt).is_err());
    let e = review(&p.s, p.id, &p.wt, (&main, &wt), None).unwrap_err();
    assert_eq!(e.title, READ);
}

#[test]
fn an_empty_checkpoint_is_marked_left_out_and_counted_not_applied() {
    let p = Pair::new();
    let w = watch(&p.s, &p.wt).unwrap();
    p.sh(
        &p.wt,
        &["commit", "-q", "--allow-empty", "-m", "checkpoint"],
    );
    let empty = p.sh(&p.wt, &["rev-parse", "HEAD"]);
    let real = p.wt_commit("b.txt", "new\n");
    p.sh(
        &p.root,
        &["commit", "-q", "--allow-empty", "-m", "main moved"],
    );
    let doc = p.doc(&w);
    let marks: Vec<bool> = doc.commits.iter().map(|c| c.empty).collect();
    assert_eq!(marks, [true, false]);
    let main = p.main_snap();
    let policy = p.policy();
    let plan = super::super::super::model::plan(&main, &policy, &doc).unwrap();
    assert_eq!(
        plan,
        SyncPlan::Pick {
            oids: vec![real.clone()],
            empty: vec![empty.clone()],
        }
    );
    let (_d, archive, gate) = archive();
    let end = run(&p.s, Some(&gate), p.id, (&main, &policy), (&plan, &real));
    assert_eq!(end, SyncEnd::Done);
    assert_eq!(
        p.s.handle.latest().head,
        HeadState::OnBranch {
            name: "feat".into()
        }
    );
    let got = events(&archive, p.id);
    let words = format!("1 not applied: {}", &empty[..12]);
    assert!(got[0].2.contains(&words), "{got:?}");
    assert!(
        got[0].0.contains("--empty=drop"),
        "the argv that ran: {got:?}"
    );
}

#[test]
fn the_oid_map_pairs_by_patch_so_a_dropped_pick_names_no_commit() {
    let p = Pair::new();
    let one = p.wt_commit("a.txt", "one\nTWO\nthree\n");
    let two = p.wt_commit("b.txt", "new\n");
    put(p.root.join("a.txt"), "one\nTWO\nthree\n");
    p.sh(&p.root, &["commit", "-q", "-am", "same change"]);
    let main = p.main_snap();
    let plan = SyncPlan::Pick {
        oids: vec![one.clone(), two.clone()],
        empty: vec![],
    };
    let (_d, archive, gate) = archive();
    let end = run(&p.s, Some(&gate), p.id, (&main, &p.policy()), (&plan, &two));
    assert_eq!(end, SyncEnd::Done);
    let head = p.sh(&p.root, &["rev-parse", "HEAD"]);
    let got = events(&archive, p.id);
    let pair = format!("{}->{}", &two[..12], &head[..12]);
    assert!(got[0].2.contains(&pair), "{got:?}");
    assert!(!got[0].2.contains(&format!("{}->", &one[..12])), "{got:?}");
    assert!(
        got[0].2.contains(&format!("not applied: {}", &one[..12])),
        "{got:?}"
    );
}

#[test]
fn a_pick_refused_by_an_untracked_file_stops_naming_it() {
    let p = Pair::new();
    let one = p.wt_commit("b.txt", "new\n");
    p.sh(
        &p.root,
        &["commit", "-q", "--allow-empty", "-m", "main moved"],
    );
    put(p.root.join("b.txt"), "mine\n");
    let main = p.main_snap();
    let plan = SyncPlan::Pick {
        oids: vec![one.clone()],
        empty: vec![],
    };
    let (_d, archive, gate) = archive();
    let end = run(&p.s, Some(&gate), p.id, (&main, &p.policy()), (&plan, &one));
    let SyncEnd::Stopped { at, why, .. } = &end else {
        panic!("{end:?}")
    };
    assert_eq!(at, &one);
    assert_eq!(why.as_deref(), Some("in the way of the pick: b.txt"));
    let got = events(&archive, p.id);
    assert!(
        got[0].2.contains("stopped: in the way of the pick: b.txt"),
        "{got:?}"
    );
    assert_eq!(p.synced(), None);
}

#[test]
fn a_worktree_without_a_commit_or_a_foreign_one_is_refused_with_a_card() {
    let p = Pair::new();
    let wt = p.s.handle.latest();
    let main = p.main_snap();
    let empty = p.root.parent().unwrap().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    p.sh(&empty, &["init", "-q", "-b", "main"]);
    let e = review(&p.s, p.id, &empty, (&main, &wt), None).unwrap_err();
    assert!(e.detail.contains("no commit"), "{e:?}");
    let other = p.root.parent().unwrap().join("other");
    std::fs::create_dir_all(&other).unwrap();
    p.sh(&other, &["init", "-q", "-b", "main"]);
    put(other.join("z.txt"), "z\n");
    p.sh(&other, &["add", "-A"]);
    p.sh(&other, &["commit", "-q", "-m", "elsewhere"]);
    let e = review(&p.s, p.id, &other, (&main, &wt), None).unwrap_err();
    assert_eq!(e.title, READ, "its commit is unknown to the checkout");
    let there = other.to_str().unwrap();
    p.sh(&p.root, &["fetch", "-q", there, "HEAD"]);
    let e = review(&p.s, p.id, &other, (&main, &wt), None).unwrap_err();
    assert!(e.detail.contains("shares no history"), "{e:?}");
}

#[test]
fn conflicted_paths_count_once_among_the_uncommitted() {
    let mut s = crate::views::repo::model::fixtures::snap();
    s.staged.clear();
    s.unstaged.clear();
    s.untracked.clear();
    let n = s.conflicted.len();
    assert!(n > 0, "the fixture has a conflict");
    assert_eq!(uncommitted(&s), n);
}

#[test]
fn a_hunk_that_git_refuses_to_apply_twice_is_an_operation_card() {
    let p = Pair::new();
    let w = watch(&p.s, &p.wt).unwrap();
    put(p.wt.join("a.txt"), "one\nTWO\nthree\n");
    let doc = p.doc(&w);
    let file = (0..doc.diff.files.len())
        .find(|i| doc.diff.op_of(*i) == HunkOp::Stage)
        .unwrap();
    let before = w.handle.latest();
    let at = (&*before, &p.policy());
    hunk(&p.s, &w, at, &doc.diff, (file, 0)).unwrap();
    let again = hunk(&p.s, &w, at, &doc.diff, (file, 0));
    assert!(again.is_err(), "the hunk is staged already");
}

fn stored(p: &Pair) -> Vec<mono_core::domain::ReviewComment> {
    let read = |st: &mono_core::store::Store| review_comments::for_session(st.conn(), p.id);
    with_store(&p.s, read).unwrap().unwrap()
}

#[test]
fn comments_are_written_placed_on_each_read_and_moved_ones_written_back() {
    use crate::views::repo::model::{Place, hunk_text};
    use mono_core::domain::{CommentPart, CommentSide};
    let p = Pair::new();
    let w = watch(&p.s, &p.wt).unwrap();
    p.wt_commit("b.txt", "kept\n");
    put(p.wt.join("a.txt"), "one\nTWO\nthree\n");
    let doc = p.doc(&w);
    assert_eq!(doc.parts, [CommentPart::Range, CommentPart::Unstaged]);
    assert!(doc.comments.is_empty() && doc.draft.is_none());
    let file = doc
        .diff
        .files
        .iter()
        .position(|f| f.path() == "a.txt")
        .unwrap();
    let new = review_comments::New {
        session: p.id,
        path: "a.txt".into(),
        side: CommentSide::New,
        line: 2,
        part: CommentPart::Unstaged,
        hunk: hunk_text(&doc.diff.files[file].hunks[0]),
        anchor: "TWO".into(),
        anchor_before: Some("one".into()),
        anchor_after: Some("three".into()),
        body: "why upper case?".into(),
        at: time::OffsetDateTime::UNIX_EPOCH,
    };
    let cards = comment(&p.s, p.id, CommentAct::Add(Box::new(new)), &doc).unwrap();
    assert_eq!(cards.len(), 1);
    assert!(matches!(cards[0].at, Place::Row(_)), "{:?}", cards[0].at);
    assert!(
        cards[0].comment.created_at > time::OffsetDateTime::UNIX_EPOCH,
        "the pool's time"
    );
    put(p.wt.join("a.txt"), "zero\none\nTWO\nthree\n");
    let mut draft = cards[0].comment.clone();
    (draft.anchor, draft.line) = ("three".into(), 3);
    (draft.anchor_before, draft.anchor_after) = (Some("TWO".into()), None);
    w.handle.refresh(&p.git).unwrap();
    let wt = w.handle.latest();
    let main = p.main_snap();
    let moved = review(&p.s, p.id, &p.wt, (&main, &wt), Some((9, draft))).unwrap();
    assert_eq!(moved.comments[0].comment.line, 3, "followed its text");
    assert_eq!(stored(&p)[0].line, 3, "written back");
    let (seq, at) = moved.draft.clone().unwrap();
    assert_eq!((seq, at.line), (9, 4), "the draft placed too");
    let id = cards[0].comment.id;
    let sent = comment(&p.s, p.id, CommentAct::Sent(vec![id]), &moved).unwrap();
    assert!(sent[0].comment.sent_at.is_some());
    let edited = comment(&p.s, p.id, CommentAct::Edit(id, "why?".into()), &moved).unwrap();
    assert_eq!(edited[0].comment.body, "why?");
    assert!(
        edited[0].comment.sent_at.is_none(),
        "an edit sends it again"
    );
    put(p.wt.join("a.txt"), "one\nthree\n");
    let gone = p.doc(&w);
    assert!(gone.comments[0].comment.outdated, "its text left");
    assert!(stored(&p)[0].outdated);
    let none = comment(&p.s, p.id, CommentAct::Delete(id), &gone).unwrap();
    assert!(none.is_empty() && stored(&p).is_empty());
}

#[test]
fn a_comment_on_a_line_with_a_key_is_stored_masked_and_still_finds_its_line() {
    use crate::views::repo::model::{Place, hunk_text};
    use mono_core::domain::{CommentPart, CommentSide};
    const KEY: &str = "ghp_FAKEfakeFAKEfake0123456789abcdefABCD";
    let p = Pair::new();
    let w = watch(&p.s, &p.wt).unwrap();
    let line = format!("let k = \"{KEY}\";");
    put(p.wt.join("a.txt"), format!("one\n{line}\nthree\nfour\n"));
    let doc = p.doc(&w);
    let file = doc
        .diff
        .files
        .iter()
        .position(|f| f.path() == "a.txt")
        .unwrap();
    let on = |n: u32, anchor: &str, before: &str, after: &str| review_comments::New {
        session: p.id,
        path: "a.txt".into(),
        side: CommentSide::New,
        line: n,
        part: CommentPart::Unstaged,
        hunk: hunk_text(&doc.diff.files[file].hunks[0]),
        anchor: anchor.into(),
        anchor_before: Some(before.into()),
        anchor_after: Some(after.into()),
        body: "rotate this".into(),
        at: time::OffsetDateTime::UNIX_EPOCH,
    };
    comment(
        &p.s,
        p.id,
        CommentAct::Add(Box::new(on(2, &line, "one", "three"))),
        &doc,
    )
    .unwrap();
    let cards = comment(
        &p.s,
        p.id,
        CommentAct::Add(Box::new(on(3, "three", &line, "four"))),
        &doc,
    )
    .unwrap();
    assert!(
        cards.iter().all(|c| matches!(c.at, Place::Row(_))),
        "{cards:?}"
    );
    let kept = stored(&p);
    assert!(!kept[0].anchor.contains("FAKEfake"), "{}", kept[0].anchor);
    assert!(kept[0].anchor.starts_with("let k = "), "{}", kept[0].anchor);
    assert_eq!(
        kept[1].anchor, "three",
        "an ordinary line is stored as it was"
    );
    let (first, second) = (kept[0].clone(), kept[1].clone());
    let again = p.doc(&w);
    assert!(again.comments.iter().all(|c| !c.comment.outdated));
    assert_eq!(
        again.comments[0].comment.line, 2,
        "found by the masked text"
    );
    assert_eq!(
        stored(&p),
        vec![first, second],
        "nothing moved, nothing written"
    );
    let changed = with_store(&p.s, |st| {
        mono_core::store::remask::all(st.conn(), mono_core::redact::Rules::builtin())
    })
    .unwrap()
    .unwrap();
    assert_eq!(changed.rows("review_comment"), 0, "already masked");
    let after = p.doc(&w);
    assert!(after.comments.iter().all(|c| !c.comment.outdated));
    assert_eq!(after.comments[0].comment.line, 2);
}

#[test]
fn a_staged_hunk_is_unstaged_in_the_worktrees_own_index() {
    let p = Pair::new();
    let w = watch(&p.s, &p.wt).unwrap();
    put(p.wt.join("a.txt"), "one\nTWO\nthree\n");
    let doc = p.doc(&w);
    let file = (0..doc.diff.files.len())
        .find(|i| doc.diff.op_of(*i) == HunkOp::Stage)
        .unwrap();
    let before = w.handle.latest();
    hunk(&p.s, &w, (&*before, &p.policy()), &doc.diff, (file, 0)).unwrap();
    let staged = p.doc(&w);
    let file = (0..staged.diff.files.len())
        .find(|i| staged.diff.op_of(*i) == HunkOp::Unstage)
        .expect("the staged change is offered for unstaging");
    let now = w.handle.latest();
    assert_eq!(now.staged.len(), 1);
    hunk(&p.s, &w, (&*now, &p.policy()), &staged.diff, (file, 0)).unwrap();
    assert!(w.handle.latest().staged.is_empty(), "taken back");
}

#[test]
fn a_hunk_of_a_committed_file_has_nothing_to_apply() {
    let p = Pair::new();
    let w = watch(&p.s, &p.wt).unwrap();
    p.wt_commit("b.txt", "new\n");
    let doc = p.doc(&w);
    let file = (0..doc.diff.files.len())
        .find(|i| doc.diff.op_of(*i) == HunkOp::None)
        .expect("a committed file has no hunk operation");
    let now = w.handle.latest();
    let card = hunk(&p.s, &w, (&*now, &p.policy()), &doc.diff, (file, 0)).unwrap_err();
    assert_eq!(card.title, "Nothing to apply");
    assert_eq!(card.detail, "a committed file");
}

#[test]
fn a_stopped_pick_names_the_files_in_the_way_else_the_first_line_git_said() {
    assert_eq!(
        stop_reason("fatal: bad object\nmore text\n"),
        "fatal: bad object"
    );
    assert_eq!(stop_reason(""), "git refused");
}

#[test]
fn a_fast_forward_to_an_unknown_commit_fails_with_a_card_and_is_audited() {
    let p = Pair::new();
    let main = p.main_snap();
    let policy = p.policy();
    let missing = "0123456789abcdef0123456789abcdef01234567".to_owned();
    let plan = SyncPlan::FastForward {
        to: missing.clone(),
    };
    let (_d, archive, gate) = archive();
    let end = run(&p.s, Some(&gate), p.id, (&main, &policy), (&plan, &missing));
    assert!(matches!(end, SyncEnd::Failed(_)), "{end:?}");
    let got = events(&archive, p.id);
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].2.contains("failed:"), "{got:?}");
}

#[test]
fn a_comment_the_store_refuses_ends_as_a_comments_card() {
    use crate::views::repo::model::hunk_text;
    use mono_core::domain::{CommentPart, CommentSide};
    let p = Pair::new();
    let w = watch(&p.s, &p.wt).unwrap();
    put(p.wt.join("a.txt"), "one\nTWO\nthree\n");
    let doc = p.doc(&w);
    let new = review_comments::New {
        session: SessionId::new(),
        path: "a.txt".into(),
        side: CommentSide::New,
        line: 2,
        part: CommentPart::Unstaged,
        hunk: hunk_text(&doc.diff.files[0].hunks[0]),
        anchor: "TWO".into(),
        anchor_before: None,
        anchor_after: None,
        body: "why?".into(),
        at: time::OffsetDateTime::UNIX_EPOCH,
    };
    let e = comment(&p.s, p.id, CommentAct::Add(Box::new(new)), &doc).unwrap_err();
    assert_eq!(e.title, COMMENTS);
    assert!(!e.title.is_empty());
}

#[test]
fn a_pick_is_committed_as_the_window_profile() {
    let p = Pair::new();
    let one = p.wt_commit("b.txt", "new\n");
    p.sh(
        &p.root,
        &["commit", "-q", "--allow-empty", "-m", "main moved"],
    );
    let who = mono_core::settings::GitIdentity::parse("Ann Lee <ann@users.noreply.example>");
    p.s.set_who(Some(who.unwrap()));
    let main = p.main_snap();
    let plan = SyncPlan::Pick {
        oids: vec![one.clone()],
        empty: vec![],
    };
    let end = run(&p.s, None, p.id, (&main, &p.policy()), (&plan, &one));
    assert_eq!(end, SyncEnd::Done);
    let committer = p.sh(&p.root, &["log", "-1", "--format=%cn <%ce>"]);
    assert_eq!(committer.trim(), "Ann Lee <ann@users.noreply.example>");
}
