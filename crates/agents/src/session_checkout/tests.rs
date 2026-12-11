use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use mono_core::domain::{RepoId, RepoMeta, Session, Stage, TaskSource, WorkstreamId};
use mono_core::store::{repos, tasks, workstreams};

use super::*;
use crate::audit::AuditStore;

fn fixture() -> Vec<Worktree> {
    let raw = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/git/worktree/list-porcelain-z.txt"
    ))
    .unwrap();
    worktree::parse_list(&raw).unwrap()
}

const PROJECT: &str = "/srv/acme/widget";
const HEAD: &str = "51ce9e87ebe3dd7e2b9532640406e6e21269e8c8";

fn on(name: &str) -> HeadState {
    HeadState::OnBranch { name: name.into() }
}

fn stored(task: Option<TaskId>, path: &str) -> sessions::OpenWorktree {
    sessions::OpenWorktree {
        session: SessionId::new(),
        task,
        path: path.into(),
        branch: None,
        started_at: time::OffsetDateTime::UNIX_EPOCH,
        synced_tip: None,
    }
}

fn planned(task: Option<&TaskBranch>, stored: &[sessions::OpenWorktree]) -> (SessionId, Planned) {
    planned_live(task, stored, &[])
}

fn planned_live(
    task: Option<&TaskBranch>,
    stored: &[sessions::OpenWorktree],
    live: &[SessionId],
) -> (SessionId, Planned) {
    let listed = fixture();
    let session = SessionId::new();
    let head = on("main");
    let got = plan(&Facts {
        project: Path::new(PROJECT),
        session,
        head: &head,
        default_branch: "main",
        task,
        listed: &listed,
        stored,
        live,
        claimed: &[],
        symlinked: false,
        slot_taken: false,
    });
    (session, got)
}

fn branch(name: Option<&str>) -> TaskBranch {
    TaskBranch {
        task: TaskId::new(),
        branch: name.map(Into::into),
    }
}

#[test]
fn the_slot_is_the_ids_last_eight_hex_under_the_project() {
    let id = SessionId::parse("0192f3a4-0000-7000-8000-00000a0b0c0d").unwrap();
    let at = slot(Path::new(PROJECT), id);
    assert_eq!(
        at,
        Path::new("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d")
    );
    let (a, b) = (SessionId::new(), SessionId::new());
    let (pa, pb) = (slot(Path::new("/p"), a), slot(Path::new("/p"), b));
    assert_ne!(pa, pb, "ids of one minute differ in the tail");
}

#[test]
fn no_task_gets_its_own_branch_at_the_main_checkouts_head() {
    let (s, got) = planned(None, &[]);
    let want = Plan::SessionBranch {
        path: slot(Path::new(PROJECT), s),
        name: session_branch(s),
        at: HEAD.into(),
        base: Some("main".into()),
    };
    assert_eq!(got.plan, Ok(want));
    assert!(got.vanished.is_empty());
}

#[test]
fn a_task_without_a_branch_gets_a_new_one() {
    let t = branch(None);
    let (s, got) = planned(Some(&t), &[]);
    let path = slot(Path::new(PROJECT), s);
    assert_eq!(got.plan, Ok(Plan::NewTaskBranch { path }));
}

#[test]
fn a_free_task_branch_is_checked_out_in_the_worktree() {
    let t = branch(Some("ENG-1-widget"));
    let (s, got) = planned(Some(&t), &[]);
    let want = Plan::Existing {
        path: slot(Path::new(PROJECT), s),
        branch: "ENG-1-widget".into(),
    };
    assert_eq!(got.plan, Ok(want));
}

#[test]
fn a_task_branch_in_the_main_checkout_refuses_and_says_what_to_do() {
    let listed: Vec<Worktree> = fixture()
        .into_iter()
        .map(|mut w| {
            if w.path == Path::new(PROJECT) {
                w.branch = Some("ENG-1-widget".into());
            }
            w
        })
        .collect();
    let t = branch(Some("ENG-1-widget"));
    let head = on("ENG-1-widget");
    let got = plan(&Facts {
        project: Path::new(PROJECT),
        session: SessionId::new(),
        head: &head,
        default_branch: "main",
        task: Some(&t),
        listed: &listed,
        stored: &[],
        live: &[],
        claimed: &[],
        symlinked: false,
        slot_taken: false,
    });
    let why = got.plan.unwrap_err();
    assert!(matches!(&why, Refusal::CheckedOut { main: true, .. }));
    let text = why.to_string();
    assert!(
        text.contains("ENG-1-widget") && text.contains("current checkout"),
        "{text}"
    );
}

#[test]
fn a_task_branch_in_another_worktree_names_where() {
    let t = branch(Some("feat"));
    let (_, got) = planned(Some(&t), &[]);
    let why = got.plan.unwrap_err();
    assert!(matches!(&why, Refusal::CheckedOut { main: false, .. }));
    assert!(why.to_string().contains("1a2b3c4d"), "{why}");
}

#[test]
fn a_task_on_the_default_branch_is_detached_at_its_tip() {
    let t = branch(Some("main"));
    let (s, got) = planned(Some(&t), &[]);
    let want = Plan::Detached {
        path: slot(Path::new(PROJECT), s),
        at: "main".into(),
        base: Some("main".into()),
    };
    assert_eq!(got.plan, Ok(want));
}

#[test]
fn a_listed_worktree_of_the_same_task_is_reused() {
    let t = branch(Some("feat"));
    let mine = stored(
        Some(t.task),
        "/srv/acme/widget/.monochrome-worktrees/1a2b3c4d",
    );
    let other = stored(
        Some(TaskId::new()),
        "/srv/acme/widget/.monochrome-worktrees/5e6f7a8b",
    );
    let (_, got) = planned(Some(&t), &[other, mine.clone()]);
    let want = Plan::Reuse {
        session: mine.session,
        path: mine.path,
        branch: Some("feat".into()),
    };
    assert_eq!(got.plan, Ok(want));
    assert!(got.vanished.is_empty());
}

#[test]
fn a_worktree_whose_owner_still_runs_is_refused_never_shared() {
    let t = branch(Some("feat"));
    let mine = stored(
        Some(t.task),
        "/srv/acme/widget/.monochrome-worktrees/1a2b3c4d",
    );
    let (_, got) = planned_live(Some(&t), std::slice::from_ref(&mine), &[mine.session]);
    let why = got.plan.unwrap_err();
    assert!(matches!(&why, Refusal::Busy { session, .. } if *session == mine.session));
    let text = why.to_string();
    assert!(
        text.contains("still runs") && text.contains("current checkout"),
        "{text}"
    );
    assert!(why.offers_current());
    let (_, ended) = planned_live(Some(&t), std::slice::from_ref(&mine), &[]);
    assert!(
        matches!(ended.plan, Ok(Plan::Reuse { .. })),
        "ended owner: reused"
    );
}

#[test]
fn a_symlinked_dir_or_a_foreign_row_is_never_reused() {
    let listed = fixture();
    let head = on("main");
    let t = branch(Some("feat"));
    let mine = stored(
        Some(t.task),
        "/srv/acme/widget/.monochrome-worktrees/1a2b3c4d",
    );
    let facts = Facts {
        project: Path::new(PROJECT),
        session: SessionId::new(),
        head: &head,
        default_branch: "main",
        task: Some(&t),
        listed: &listed,
        stored: std::slice::from_ref(&mine),
        live: &[],
        claimed: &[],
        symlinked: true,
        slot_taken: false,
    };
    assert!(matches!(plan(&facts).plan, Err(Refusal::Symlinked(_))));
    let foreign = stored(Some(t.task), "/srv/acme/widget");
    let other = Facts {
        symlinked: false,
        stored: std::slice::from_ref(&foreign),
        ..facts
    };
    let why = plan(&other).plan.unwrap_err();
    assert!(
        matches!(why, Refusal::CheckedOut { .. }),
        "planned anew: {why}"
    );
    assert!(!Refusal::Failed("x".into()).offers_current());
}

#[test]
fn a_vanished_or_prunable_row_is_pruned_and_planned_anew() {
    let t = branch(None);
    let gone = stored(
        Some(t.task),
        "/srv/acme/widget/.monochrome-worktrees/ffff0000",
    );
    let prunable = stored(
        Some(t.task),
        "/srv/acme/widget/.monochrome-worktrees/a1b2c3d4",
    );
    let (s, got) = planned(Some(&t), &[gone.clone(), prunable.clone()]);
    assert_eq!(got.vanished, [gone.session, prunable.session]);
    let path = slot(Path::new(PROJECT), s);
    assert_eq!(got.plan, Ok(Plan::NewTaskBranch { path }));
}

#[test]
fn a_symlinked_dir_or_an_unknown_path_in_the_way_refuses() {
    let listed = fixture();
    let head = on("main");
    let base = Facts {
        project: Path::new(PROJECT),
        session: SessionId::new(),
        head: &head,
        default_branch: "main",
        task: None,
        listed: &listed,
        stored: &[],
        live: &[],
        claimed: &[],
        symlinked: true,
        slot_taken: false,
    };
    let why = plan(&base).plan.unwrap_err();
    assert!(matches!(why, Refusal::Symlinked(_)));
    assert!(why.to_string().contains("symbolic link"), "{why}");
    let taken = Facts {
        symlinked: false,
        slot_taken: true,
        ..base
    };
    let why = plan(&taken).plan.unwrap_err();
    assert!(matches!(why, Refusal::InTheWay(_)));
    assert!(
        why.to_string().contains("not a worktree git knows"),
        "{why}"
    );
}

#[test]
fn a_worktree_being_removed_is_busy_like_a_live_one() {
    let t = branch(Some("ENG-1-widget"));
    let row = stored(
        Some(t.task),
        "/srv/acme/widget/.monochrome-worktrees/1a2b3c4d",
    );
    let listed = fixture();
    let head = on("main");
    let claimed = [row.path.clone()];
    let got = plan(&Facts {
        project: Path::new(PROJECT),
        session: SessionId::new(),
        head: &head,
        default_branch: "main",
        task: Some(&t),
        listed: &listed,
        stored: std::slice::from_ref(&row),
        live: &[],
        claimed: &claimed,
        symlinked: false,
        slot_taken: false,
    });
    assert!(matches!(got.plan, Err(Refusal::Busy { .. })), "{got:?}");
}

struct Env {
    _home: tempfile::TempDir,
    dir: tempfile::TempDir,
    git: Git,
    store: Store,
    claims: Claims,
    repo: Repo,
}

struct Plain<'a> {
    store: &'a Store,
    claims: &'a Claims,
}

impl Access for Plain<'_> {
    fn with<T>(&self, f: impl FnOnce(&Store) -> T) -> Option<T> {
        Some(f(self.store))
    }

    fn claim(&self, path: &Path) -> bool {
        self.claims.claim(path)
    }

    fn release(&self, path: &Path) {
        self.claims.release(path);
    }

    fn claims(&self) -> Vec<PathBuf> {
        self.claims.all()
    }
}

impl Env {
    fn access(&self) -> Plain<'_> {
        Plain {
            store: &self.store,
            claims: &self.claims,
        }
    }

    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let mut git = Git::locate()
            .unwrap()
            .with_env("HOME", home.path())
            .with_env("GIT_CONFIG_NOSYSTEM", "1")
            .with_env("GIT_CONFIG_GLOBAL", "/dev/null");
        for (k, v) in [
            ("GIT_AUTHOR_NAME", "Acme Dev"),
            ("GIT_AUTHOR_EMAIL", "dev@example.com"),
            ("GIT_COMMITTER_NAME", "Acme Dev"),
            ("GIT_COMMITTER_EMAIL", "dev@example.com"),
        ] {
            git = git.with_env(k, v);
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let store = Store::open_in_memory().unwrap();
        let repo = Repo {
            id: RepoId::new(),
            path: root,
            name: "acme".into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: RepoMeta::default(),
        };
        repos::insert(store.conn(), &repo).unwrap();
        let e = Env {
            _home: home,
            dir,
            git,
            store,
            claims: Claims::default(),
            repo,
        };
        e.sh(&["init", "-q", "-b", "main"]);
        std::fs::write(e.root().join("a"), "base\n").unwrap();
        e.sh(&["add", "-A"]);
        e.sh(&["commit", "-q", "-m", "base"]);
        e
    }

    fn root(&self) -> PathBuf {
        self.repo.path.clone()
    }

    fn sh(&self, argv: &[&str]) -> String {
        let out = self
            .git
            .raw(self.dir.path(), argv, Duration::from_secs(30))
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn task(&self) -> Task {
        let t = Task {
            id: TaskId::new(),
            parent: None,
            source: TaskSource::Linear {
                identifier: "ENG-1".into(),
                url: "https://example.com/ENG-1".into(),
            },
            title: "Fix the widget".into(),
            purpose: String::new(),
            stage: Stage::Doing,
            tags: vec![],
            blocked_by: vec![],
        };
        tasks::insert(self.store.conn(), &t).unwrap();
        t
    }

    fn session(&self, ws: Option<WorkstreamId>) -> SessionId {
        let s = Session {
            id: SessionId::new(),
            workstream: ws,
            harness: "fake".into(),
            model: String::new(),
            started_at: time::OffsetDateTime::now_utc(),
            ended_at: None,
            transcript_path: "/data/t.jsonl".into(),
        };
        sessions::insert(self.store.conn(), &s).unwrap();
        let o = sessions::Origin {
            repo: self.repo.id,
            branch: None,
            title: "t".into(),
            profile: None,
        };
        sessions::set_origin(self.store.conn(), s.id, &o).unwrap();
        s.id
    }

    fn prepare(&self, session: SessionId, task: Option<&Task>) -> Result<Prepared, Refusal> {
        let ws = task.and_then(|t| {
            workstreams::for_task(self.store.conn(), t.id)
                .unwrap()
                .into_iter()
                .next()
        });
        let head = on("main");
        let req = Request {
            repo: &self.repo,
            session,
            head: &head,
            task,
            workstream: ws.as_ref(),
            live: &[],
            main_busy: None,
            now: time::OffsetDateTime::now_utc(),
        };
        let (r, steps) = prepare(&self.git, &self.access(), &req);
        assert!(!steps.is_empty(), "every start leaves a step");
        r
    }

    fn owned<'a>(&'a self, session: SessionId, path: &'a Path) -> Owned<'a> {
        Owned {
            repo: self.repo.id,
            project: &self.repo.path,
            session,
            path,
            default_branch: "main",
        }
    }

    fn exclude(&self) -> String {
        std::fs::read_to_string(self.root().join(".git/info/exclude")).unwrap_or_default()
    }
}

#[test]
fn a_start_without_a_task_gets_its_branch_hidden_from_status() {
    let e = Env::new();
    let id = e.session(None);
    let p = e.prepare(id, None).unwrap();
    assert_eq!(p.path, slot(&e.root(), id));
    assert!(p.path.join("a").is_file(), "a real checkout");
    let name = session_branch(id);
    assert!(
        name.starts_with(SESSION_BRANCH) && name.len() == 11,
        "{name}"
    );
    assert_eq!(
        (p.branch.as_deref(), p.base.as_deref()),
        (Some(name.as_str()), Some("main"))
    );
    let main_tip = e.sh(&["rev-parse", "main"]);
    assert_eq!(e.sh(&["rev-parse", &name]), main_tip, "starts at main");
    assert_eq!(e.sh(&["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    let open = sessions::open_worktrees(e.store.conn(), e.repo.id).unwrap();
    assert_eq!(open[0].branch.as_deref(), Some(name.as_str()), "on the row");
    let listed = worktree::list(&e.git, &e.root()).unwrap();
    let mine = listed.iter().find(|w| w.path == p.path).unwrap();
    assert_eq!(mine.branch.as_deref(), Some(name.as_str()));
    assert!(e.exclude().lines().any(|l| l == worktree::EXCLUDE_LINE));
    let status = e.sh(&["status", "--porcelain", "--untracked-files=all"]);
    assert_eq!(status, "", "the worktrees dir is not untracked noise");
}

#[test]
fn a_task_start_makes_its_branch_and_a_second_start_reuses_it() {
    let e = Env::new();
    let t = e.task();
    let first = e.session(None);
    let p = e.prepare(first, Some(&t)).unwrap();
    let w = p.workstream.clone().expect("a workstream was made");
    assert_eq!(p.branch.as_deref(), Some(w.branch.as_str()));
    assert_eq!(e.sh(&["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    let ws = workstreams::get(e.store.conn(), w.id).unwrap();
    assert!(ws.is_some());
    let second = e.session(Some(w.id));
    let again = e.prepare(second, Some(&t)).unwrap();
    assert_eq!((again.path.clone(), again.reused), (p.path, Some(first)));
    let open = sessions::open_worktrees(e.store.conn(), e.repo.id).unwrap();
    let ids: Vec<SessionId> = open.iter().map(|o| o.session).collect();
    assert_eq!(ids, [second], "handed over to the newer session");
    let (r, _) = retire(&e.git, &e.access(), &e.owned(first, &again.path));
    assert_eq!(r, Ok(Retired::Kept(Kept::NotOurs)), "the old tab leaves it");
    assert!(again.path.exists());
}

#[test]
fn a_vanished_worktree_is_marked_pruned_and_made_anew() {
    let e = Env::new();
    let t = e.task();
    let first = e.session(None);
    let p = e.prepare(first, Some(&t)).unwrap();
    std::fs::remove_dir_all(&p.path).unwrap();
    let w = p.workstream.unwrap();
    let second = e.session(Some(w.id));
    let again = e.prepare(second, Some(&t)).unwrap();
    assert_eq!(again.reused, None);
    assert_eq!(again.branch.as_deref(), Some(w.branch.as_str()));
    let open = sessions::open_worktrees(e.store.conn(), e.repo.id).unwrap();
    let ids: Vec<SessionId> = open.iter().map(|o| o.session).collect();
    assert_eq!(ids, [second], "the vanished row is marked removed");
}

#[test]
fn a_vanished_row_forgets_only_its_own_entry_never_a_foreign_one() {
    let e = Env::new();
    let t = e.task();
    let first = e.session(None);
    let p = e.prepare(first, Some(&t)).unwrap();
    let foreign = e.root().join("elsewhere");
    e.sh(&[
        "worktree",
        "add",
        "-q",
        "--detach",
        foreign.to_str().unwrap(),
    ]);
    std::fs::remove_dir_all(&foreign).unwrap();
    std::fs::remove_dir_all(&p.path).unwrap();
    let w = p.workstream.unwrap();
    let second = e.session(Some(w.id));
    e.prepare(second, Some(&t)).unwrap();
    let listed = worktree::list(&e.git, &e.root()).unwrap();
    let foreign_entry = listed.iter().find(|l| l.path == foreign);
    assert!(
        foreign_entry.is_some_and(|l| l.prunable.is_some()),
        "{listed:?}"
    );
    assert!(
        !listed.iter().any(|l| l.path == p.path),
        "ours was forgotten"
    );
}

#[test]
fn refusals_name_their_cause() {
    let e = Env::new();
    let elsewhere = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), e.root().join(worktree::DIR)).unwrap();
    let why = e.prepare(e.session(None), None).unwrap_err();
    assert!(why.to_string().contains("symbolic link"), "{why}");
    assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    std::fs::remove_file(e.root().join(worktree::DIR)).unwrap();
    let id = e.session(None);
    std::fs::create_dir_all(slot(&e.root(), id)).unwrap();
    let why = e.prepare(id, None).unwrap_err();
    assert!(
        why.to_string().contains("not a worktree git knows"),
        "{why}"
    );
    let bogus = Git::new("/nonexistent/git".into());
    let head = on("main");
    let req = Request {
        repo: &e.repo,
        session: e.session(None),
        head: &head,
        task: None,
        workstream: None,
        live: &[],
        main_busy: None,
        now: time::OffsetDateTime::now_utc(),
    };
    let (r, steps) = prepare(&bogus, &e.access(), &req);
    let why = r.unwrap_err().to_string();
    assert!(why.contains("cannot run git"), "{why}");
    assert!(steps.last().unwrap().outcome.starts_with("refused"));
}

#[test]
fn a_slow_git_refuses_with_a_timeout() {
    let e = Env::new();
    let bin = tempfile::tempdir().unwrap();
    let slow = bin.path().join("git");
    std::fs::write(&slow, "#!/bin/sh\nsleep 5\n").unwrap();
    std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
    let git = Git::new(slow).with_timeout_cap(Duration::from_millis(100));
    let head = on("main");
    let req = Request {
        repo: &e.repo,
        session: e.session(None),
        head: &head,
        task: None,
        workstream: None,
        live: &[],
        main_busy: None,
        now: time::OffsetDateTime::now_utc(),
    };
    let why = busy_retry(|| prepare(&git, &e.access(), &req).0.unwrap_err().to_string());
    assert!(why.contains("timed out"), "{why}");
}

fn busy_retry(spawn: impl Fn() -> String) -> String {
    let mut out = spawn();
    for _ in 0..5 {
        if !out.contains("Text file busy") {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        out = spawn();
    }
    out
}

#[test]
fn close_removes_a_merged_clean_worktree_and_keeps_a_dirty_one() {
    let e = Env::new();
    let (a, b) = (e.session(None), e.session(None));
    let pa = e.prepare(a, None).unwrap().path;
    let pb = e.prepare(b, None).unwrap().path;
    std::fs::write(pb.join("new"), "x\n").unwrap();
    let (r, steps) = retire(&e.git, &e.access(), &e.owned(a, &pa));
    assert_eq!(r, Ok(Retired::Removed));
    assert!(!pa.exists() && steps.iter().any(|s| s.outcome == "removed"));
    let gone = e.sh(&["branch", "--list", &session_branch(a)]);
    assert_eq!(gone, "", "the untouched session branch is deleted");
    assert!(steps.iter().any(|s| s.outcome == UNUSED_DELETED));
    let (r, _) = retire(&e.git, &e.access(), &e.owned(b, &pb));
    let kept = Retired::Kept(Kept::Dirty(1));
    assert_eq!(r, Ok(kept));
    assert_eq!(Kept::Dirty(3).to_string(), "3 files changed");
    assert!(pb.join("new").exists());
    let open = sessions::open_worktrees(e.store.conn(), e.repo.id).unwrap();
    assert_eq!(open.len(), 1, "only the removed one is marked");
}

#[test]
fn a_picked_worktree_stays_until_its_sync_is_recorded_then_retires() {
    let e = Env::new();
    let t = e.task();
    let a = e.session(None);
    let pa = e.prepare(a, Some(&t)).unwrap().path;
    std::fs::write(pa.join("b"), "work\n").unwrap();
    let wt = Git::clone(&e.git);
    for argv in [&["add", "-A"][..], &["commit", "-q", "-m", "work"]] {
        wt.raw(&pa, argv, Duration::from_secs(30)).unwrap();
    }
    let out = wt.raw(&pa, &["rev-parse", "HEAD"], Duration::from_secs(30));
    let tip = String::from_utf8(out.unwrap().stdout)
        .unwrap()
        .trim()
        .to_owned();
    e.sh(&["commit", "-q", "--allow-empty", "-m", "main moved"]);
    e.sh(&["cherry-pick", &tip]);
    let (r, _) = retire(&e.git, &e.access(), &e.owned(a, &pa));
    assert!(
        matches!(r, Ok(Retired::Kept(Kept::Unmerged { .. }))),
        "{r:?}"
    );
    let head = e.sh(&["rev-parse", "HEAD"]);
    let now = time::OffsetDateTime::now_utc();
    sessions::set_synced(e.store.conn(), a, &head, &head, now).unwrap();
    let (r, _) = retire(&e.git, &e.access(), &e.owned(a, &pa));
    assert!(
        matches!(r, Ok(Retired::Kept(Kept::Unmerged { .. }))),
        "another tip"
    );
    sessions::set_synced(e.store.conn(), a, &tip, &head, now).unwrap();
    std::fs::write(pa.join("c"), "late\n").unwrap();
    let (r, _) = retire(&e.git, &e.access(), &e.owned(a, &pa));
    assert_eq!(r, Ok(Retired::Kept(Kept::Dirty(1))), "a dirty one stays");
    std::fs::remove_file(pa.join("c")).unwrap();
    let (r, _) = retire(&e.git, &e.access(), &e.owned(a, &pa));
    assert_eq!(r, Ok(Retired::Removed));
    assert!(!pa.exists());
}

#[test]
fn close_keeps_unmerged_and_unreachable_work() {
    let e = Env::new();
    let t = e.task();
    let a = e.session(None);
    let pa = e.prepare(a, Some(&t)).unwrap().path;
    std::fs::write(pa.join("b"), "work\n").unwrap();
    let wt = Git::clone(&e.git);
    for argv in [&["add", "-A"][..], &["commit", "-q", "-m", "work"]] {
        wt.raw(&pa, argv, Duration::from_secs(30)).unwrap();
    }
    let (r, _) = retire(&e.git, &e.access(), &e.owned(a, &pa));
    let Ok(Retired::Kept(k @ Kept::Unmerged { .. })) = r else {
        panic!("{r:?}")
    };
    assert!(k.to_string().contains("not merged into main"), "{k}");
    assert!(!k.loses_work(), "the branch keeps the commits");
    let b = e.session(None);
    let pb = e.prepare(b, None).unwrap().path;
    let argv = ["commit", "-q", "--allow-empty", "-m", "own"];
    wt.raw(&pb, &argv, Duration::from_secs(30)).unwrap();
    let (r, _) = retire(&e.git, &e.access(), &e.owned(b, &pb));
    let Ok(Retired::Kept(Kept::Unmerged { branch, .. })) = r else {
        panic!("{r:?}")
    };
    assert_eq!(branch, session_branch(b), "kept on the session's branch");
    let on_main = e.task();
    let w = Workstream {
        id: WorkstreamId::new(),
        task: on_main.id,
        repo: e.repo.id,
        branch: "main".into(),
        merge_request: None,
        stage: Stage::Doing,
    };
    workstreams::insert(e.store.conn(), &w).unwrap();
    let c = e.session(Some(w.id));
    let pc = e.prepare(c, Some(&on_main)).unwrap().path;
    let argv = ["commit", "-q", "--allow-empty", "-m", "loose"];
    wt.raw(&pc, &argv, Duration::from_secs(30)).unwrap();
    let (r, _) = retire(&e.git, &e.access(), &e.owned(c, &pc));
    assert_eq!(r, Ok(Retired::Kept(Kept::Unreachable)));
}

#[test]
fn drop_asks_once_for_lost_work_and_never_touches_locked_or_foreign() {
    let e = Env::new();
    let a = e.session(None);
    let pa = e.prepare(a, None).unwrap().path;
    std::fs::write(pa.join("new"), "x\n").unwrap();
    let (r, _) = drop_worktree(&e.git, &e.access(), &e.owned(a, &pa), None);
    assert_eq!(r, Ok(Retired::Kept(Kept::Dirty(1))), "asks first");
    std::fs::write(pa.join("more"), "y\n").unwrap();
    let shown = Kept::Dirty(1);
    let (r, _) = drop_worktree(&e.git, &e.access(), &e.owned(a, &pa), Some(&shown));
    assert_eq!(
        r,
        Ok(Retired::Kept(Kept::Dirty(2))),
        "changed since: asks again"
    );
    assert!(pa.join("more").exists());
    let shown = Kept::Dirty(2);
    let (r, steps) = drop_worktree(&e.git, &e.access(), &e.owned(a, &pa), Some(&shown));
    assert_eq!(r, Ok(Retired::Removed));
    assert!(steps.iter().any(|s| s.argv.contains(&"--force".to_owned())));
    assert!(!pa.exists());
    let b = e.session(None);
    let pb = e.prepare(b, None).unwrap().path;
    e.sh(&["worktree", "lock", "--reason", "kept", pb.to_str().unwrap()]);
    let locked = Kept::Locked("kept".into());
    let (r, _) = drop_worktree(&e.git, &e.access(), &e.owned(b, &pb), Some(&locked));
    assert_eq!(r, Ok(Retired::Kept(locked)));
    let t = e.task();
    let c = e.session(None);
    let pc = e.prepare(c, Some(&t)).unwrap().path;
    let argv = ["commit", "-q", "--allow-empty", "-m", "on the branch"];
    e.git.raw(&pc, &argv, Duration::from_secs(30)).unwrap();
    let (r, _) = drop_worktree(&e.git, &e.access(), &e.owned(c, &pc), None);
    assert_eq!(r, Ok(Retired::Removed), "unmerged but kept on its branch");
    let root = e.root();
    let (r, _) = drop_worktree(
        &e.git,
        &e.access(),
        &e.owned(b, &root),
        Some(&Kept::NotOurs),
    );
    assert_eq!(r, Ok(Retired::Kept(Kept::NotOurs)), "the main checkout");
    assert!(root.join("a").exists());
}

#[test]
fn every_step_is_one_command_event_of_the_session() {
    let e = Env::new();
    let dir = tempfile::tempdir().unwrap();
    let archive = Arc::new(AuditStore::open(&dir.path().join("audit.db"), None).unwrap());
    let gate = Gatekeeper::new(Some(archive.clone()));
    let id = e.session(None);
    let head = on("main");
    let req = Request {
        repo: &e.repo,
        session: id,
        head: &head,
        task: None,
        workstream: None,
        live: &[],
        main_busy: None,
        now: time::OffsetDateTime::now_utc(),
    };
    let (r, steps) = prepare(&e.git, &e.access(), &req);
    let path = r.unwrap().path;
    let (_, more) = retire(&e.git, &e.access(), &e.owned(id, &path));
    audit(&gate, id, &steps);
    audit(&gate, id, &more);
    archive.flush().unwrap();
    let only = crate::audit::Filters {
        session: Some(id.0.to_string()),
        ..crate::audit::Filters::default()
    };
    let hits = archive.search("", &only).unwrap();
    assert_eq!(hits.len(), 3, "the add, the remove, the branch");
    assert!(
        hits.iter()
            .all(|h| h.kind == "command" && h.outcome == "exit:0")
    );
    assert!(
        hits.iter().any(|h| h.subject.contains(&session_branch(id))),
        "{hits:?}"
    );
    let in_slot =
        |h: &&crate::audit::Hit| h.cwd.as_deref().is_some_and(|c| c.contains(worktree::DIR));
    assert_eq!(hits.iter().filter(in_slot).count(), 2, "add and remove");
}

struct Shared {
    store: std::sync::Mutex<Store>,
    claims: Claims,
}

impl Shared {
    fn new(store: Store) -> Self {
        Self {
            store: std::sync::Mutex::new(store),
            claims: Claims::default(),
        }
    }
}

impl Access for Shared {
    fn with<T>(&self, f: impl FnOnce(&Store) -> T) -> Option<T> {
        let guard = self
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Some(f(&guard))
    }

    fn claim(&self, path: &Path) -> bool {
        self.claims.claim(path)
    }

    fn release(&self, path: &Path) {
        self.claims.release(path);
    }

    fn claims(&self) -> Vec<PathBuf> {
        self.claims.all()
    }
}

const SLEEP: u64 = 1;

fn pausing_git(e: &Env, flag: &Path) -> Git {
    let script = flag.with_file_name("git");
    let real = e.git.binary.display();
    let body = format!(
        "#!/bin/sh\n[ \"$1\" = worktree ] && [ -e '{0}' ] && {{ : > '{0}.on'; sleep {SLEEP}; }}\nexec '{real}' \"$@\"\n",
        flag.display()
    );
    std::fs::write(&script, body).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut git = e.git.clone();
    git.binary = script;
    git
}

fn flag_of(e: &Env) -> PathBuf {
    let dir = e.dir.path().join(".git").join("pausing");
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("slow")
}

fn slow_down(flag: &Path) {
    std::fs::write(flag, "").unwrap();
}

fn wait_asleep(flag: &Path) {
    let on = flag.with_extension("on");
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while !on.exists() && std::time::Instant::now() < until {
        std::thread::yield_now();
    }
    assert!(on.exists(), "git never started to sleep");
}

fn wake(flag: &Path) {
    std::fs::remove_file(flag).unwrap();
    std::fs::remove_file(flag.with_extension("on")).unwrap();
}

fn store_wait<R: Send>(shared: &Shared, flag: &Path, job: impl FnOnce() -> R + Send) -> Duration {
    slow_down(flag);
    std::thread::scope(|s| {
        let h = s.spawn(job);
        wait_asleep(flag);
        let t = std::time::Instant::now();
        shared.with(|_| ()).unwrap();
        let waited = t.elapsed();
        assert!(!h.is_finished(), "the job ended before the probe ran");
        wake(flag);
        h.join().unwrap();
        waited
    })
}

#[test]
fn the_store_is_free_while_git_adds_lists_and_removes() {
    let mut e = Env::new();
    let flag = flag_of(&e);
    let (a, b) = (e.session(None), e.session(None));
    let pa = e.prepare(a, None).unwrap().path;
    let pb = e.prepare(b, None).unwrap().path;
    let git = pausing_git(&e, &flag);
    let store = std::mem::replace(&mut e.store, Store::open_in_memory().unwrap());
    let shared = Shared::new(store);
    let c = SessionId::new();
    let session = Session {
        id: c,
        workstream: None,
        harness: "fake".into(),
        model: String::new(),
        started_at: time::OffsetDateTime::now_utc(),
        ended_at: None,
        transcript_path: "/data/t.jsonl".into(),
    };
    shared
        .with(|s| sessions::insert(s.conn(), &session))
        .unwrap()
        .unwrap();
    let head = on("main");
    let req = Request {
        repo: &e.repo,
        session: c,
        head: &head,
        task: None,
        workstream: None,
        live: &[],
        main_busy: None,
        now: time::OffsetDateTime::now_utc(),
    };
    let limit = Duration::from_secs(SLEEP) / 2;
    let waited = store_wait(&shared, &flag, || prepare(&git, &shared, &req).0.unwrap());
    assert!(
        waited < limit,
        "a start made another store job wait {waited:?}"
    );
    let owned = e.owned(a, &pa);
    let waited = store_wait(&shared, &flag, || retire(&git, &shared, &owned).0);
    assert!(
        waited < limit,
        "a close made another store job wait {waited:?}"
    );
    std::fs::write(pb.join("new"), "x\n").unwrap();
    let owned = e.owned(b, &pb);
    let job = || drop_worktree(&git, &shared, &owned, None).0;
    let waited = store_wait(&shared, &flag, job);
    assert!(
        waited < limit,
        "a drop made another store job wait {waited:?}"
    );
}

struct Racing<F: Fn(&Store)> {
    store: Store,
    claims: Claims,
    calls: std::cell::Cell<u32>,
    change: F,
}

impl<F: Fn(&Store)> Access for Racing<F> {
    fn with<T>(&self, f: impl FnOnce(&Store) -> T) -> Option<T> {
        self.calls.set(self.calls.get() + 1);
        if self.calls.get() == 2 {
            (self.change)(&self.store);
        }
        Some(f(&self.store))
    }

    fn claim(&self, path: &Path) -> bool {
        self.claims.claim(path)
    }

    fn release(&self, path: &Path) {
        self.claims.release(path);
    }

    fn claims(&self) -> Vec<PathBuf> {
        self.claims.all()
    }
}

fn racing<F: Fn(&Store)>(store: Store, change: F) -> Racing<F> {
    Racing {
        store,
        claims: Claims::default(),
        calls: std::cell::Cell::new(0),
        change,
    }
}

#[test]
fn a_row_changed_between_the_sections_is_not_overwritten() {
    let mut e = Env::new();
    let (a, b) = (e.session(None), e.session(None));
    let pa = e.prepare(a, None).unwrap().path;
    let pb = e.prepare(b, None).unwrap().path;
    let store = std::mem::replace(&mut e.store, Store::open_in_memory().unwrap());
    let moved = e.root().join("elsewhere");
    let repoint = |s: &Store| {
        sessions::set_worktree(s.conn(), a, &moved, None).unwrap();
    };
    let access = racing(store, repoint);
    let (r, steps) = retire(&e.git, &access, &e.owned(a, &pa));
    let why = r.unwrap_err();
    assert!(why.contains("worktree is gone"), "{why}");
    assert!(why.contains("left as it was"), "{why}");
    assert!(steps.iter().any(|s| s.outcome == "removed"), "git ran");
    let open = sessions::open_worktrees(access.store.conn(), e.repo.id).unwrap();
    let row = open.iter().find(|w| w.session == a).unwrap();
    assert_eq!(row.path, moved, "the newer path stays");
    let gone = |s: &Store| {
        sessions::worktree_removed(s.conn(), b, time::OffsetDateTime::now_utc()).unwrap();
    };
    let access = racing(access.store, gone);
    let (r, _) = drop_worktree(&e.git, &access, &e.owned(b, &pb), None);
    assert!(r.unwrap_err().contains("left as it was"));
    assert!(access.claims().is_empty(), "claims end on every path");
}

#[test]
fn a_reuse_whose_old_row_changed_is_refused_with_a_notice() {
    let mut e = Env::new();
    let t = e.task();
    let first = e.session(None);
    let p = e.prepare(first, Some(&t)).unwrap();
    let w = p.workstream.unwrap();
    let second = e.session(Some(w.id));
    let store = std::mem::replace(&mut e.store, Store::open_in_memory().unwrap());
    let taken = |s: &Store| {
        let now = time::OffsetDateTime::now_utc();
        sessions::worktree_removed(s.conn(), first, now).unwrap();
    };
    let access = racing(store, taken);
    let ws = workstreams::get(access.store.conn(), w.id).unwrap();
    let head = on("main");
    let req = Request {
        repo: &e.repo,
        session: second,
        head: &head,
        task: Some(&t),
        workstream: ws.as_ref(),
        live: &[],
        main_busy: None,
        now: time::OffsetDateTime::now_utc(),
    };
    let (r, _) = prepare(&e.git, &access, &req);
    let why = r.unwrap_err().to_string();
    assert!(why.contains("row changed meanwhile"), "{why}");
    let open = sessions::open_worktrees(access.store.conn(), e.repo.id).unwrap();
    assert!(open.iter().all(|o| o.session != second), "no row written");
}

#[test]
fn a_start_refuses_to_reuse_a_worktree_a_close_is_removing() {
    let mut e = Env::new();
    let t = e.task();
    let first = e.session(None);
    let p = e.prepare(first, Some(&t)).unwrap();
    let w = p.workstream.clone().unwrap();
    let second = e.session(Some(w.id));
    let flag = flag_of(&e);
    let slow = pausing_git(&e, &flag);
    let store = std::mem::replace(&mut e.store, Store::open_in_memory().unwrap());
    let shared = Shared::new(store);
    let ws = shared
        .with(|s| workstreams::get(s.conn(), w.id))
        .unwrap()
        .unwrap();
    let head = on("main");
    let req = Request {
        repo: &e.repo,
        session: second,
        head: &head,
        task: Some(&t),
        workstream: ws.as_ref(),
        live: &[],
        main_busy: None,
        now: time::OffsetDateTime::now_utc(),
    };
    let owned = e.owned(first, &p.path);
    slow_down(&flag);
    let (closed, refused) = std::thread::scope(|s| {
        let close = s.spawn(|| retire(&slow, &shared, &owned).0);
        wait_asleep(&flag);
        let refused = prepare(&e.git, &shared, &req).0;
        wake(&flag);
        (close.join().unwrap(), refused)
    });
    assert_eq!(closed, Ok(Retired::Removed));
    let why = refused.unwrap_err();
    assert!(matches!(why, Refusal::Busy { .. }), "{why}");
    assert!(why.offers_current());
    assert!(shared.claims().is_empty(), "the claim ended");
}

struct Closing {
    store: Store,
    claims: Claims,
    left: std::cell::Cell<u32>,
}

impl Access for Closing {
    fn with<T>(&self, f: impl FnOnce(&Store) -> T) -> Option<T> {
        let left = self.left.get().checked_sub(1)?;
        self.left.set(left);
        Some(f(&self.store))
    }

    fn claim(&self, path: &Path) -> bool {
        self.claims.claim(path)
    }

    fn release(&self, path: &Path) {
        self.claims.release(path);
    }

    fn claims(&self) -> Vec<PathBuf> {
        self.claims.all()
    }
}

fn closing(e: &mut Env, left: u32) -> Closing {
    let store = std::mem::replace(&mut e.store, Store::open_in_memory().unwrap());
    Closing {
        store,
        claims: Claims::default(),
        left: std::cell::Cell::new(left),
    }
}

fn start_request<'a>(e: &'a Env, session: SessionId, head: &'a HeadState) -> Request<'a> {
    Request {
        repo: &e.repo,
        session,
        head,
        task: None,
        workstream: None,
        live: &[],
        main_busy: None,
        now: time::OffsetDateTime::now_utc(),
    }
}

#[test]
fn a_closed_store_refuses_a_start_before_and_after_git() {
    let mut e = Env::new();
    let head = on("main");
    let id = e.session(None);
    let none = closing(&mut e, 0);
    let (r, steps) = prepare(&e.git, &none, &start_request(&e, id, &head));
    assert!(r.unwrap_err().to_string().contains("store is not open"));
    assert!(steps.iter().all(|s| s.outcome.starts_with("refused")));
    let one = closing(&mut e, 1);
    let (r, steps) = prepare(&e.git, &one, &start_request(&e, id, &head));
    assert!(r.unwrap_err().to_string().contains("store is not open"));
    assert!(
        steps
            .iter()
            .any(|s| s.outcome == "added on a session branch"),
        "git ran"
    );
}

#[test]
fn a_closed_store_refuses_a_close_a_drop_and_a_settle() {
    let mut e = Env::new();
    let id = e.session(None);
    let path = e.prepare(id, None).unwrap().path;
    let none = closing(&mut e, 0);
    let o = e.owned(id, &path);
    let (r, steps) = retire(&e.git, &none, &o);
    assert_eq!(r, Err(NO_STORE.to_owned()));
    assert!(steps.is_empty());
    let (r, _) = drop_worktree(&e.git, &none, &o, None);
    assert_eq!(r, Err(NO_STORE.to_owned()));
    let row = stored(None, path.to_str().unwrap());
    assert_eq!(settle(&none, &o, &row), Err(NO_STORE.to_owned()));
}

#[test]
fn claiming_a_second_path_keeps_both_and_refuses_a_repeat() {
    let claims = Claims::default();
    assert!(claims.claim(Path::new("/p/a")));
    assert!(claims.claim(Path::new("/p/b")));
    assert!(!claims.claim(Path::new("/p/b")));
    claims.release(Path::new("/p/a"));
    assert_eq!(claims.all(), [PathBuf::from("/p/b")]);
}

#[test]
fn no_main_worktree_in_the_list_branches_at_head() {
    let head = on("main");
    let session = SessionId::new();
    let got = plan(&Facts {
        project: Path::new(PROJECT),
        session,
        head: &head,
        default_branch: "main",
        task: None,
        listed: &[],
        stored: &[],
        live: &[],
        claimed: &[],
        symlinked: false,
        slot_taken: false,
    });
    let path = slot(Path::new(PROJECT), session);
    let want = Plan::SessionBranch {
        path,
        name: session_branch(session),
        at: "HEAD".into(),
        base: Some("main".into()),
    };
    assert_eq!(got.plan, Ok(want));
}

#[test]
fn a_path_that_cannot_be_resolved_is_ours_only_by_its_spelling() {
    let project = Path::new("/nonexistent/acme");
    let inside = project.join(worktree::DIR).join("0a0b0c0d");
    assert!(ours(project, &inside));
    assert!(!ours(project, &project.join("other")));
}

#[test]
fn a_vanished_row_git_cannot_forget_says_so_in_its_step() {
    let e = Env::new();
    let id = e.session(None);
    let path = e.prepare(id, None).unwrap().path;
    std::fs::remove_dir_all(&path).unwrap();
    let listed = worktree::list(&e.git, &e.root()).unwrap();
    let row = stored(None, path.to_str().unwrap());
    let admin = e.root().join(".git/worktrees");
    std::fs::set_permissions(&admin, std::fs::Permissions::from_mode(0o555)).unwrap();
    let mut steps = Vec::new();
    forget(&e.git, &e.root(), &[row], &listed, &mut steps);
    std::fs::set_permissions(&admin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let step = steps.first().expect("one step");
    assert!(
        step.outcome.starts_with("vanished, not forgotten"),
        "{step:?}"
    );
    assert_eq!(step.exit, None);
}

#[test]
fn a_branch_held_by_a_missing_worktree_is_refused_by_git_with_its_place() {
    let e = Env::new();
    let t = e.task();
    let first = e.session(None);
    let p = e.prepare(first, Some(&t)).unwrap();
    let branch = p.branch.clone().unwrap();
    let (r, _) = retire(&e.git, &e.access(), &e.owned(first, &p.path));
    assert_eq!(r, Ok(Retired::Removed));
    let foreign = e.root().join("elsewhere");
    e.sh(&["worktree", "add", "-q", foreign.to_str().unwrap(), &branch]);
    std::fs::remove_dir_all(&foreign).unwrap();
    let why = e.prepare(e.session(None), Some(&t)).unwrap_err();
    match why {
        Refusal::CheckedOut { at, main, .. } => assert_eq!((at, main), (foreign, false)),
        other => panic!("{other}"),
    }
}

#[test]
fn a_new_branch_without_a_task_or_into_a_taken_path_is_refused() {
    let e = Env::new();
    let head = on("main");
    let mut steps = Vec::new();
    let read = Read {
        stored: vec![],
        memo: Memo::default(),
        new_branch: Some(Ok("eng-1-widget".to_owned())),
    };
    let req = start_request(&e, e.session(None), &head);
    let why = new_branch(
        &e.git,
        &req,
        &read,
        (e.root().join("x"), "main"),
        &mut steps,
    );
    assert!(why.err().unwrap().to_string().contains("no task"));
    let t = e.task();
    let req = Request {
        task: Some(&t),
        ..start_request(&e, e.session(None), &head)
    };
    let taken = e.root().join("taken");
    std::fs::create_dir_all(&taken).unwrap();
    std::fs::write(taken.join("f"), "x\n").unwrap();
    let why = new_branch(&e.git, &req, &read, (taken, "main"), &mut steps);
    assert!(why.is_err());
    let step = steps.last().unwrap();
    assert!(step.outcome.starts_with("failed"), "{step:?}");
}

#[test]
fn a_close_of_a_worktree_git_no_longer_lists_settles_its_row() {
    let e = Env::new();
    let id = e.session(None);
    let path = e.prepare(id, None).unwrap().path;
    std::fs::remove_dir_all(&path).unwrap();
    let (r, steps) = retire(&e.git, &e.access(), &e.owned(id, &path));
    assert_eq!(r, Ok(Retired::Kept(Kept::Gone)));
    assert!(steps[0].outcome.starts_with("kept"), "{steps:?}");
    let open = sessions::open_worktrees(e.store.conn(), e.repo.id).unwrap();
    assert!(open.is_empty(), "the row is marked removed");
}

#[test]
fn a_removal_git_refuses_is_reported_with_its_step() {
    let e = Env::new();
    let id = e.session(None);
    let path = e.prepare(id, None).unwrap().path;
    let row = stored(None, path.to_str().unwrap());
    e.sh(&["worktree", "lock", path.to_str().unwrap()]);
    let o = e.owned(id, &path);
    let mut steps = Vec::new();
    let r = remove(&e.git, &e.access(), (&o, &row), false, &mut steps);
    assert!(r.unwrap_err().starts_with("worktree not removed"));
    assert!(steps[0].outcome.starts_with("failed"), "{steps:?}");
    assert_eq!(steps[0].exit, None);
}

struct Origin {
    _dir: tempfile::TempDir,
    peer: PathBuf,
}

impl Origin {
    fn new(e: &Env) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bare = dir.path().join("origin.git");
        let peer = dir.path().join("peer");
        let bare_s = bare.to_str().unwrap();
        e.sh(&["init", "-q", "--bare", "-b", "main", bare_s]);
        e.sh(&["remote", "add", "origin", bare_s]);
        e.sh(&["push", "-q", "-u", "origin", "main"]);
        e.sh(&["clone", "-q", bare_s, peer.to_str().unwrap()]);
        Self { _dir: dir, peer }
    }

    fn push(&self, e: &Env, subject: &str) {
        let run = |argv: &[&str]| {
            e.git
                .raw(&self.peer, argv, Duration::from_secs(30))
                .unwrap()
        };
        std::fs::write(self.peer.join(subject), "x\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", subject]);
        run(&["push", "-q", "origin", "main"]);
    }
}

impl Env {
    fn subjects(&self, rev: &str) -> Vec<String> {
        let out = self.sh(&["log", "--format=%s", rev]);
        out.lines().map(str::to_owned).collect()
    }

    fn start(&self, task: &Task) -> (Prepared, Vec<Step>) {
        let head = on("main");
        let req = Request {
            repo: &self.repo,
            session: self.session(None),
            head: &head,
            task: Some(task),
            workstream: None,
            live: &[],
            main_busy: None,
            now: time::OffsetDateTime::now_utc(),
        };
        let (r, steps) = prepare(&self.git, &self.access(), &req);
        (r.unwrap(), steps)
    }
}

#[test]
fn a_main_behind_origin_is_fast_forwarded_and_the_branch_starts_at_its_tip() {
    let e = Env::new();
    let o = Origin::new(&e);
    o.push(&e, "upstream work");
    let (p, steps) = e.start(&e.task());
    assert_eq!(p.notice, None);
    assert_eq!(e.subjects("main"), ["upstream work", "base"], "main moved");
    let branch = p.branch.unwrap();
    assert_eq!(e.subjects(&branch), ["upstream work", "base"]);
    let merge = format!("branch.{branch}.merge");
    let tracked = e.git.raw(
        &e.root(),
        &["config", "--get", &merge],
        Duration::from_secs(5),
    );
    assert!(tracked.is_err(), "the task branch tracks nothing");
    let ran: Vec<String> = steps.iter().map(|s| s.argv.join(" ")).collect();
    assert!(
        ran.iter().any(|a| a == "fetch --no-tags origin main"),
        "{ran:?}"
    );
    assert!(
        ran.iter().any(|a| a.starts_with("merge --ff-only ")),
        "{ran:?}"
    );
}

#[test]
fn a_main_checked_out_nowhere_is_moved_by_a_fast_forward_fetch() {
    let e = Env::new();
    let o = Origin::new(&e);
    e.sh(&["switch", "-q", "-c", "side"]);
    o.push(&e, "upstream work");
    let (p, steps) = e.start(&e.task());
    assert_eq!(p.notice, None);
    assert_eq!(e.subjects("main"), ["upstream work", "base"]);
    let moved = "fetch --no-tags . refs/remotes/origin/main:refs/heads/main";
    assert!(
        steps
            .iter()
            .any(|s| s.argv.join(" ") == moved && s.exit == Some(0))
    );
    assert_eq!(e.subjects(&p.branch.unwrap())[0], "upstream work");
}

#[test]
fn a_diverged_main_is_left_and_the_branch_starts_at_the_remote_ref() {
    let e = Env::new();
    let o = Origin::new(&e);
    std::fs::write(e.root().join("local"), "l\n").unwrap();
    e.sh(&["add", "-A"]);
    e.sh(&["commit", "-q", "-m", "local only"]);
    o.push(&e, "upstream work");
    let (p, _) = e.start(&e.task());
    assert_eq!(
        p.notice.as_ref().map(|n| (n.text.as_str(), n.muted)),
        Some((
            "main has diverged from origin/main; branched from origin/main",
            true
        ))
    );
    assert_eq!(e.subjects("main"), ["local only", "base"], "main untouched");
    assert_eq!(e.subjects(&p.branch.unwrap()), ["upstream work", "base"]);
}

#[test]
fn a_dirty_main_checkout_is_not_merged_and_the_branch_starts_at_the_remote_ref() {
    let e = Env::new();
    let o = Origin::new(&e);
    o.push(&e, "upstream work");
    std::fs::write(e.root().join("a"), "edited\n").unwrap();
    let (p, steps) = e.start(&e.task());
    let notice = p.notice.clone().unwrap();
    assert!(!notice.muted, "a dirty checkout warns");
    let notice = notice.text;
    assert_eq!(
        notice,
        "main is behind origin/main and the main checkout has changes; branched from origin/main"
    );
    assert!(!steps.iter().any(|s| s.argv[0] == "merge"), "no merge ran");
    assert_eq!(e.subjects("main"), ["base"]);
    assert_eq!(
        std::fs::read_to_string(e.root().join("a")).unwrap(),
        "edited\n"
    );
    assert_eq!(e.subjects(&p.branch.unwrap()), ["upstream work", "base"]);
}

#[test]
fn an_unreachable_origin_or_none_starts_from_the_local_base_and_says_why() {
    let e = Env::new();
    let (p, _) = e.start(&e.task());
    assert_eq!(
        p.notice.as_ref().map(|n| (n.text.as_str(), n.muted)),
        Some((
            "no remote to refresh main from; branched from local main",
            true
        ))
    );
    let e = Env::new();
    let gone = e.root().join("no-such-origin.git");
    e.sh(&["remote", "add", "origin", gone.to_str().unwrap()]);
    let (p, steps) = e.start(&e.task());
    let notice = p.notice.unwrap().text;
    assert!(
        notice.starts_with("fetch of origin/main failed: "),
        "{notice}"
    );
    assert!(notice.ends_with("; branched from local main"), "{notice}");
    assert_eq!(e.subjects(&p.branch.unwrap()), ["base"]);
    let fetch = steps.iter().find(|s| s.argv[0] == "fetch").unwrap();
    assert_eq!(fetch.exit, None, "the failed fetch is an audited step");
}

#[test]
fn a_main_checked_out_in_another_worktree_is_left_and_named() {
    let e = Env::new();
    let o = Origin::new(&e);
    e.sh(&["switch", "-q", "-c", "side"]);
    let other = e.dir.path().join("elsewhere");
    e.sh(&["worktree", "add", "-q", other.to_str().unwrap(), "main"]);
    o.push(&e, "upstream work");
    let (p, _) = e.start(&e.task());
    let notice = p.notice.unwrap().text;
    assert!(
        notice.starts_with("main is behind origin/main, checked out in "),
        "{notice}"
    );
    assert!(
        notice.ends_with("elsewhere; branched from origin/main"),
        "{notice}"
    );
    assert_eq!(e.subjects("main"), ["base"]);
}

#[test]
fn a_reuse_restores_the_exclude_line_and_a_start_that_cannot_write_it_refuses() {
    let e = Env::new();
    let t = e.task();
    let first = e.session(None);
    let p = e.prepare(first, Some(&t)).unwrap();
    let exclude = e.root().join(".git/info/exclude");
    std::fs::write(&exclude, "").unwrap();
    let ws = p.workstream.unwrap();
    let again = e.prepare(e.session(Some(ws.id)), Some(&t)).unwrap();
    assert!(again.reused.is_some());
    assert!(
        e.exclude().lines().any(|l| l == worktree::EXCLUDE_LINE),
        "restored"
    );
    let e = Env::new();
    let blocked = e.root().join(".git/info/exclude");
    std::fs::remove_file(&blocked).unwrap();
    std::fs::create_dir(&blocked).unwrap();
    let why = e.prepare(e.session(None), None).unwrap_err().to_string();
    assert!(
        why.contains("cannot hide the worktrees dir from git"),
        "{why}"
    );
}

#[test]
fn the_base_memo_is_kept_per_project_and_a_bad_row_reads_empty() {
    let store = Store::open_in_memory().unwrap();
    let (a, b) = (RepoId::new(), RepoId::new());
    assert_eq!(load_memo(&store, a), Memo::default(), "nothing stored");
    let mut memo = Memo::default();
    memo.failed.insert("origin".into(), 7);
    memo.no_remote_noted = true;
    save_memo(&store, a, &memo);
    assert_eq!(load_memo(&store, a), memo);
    assert_eq!(load_memo(&store, b), Memo::default(), "per project");
    let scope = mono_core::settings::Scope::Repo(a).text();
    State::BaseRefreshMemo
        .write(store.conn(), &scope, "\"x\"")
        .unwrap();
    assert_eq!(load_memo(&store, a), Memo::default(), "an unreadable row");
}

#[test]
fn a_dropped_session_worktree_keeps_its_unmerged_branch() {
    let e = Env::new();
    let a = e.session(None);
    let pa = e.prepare(a, None).unwrap().path;
    let argv = ["commit", "-q", "--allow-empty", "-m", "own"];
    e.git.raw(&pa, &argv, Duration::from_secs(30)).unwrap();
    let (r, steps) = drop_worktree(&e.git, &e.access(), &e.owned(a, &pa), None);
    assert_eq!(r, Ok(Retired::Removed));
    let name = session_branch(a);
    assert_eq!(e.sh(&["branch", "--list", &name]), name);
    let kept = steps
        .iter()
        .find(|s| s.argv.first().map(String::as_str) == Some("update-ref"));
    let kept = kept.expect("one branch step");
    assert!(kept.outcome.starts_with("branch kept"), "{kept:?}");
    let c = e.session(None);
    let pc = e.prepare(c, None).unwrap().path;
    std::fs::write(pc.join("lost"), "x\n").unwrap();
    let shown = Kept::Dirty(1);
    let (r, _) = drop_worktree(&e.git, &e.access(), &e.owned(c, &pc), Some(&shown));
    assert_eq!(r, Ok(Retired::Removed));
    let name = session_branch(c);
    assert_eq!(e.sh(&["branch", "--list", &name]), name, "forced: kept");
    let b = e.session(None);
    let task = e.task();
    let pb = e.prepare(b, Some(&task)).unwrap().path;
    let (r, steps) = retire(&e.git, &e.access(), &e.owned(b, &pb));
    assert_eq!(r, Ok(Retired::Removed));
    let none = steps
        .iter()
        .any(|s| s.argv.first().map(String::as_str) == Some("update-ref"));
    assert!(!none, "a task branch is never touched");
}

#[test]
fn a_session_branch_git_refuses_falls_back_to_detached() {
    let e = Env::new();
    e.sh(&["branch", "mc"]);
    let id = e.session(None);
    let head = on("main");
    let (r, steps) = prepare(&e.git, &e.access(), &start_request(&e, id, &head));
    let p = r.unwrap();
    assert_eq!((p.branch, p.base.as_deref()), (None, Some("main")));
    assert!(p.path.join("a").is_file(), "a real checkout");
    let outcomes: Vec<&str> = steps.iter().map(|s| s.outcome.as_str()).collect();
    assert!(
        outcomes
            .iter()
            .any(|o| o.contains("blocked by a branch mc")),
        "{outcomes:?}"
    );
    assert!(outcomes.contains(&"added detached"), "{outcomes:?}");
}

#[test]
fn an_engineers_branch_of_the_same_name_is_never_deleted() {
    let e = Env::new();
    let id = e.session(None);
    let name = session_branch(id);
    e.sh(&["branch", &name]);
    let p = e.prepare(id, None).unwrap();
    assert_eq!(p.branch, None, "the name was taken: detached");
    let (r, steps) = retire(&e.git, &e.access(), &e.owned(id, &p.path));
    assert_eq!(r, Ok(Retired::Removed));
    assert_eq!(
        e.sh(&["branch", "--list", &name]),
        name,
        "the engineer's stays"
    );
    let touched = steps
        .iter()
        .any(|s| s.argv.first().map(String::as_str) == Some("update-ref"));
    assert!(!touched, "{steps:?}");
}

#[test]
fn a_failing_hook_reports_its_own_error_and_adds_once() {
    let e = Env::new();
    let hook = e.root().join(".git/hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\necho acme hook refused >&2\nexit 3\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let id = e.session(None);
    let head = on("main");
    let (r, steps) = busy_steps(|| prepare(&e.git, &e.access(), &start_request(&e, id, &head)));
    let why = r.unwrap_err().to_string();
    assert!(!why.contains("already exists"), "{why}");
    let adds = steps
        .iter()
        .filter(|s| s.argv.get(1).map(String::as_str) == Some("add"));
    assert_eq!(adds.count(), 2, "the add and its refusal: {steps:?}");
    assert!(
        !steps.iter().any(|s| s.outcome == "added detached"),
        "{steps:?}"
    );
}

fn busy_steps(
    start: impl Fn() -> (Result<Prepared, Refusal>, Vec<Step>),
) -> (Result<Prepared, Refusal>, Vec<Step>) {
    let mut out = start();
    for _ in 0..5 {
        let busy = out.1.iter().any(|s| s.outcome.contains("Text file busy"));
        if !busy {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        out = start();
    }
    out
}

#[test]
fn a_project_purge_refuses_lost_work_then_drops_every_worktree_and_row() {
    let e = Env::new();
    let data = tempfile::tempdir().unwrap();
    let (a, b, plain) = (e.session(None), e.session(None), e.session(None));
    let pa = e.prepare(a, None).unwrap().path;
    let pb = e.prepare(b, None).unwrap().path;
    std::fs::write(pb.join("draft"), "x\n").unwrap();
    let r = purge_repo(&e.git, &e.access(), &e.repo, data.path());
    let Err(why) = r else {
        panic!("purged over uncommitted work: {r:?}");
    };
    assert!(
        why.starts_with(PURGE_REFUSED) && why.contains("1 file changed"),
        "{why}"
    );
    assert!(
        pa.exists() && pb.exists(),
        "nothing is removed when one holds work"
    );
    assert_eq!(
        sessions::ids_of_repo(e.store.conn(), e.repo.id)
            .unwrap()
            .len(),
        3
    );
    std::fs::remove_file(pb.join("draft")).unwrap();
    assert_eq!(purge_repo(&e.git, &e.access(), &e.repo, data.path()), Ok(3));
    assert!(!pa.exists() && !pb.exists());
    for id in [a, b, plain] {
        assert!(sessions::get(e.store.conn(), id).unwrap().is_none());
    }
    assert!(e.root().join("a").exists(), "the main checkout stays");
}
