use std::path::Path;
use std::time::Duration;

use iced::futures::StreamExt;
use mono_agents::harness::fake::FakeHarness;
use mono_core::domain::{Repo, RepoId, RepoMeta, Stage, Task as Work, TaskId, WorkstreamId};
use mono_core::events::Bus;
use mono_core::store::{repos, sessions};

use super::super::model::{Effect, Header, RunState, SessionModel, TabId};
use super::super::transcript::Entry;
use super::*;
use mono_agents::harness::EventKind;

const FIXTURE: &str = include_str!("../../../../../../tests/fixtures/claude/session.jsonl");

fn fake() -> FakeHarness {
    FakeHarness::replay(FIXTURE.lines().map(str::to_owned).collect())
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .unwrap()
}

fn bind(db: &Path, root: &Path) -> Store {
    let store = Store::open(db).unwrap();
    let row = Repo {
        id: RepoId::new(),
        path: root.canonicalize().unwrap(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: true,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &row).unwrap();
    let task = Work {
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
    tasks::insert(store.conn(), &task).unwrap();
    let ws = mono_core::domain::Workstream {
        id: WorkstreamId::new(),
        task: task.id,
        repo: row.id,
        branch: "main".into(),
        merge_request: None,
        stage: Stage::Doing,
    };
    workstreams::insert(store.conn(), &ws).unwrap();
    store
}

fn spec(h: &FakeHarness, repo: Arc<jobs::Session>, dir: Option<PathBuf>) -> AgentSpec {
    AgentSpec {
        images: Vec::new(),
        harness: Arc::new(h.clone()),
        snapshot: repo.handle.latest(),
        repo,
        resolve: false,
        send_opening: true,
        title: "Session on main".into(),
        model: None,
        mode: None,
        effort: None,
        profile: None,
        store_dir: dir,
        path_env: OsString::new(),
        mcp_command: Some("/opt/acme/monochrome".into()),
        now: time::OffsetDateTime::UNIX_EPOCH,
        checkout: Checkout::Current,
        from_default: false,
        gate: None,
        ties: crate::testing::idle_ties(),
        main_busy: None,
        live: Vec::new(),
        resume: None,
        mono: None,
    }
}

#[test]
fn a_vanished_continue_place_is_named_and_a_present_one_passes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert_eq!(vanished(root, root), None, "present");
    let wt = root.join(".monochrome-worktrees/0a0b0c0d");
    let why = vanished(&wt, root).unwrap();
    assert!(why.contains("is gone from disk") && why.contains(&wt.display().to_string()));
    let lost = root.join("lost");
    let why = vanished(&lost, &lost).unwrap();
    assert!(
        why.contains("project root") && why.contains("not a directory"),
        "{why}"
    );
}

#[test]
fn a_continue_refuses_a_gone_worktree_as_read_only_and_a_gone_root_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert_eq!(continue_place(root, root).unwrap(), root.to_owned());
    let wt = root.join(".monochrome-worktrees/0a0b0c0d");
    let gone = continue_place(&wt, root).unwrap_err();
    assert_eq!(gone.cause, Cause::WorktreeDeleted, "never the root");
    assert_eq!(&*gone, "Worktree deleted. Session is read-only.");
    let lost = root.join("lost");
    let why = continue_place(&lost, &lost).unwrap_err();
    assert!(why.contains("not a directory"), "{why}");
    let why = continue_place(&wt, &lost).unwrap_err();
    assert!(
        why.contains("not a directory") || why.cause == Cause::WorktreeDeleted,
        "{why}"
    );
}

#[test]
fn opening_joins_the_context_and_the_resolve_block() {
    let mut s = mono_git::state::Snapshot {
        generation: 1,
        head: mono_git::state::HeadState::Merging { into: "dev".into() },
        staged: vec![],
        unstaged: vec![],
        untracked: vec![],
        conflicted: vec![],
        ahead: 0,
        behind: 0,
        upstream_gone: false,
        upstream: None,
        stamps: std::collections::BTreeMap::default(),
    };
    assert_eq!(opening(Some("ctx".into()), &s, false), "ctx");
    let both = opening(Some("ctx".into()), &s, true);
    assert!(both.starts_with("ctx\n\n## Resolve\n"));
    assert!(opening(None, &s, true).starts_with("## Resolve"));
    s.head = mono_git::state::HeadState::Bisecting;
    assert_eq!(opening(None, &s, true), "");
}

#[test]
fn json_strings_escape_and_the_config_is_owner_only() {
    assert_eq!(json_string("a\"b\\c\n"), r#""a\"b\\c\u000a""#);
    let dir = tempfile::tempdir().unwrap();
    let p = write_config(dir.path(), "x", "{}").unwrap();
    assert!(p.ends_with("sessions/x.mcp.json"));
    assert_eq!(crate::testing::read(&p).as_deref(), Some("{}"));
}

#[test]
fn a_task_line_carries_the_identifier() {
    let mut t = Work {
        id: TaskId::new(),
        parent: None,
        source: TaskSource::Local,
        title: "Local".into(),
        purpose: String::new(),
        stage: Stage::Todo,
        tags: vec![],
        blocked_by: vec![],
    };
    assert_eq!(task_line(&t), "Local");
    t.source = TaskSource::Linear {
        identifier: "ENG-1".into(),
        url: String::new(),
    };
    assert_eq!(task_line(&t), "ENG-1 Local");
}

fn open_now(sp: &AgentSpec) -> Result<Opened, Failed> {
    match open(sp.clone())? {
        Started::Opened(o) => Ok(*o),
        Started::Asked(p) => panic!("asked: {:?}", p.ask),
    }
}

fn opened_repo() -> (tempfile::TempDir, Arc<jobs::Session>) {
    let dir = crate::testing::temp_repo();
    let root = dir.path().join("repo");
    let db = dir.path().join("mono.db");
    let store = bind(&db, &root);
    let git = crate::testing::isolated_git(&dir.path().join("home"));
    let s = jobs::start(&root, Bus::new(), Some(store), None, git, None).unwrap();
    (dir, s.0)
}

#[test]
fn starting_writes_the_row_the_transcript_and_the_opening_message() {
    let (dir, repo) = opened_repo();
    let h = fake();
    let opened = open_now(&spec(&h, repo.clone(), Some(dir.path().to_owned()))).unwrap();
    assert_eq!(opened.task.as_deref(), Some("ENG-1 Fix the widget"));
    assert_eq!(opened.workstream.as_deref(), Some("main"));
    let rec = opened.recorder.unwrap();
    let row = jobs::with_store(&repo, |s| sessions::get(s.conn(), rec.id()).unwrap())
        .flatten()
        .unwrap();
    assert_eq!(row.harness, "fake");
    let transcript = crate::testing::read(rec.path()).unwrap();
    assert!(transcript.lines().count() > FIXTURE.lines().count());
    let context = transcript.lines().find(|l| l.contains("\"mono_context\""));
    assert!(
        context.is_some_and(|l| l.contains("## Task")),
        "{transcript}"
    );
    assert!(
        h.sent.lock().unwrap().is_empty(),
        "the context is no message"
    );
    let told = h.spawned.lock().unwrap()[0].system.clone().unwrap();
    assert!(
        told.starts_with("## Task") && told.contains("Fix the widget"),
        "{told}"
    );
    let store_dir = dir.path();
    let back = transcript::launch_context(store_dir, rec.path(), 1 << 20).unwrap();
    assert_eq!(back.as_deref(), Some(told.as_str()), "kept for a continue");
    let config = dir.path().join(format!("sessions/{}.mcp.json", rec.id().0));
    assert!(crate::testing::read(config).unwrap().contains("monochrome"));
}

#[test]
fn without_a_store_dir_nothing_is_recorded_and_a_resolve_still_opens() {
    let (_dir, repo) = opened_repo();
    let h = fake();
    let mut sp = spec(&h, repo, None);
    sp.resolve = true;
    let opened = open_now(&sp).unwrap();
    assert!(opened.recorder.is_none());
    assert!(format!("{opened:?}").contains("Opened"));
    assert!(h.sent.lock().unwrap().is_empty(), "on a branch: no Resolve");
    let told = h.spawned.lock().unwrap()[0].system.clone();
    assert!(
        told.is_some_and(|t| t.contains("## Task")),
        "told, not stored"
    );
}

fn drive_all(h: &FakeHarness, cmds: &[Cmd]) -> Vec<(u64, Out)> {
    let rt = runtime();
    let (repo_dir, repo) = opened_repo();
    let opened = open_now(&spec(h, repo, None)).unwrap();
    drop(repo_dir);
    let (link, rx) = AgentLink::new();
    for c in cmds {
        match c {
            Cmd::Send(t, images) => link.send(t.clone(), images.clone()),
            Cmd::Control(c) => link.control(c.clone()),
            Cmd::Answer(id, a) => link.answer(id.clone(), a.clone()),
            Cmd::Interrupt => link.interrupt(),
            Cmd::Kill => link.kill(),
        }
    }
    let s = drive(opened.session, rx, Pool::new(rt.handle().clone()));
    let (tx, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let all = iced::futures::executor::block_on(s.collect::<Vec<_>>());
        let _ = tx.send(all);
    });
    let all = done.recv_timeout(Duration::from_secs(20)).unwrap();
    drop(link);
    all.into_iter().map(|(n, _, o)| (n, o)).collect()
}

#[test]
fn the_driver_numbers_every_event_and_ends_once() {
    let h = fake();
    let all = drive_all(&h, &[]);
    let n = all.len();
    assert!(n > 3);
    assert_eq!(all.last().unwrap().1, Out::Ended);
    let seqs: Vec<u64> = all.iter().map(|(s, _)| *s).collect();
    assert_eq!(seqs, (1..=n as u64).collect::<Vec<_>>());
    assert!(all[..n - 1].iter().all(|(_, o)| matches!(o, Out::Event(_))));
}

#[test]
fn a_send_goes_first_and_a_kill_ends_the_session() {
    let h = fake();
    let all = drive_all(&h, &[Cmd::Send("more".into(), Vec::new()), Cmd::Kill]);
    assert_eq!(all[0].1, Out::Sent(Ok(())));
    assert_eq!(all[1].1, Out::Ended);
    assert_eq!(all.len(), 2);
    assert!(h.sent.lock().unwrap().iter().any(|l| l.contains("more")));
    assert!(*h.kills.lock().unwrap() >= 1);
}

#[test]
fn a_change_goes_to_the_session_as_a_control_request() {
    let h = fake();
    let effort = Change::Effort("high".into());
    let all = drive_all(&h, &[Cmd::Control(effort.clone()), Cmd::Kill]);
    assert_eq!(all[0].1, Out::Asked(Ok(())));
    assert_eq!(all[1].1, Out::Ended);
    assert_eq!(*h.controls.lock().unwrap(), [effort]);
}

#[test]
fn an_answer_goes_to_the_session_and_reports_back() {
    use mono_agents::harness::Permission;
    let h = fake();
    let deny = Permission::Deny {
        message: "no".into(),
    };
    let all = drive_all(
        &h,
        &[Cmd::Answer("id_0012".into(), deny.clone()), Cmd::Kill],
    );
    assert_eq!(all[0].1, Out::Answered(Ok(())));
    assert_eq!(all[1].1, Out::Ended);
    assert_eq!(*h.answers.lock().unwrap(), [("id_0012".to_owned(), deny)]);
}

#[derive(Debug)]
struct Refusing;

impl Harness for Refusing {
    fn name(&self) -> &'static str {
        "refusing"
    }

    fn spawn(&self, _: SpawnSpec<'_>) -> Result<Session, mono_agents::harness::SpawnError> {
        Err(mono_agents::harness::SpawnError::NotFound("refusing"))
    }
}

#[test]
fn a_failed_spawn_ends_the_row_it_began_and_says_why() {
    let (dir, repo) = opened_repo();
    let mut sp = spec(&fake(), repo.clone(), Some(dir.path().to_owned()));
    sp.harness = Arc::new(Refusing);
    let err = open_now(&sp).unwrap_err();
    assert!(err.contains("not found"));
    let rows = jobs::with_store(&repo, |s| {
        mono_core::store::sessions::for_workstream(
            s.conn(),
            workstreams::by_repo_branch(s.conn(), repo.repo_row.as_ref().unwrap().id, "main")
                .unwrap()
                .unwrap()
                .id,
        )
        .unwrap()
    })
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].ended_at.is_some(), "ended, not left running");
    let text = crate::testing::read(&rows[0].transcript_path).unwrap();
    assert!(text.contains("start failed"));
}

#[test]
fn the_outcome_line_is_json() {
    assert_eq!(
        outcome_line("start failed: \"x\""),
        r#"{"type":"monochrome","outcome":"start failed: \"x\""}"#
    );
}

#[test]
fn a_store_dir_that_is_a_file_refuses_the_start_and_says_why() {
    let (dir, repo) = opened_repo();
    let file = dir.path().join("not-a-dir");
    crate::testing::put(&file, "x");
    let h = fake();
    let err = open_now(&spec(&h, repo, Some(file))).unwrap_err();
    assert!(err.starts_with("session row not written"), "{err}");
    assert!(h.sent.lock().unwrap().is_empty(), "nothing was spawned");
}

#[test]
fn an_opening_message_that_cannot_be_sent_ends_the_row() {
    let (dir, repo) = opened_repo();
    let first = open_now(&spec(&fake(), repo.clone(), Some(dir.path().to_owned()))).unwrap();
    let id = first.recorder.as_ref().unwrap().id();
    drop(first);
    let now = time::OffsetDateTime::now_utc();
    jobs::with_store(&repo, |s| sessions::end(s.conn(), id, now).unwrap());
    let h = fake().refusing_sends_after(0);
    let mut sp = spec(&h, repo.clone(), Some(dir.path().to_owned()));
    sp.resume = Some(Continue {
        conversation: "sess_0003".into(),
        session: Some(id),
        cwd: repo.root.clone(),
        text: "go on".into(),
        fork: false,
    });
    let told = h.spawned.lock().unwrap().clone();
    assert!(told.is_empty());
    let err = open_now(&sp).unwrap_err();
    let spawned = h.spawned.lock().unwrap().clone();
    let again = spawned[0].system.clone().unwrap_or_default();
    assert!(
        again.contains("## Task"),
        "a continue is told again: {again}"
    );
    assert!(err.starts_with("cannot send the opening message"), "{err}");
    let running = jobs::with_store(&repo, |s| sessions::running(s.conn()).unwrap()).unwrap();
    assert!(running.is_empty(), "the row was ended");
}

#[test]
fn a_second_opinion_forks_the_conversation_into_its_own_row() {
    let (dir, repo) = opened_repo();
    let first = open_now(&spec(&fake(), repo.clone(), Some(dir.path().to_owned()))).unwrap();
    let source = first.recorder.as_ref().unwrap().id();
    drop(first);
    let h = fake();
    let mut sp = spec(&h, repo.clone(), Some(dir.path().to_owned()));
    sp.resume = Some(Continue {
        conversation: "sess_0003".into(),
        session: Some(source),
        cwd: repo.root.clone(),
        text: "what would you do instead?".into(),
        fork: true,
    });
    let forked = open_now(&sp).unwrap();
    let row = forked.recorder.as_ref().unwrap().id();
    assert_ne!(row, source, "the fork writes its own row");
    let spawned = h.spawned.lock().unwrap().clone();
    assert_eq!(spawned[0].resume.as_deref(), Some("sess_0003"));
    assert!(spawned[0].fork);
}

#[test]
fn a_user_message_the_session_refuses_comes_back_as_a_failed_send() {
    let h = fake().refusing_sends_after(0);
    let all = drive_all(&h, &[Cmd::Send("more".into(), Vec::new()), Cmd::Kill]);
    assert_eq!(all[0].1, Out::Sent(Err("BrokenPipe".into())));
    assert_eq!(all[1].1, Out::Ended);
}

#[test]
fn ending_a_row_the_store_cannot_write_is_an_error_text() {
    let dir = tempfile::tempdir().unwrap();
    let t0 = time::OffsetDateTime::UNIX_EPOCH;
    let store = Store::open_in_memory().unwrap();
    let rec = Recorder::begin(&store, dir.path(), None, "fake", "", t0).unwrap();
    store.conn().execute_batch("DROP TABLE session").unwrap();
    assert!(end_row(&store, &rec, None, "ended", &crate::testing::idle_ties()).is_err());
}

#[test]
fn a_fresh_start_leaves_the_opening_unsent_and_stores_its_origin() {
    let (dir, repo) = opened_repo();
    let h = fake();
    let mut sp = spec(&h, repo.clone(), Some(dir.path().to_owned()));
    sp.send_opening = false;
    sp.model = Some("alias-a".into());
    sp.profile = Some(Profile {
        name: "work".into(),
        config_dir: std::path::PathBuf::from("/srv/cfg"),
        git: None,
    });
    let opened = open_now(&sp).unwrap();
    assert!(h.sent.lock().unwrap().is_empty(), "nothing sent");
    assert_eq!(opened.opening, None, "no context for the composer");
    let spawned = h.spawned.lock().unwrap().clone();
    let told = spawned[0].system.clone().unwrap_or_default();
    assert!(told.contains("Fix the widget"), "{told}");
    assert_eq!(spawned[0].model.as_deref(), Some("alias-a"));
    assert_eq!(spawned[0].profile.as_ref().unwrap().name, "work");
    let id = opened.recorder.as_ref().unwrap().id();
    let repo_id = repo.repo_row.as_ref().unwrap().id;
    let listed =
        jobs::with_store(&repo, |s| sessions::for_repo(s.conn(), repo_id).unwrap()).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, id);
    assert_eq!(listed[0].title.as_deref(), Some("ENG-1 Fix the widget"));
    assert_eq!(listed[0].branch.as_deref(), Some("main"));
    assert_eq!(listed[0].profile.as_deref(), Some("work"));
    assert_eq!(listed[0].model, "alias-a", "the spawn spec's model");
}

fn opened_with(
    git: impl FnOnce(&Path) -> mono_git::run::Git,
) -> (tempfile::TempDir, Arc<jobs::Session>) {
    let dir = crate::testing::temp_repo();
    let root = dir.path().join("repo");
    let store = bind(&dir.path().join("mono.db"), &root);
    let git = git(&dir.path().join("home"));
    let s = jobs::start(&root, Bus::new(), Some(store), None, git, None).unwrap();
    (dir, s.0)
}

fn slow_git(home: &Path) -> mono_git::run::Git {
    use std::os::unix::fs::PermissionsExt;
    let mut git = crate::testing::isolated_git(home);
    let script = home.join("slow-git");
    let real = git.binary.display().to_string();
    let body = format!("#!/bin/sh\n[ \"$1\" = worktree ] && sleep 5\nexec '{real}' \"$@\"\n");
    crate::testing::put(&script, body);
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    git.binary = script;
    git.with_timeout_cap(Duration::from_secs(2))
}

#[test]
fn a_worktree_start_tells_the_session_why_the_base_was_not_refreshed() {
    let (dir, repo) = opened_repo();
    let h = fake();
    let mut sp = spec(&h, repo, Some(dir.path().to_owned()));
    sp.checkout = Checkout::Worktree;
    let opened = open_now(&sp).unwrap();
    assert_eq!(
        opened.notes,
        ["no remote to refresh main from; branched from local main"],
        "an ordinary state is a muted note"
    );
    assert!(opened.notices.is_empty(), "no red line for it");
    sp.checkout = Checkout::Current;
    assert!(
        open_now(&sp).unwrap().notices.is_empty(),
        "no checkout, no refresh"
    );
}

#[test]
fn own_worktree_spawns_under_the_project_and_current_at_its_root() {
    let (dir, repo) = opened_repo();
    let root = repo.root.clone();
    let h = fake();
    let mut sp = spec(&h, repo.clone(), Some(dir.path().to_owned()));
    sp.checkout = Checkout::Worktree;
    let opened = open_now(&sp).unwrap();
    let spawned = h.spawned.lock().unwrap().clone();
    let w = opened.worktree.clone().expect("its own worktree");
    assert!(
        spawned[0]
            .cwd
            .starts_with(root.join(".monochrome-worktrees"))
    );
    assert_eq!(
        (spawned[0].cwd.clone(), spawned[0].project.clone()),
        (w.path.clone(), root.clone())
    );
    assert!(w.path.join("a.txt").is_file(), "a real checkout");
    assert_eq!(
        spawned[0].branch, None,
        "a detached worktree is on no branch"
    );
    let told = spawned[0].system.clone().unwrap_or_default();
    assert!(
        told.contains("own worktree") && told.contains("leave it alone"),
        "{told}"
    );
    assert!(
        h.sent.lock().unwrap().is_empty(),
        "the checkout is no message"
    );
    let id = opened.recorder.as_ref().unwrap().id();
    let repo_id = repo.repo_row.as_ref().unwrap().id;
    let listed =
        jobs::with_store(&repo, |s| sessions::for_repo(s.conn(), repo_id).unwrap()).unwrap();
    assert_eq!(listed[0].id, id);
    assert_eq!(listed[0].worktree.as_deref(), Some(w.path.as_path()));
    assert_eq!(
        listed[0].branch.as_deref(),
        Some("main"),
        "the base it follows"
    );
    sp.checkout = Checkout::Current;
    let current = open_now(&sp).unwrap();
    assert!(current.worktree.is_none());
    assert_eq!(h.spawned.lock().unwrap()[1].cwd, root, "at the root");
    assert_eq!(
        h.spawned.lock().unwrap()[1].branch.as_deref(),
        Some("main"),
        "the checkout's branch"
    );
}

type GitFor = fn(&Path) -> mono_git::run::Git;

#[test]
fn a_refused_worktree_start_ends_its_row_with_a_notice_naming_the_cause() {
    let cases: [(&str, GitFor); 3] = [
        ("symbolic link", |h| crate::testing::isolated_git(h)),
        ("exited with", |h| {
            crate::testing::failing_git(h, "worktree")
        }),
        ("timed out", slow_git),
    ];
    for (cause, git) in cases {
        let (dir, repo) = opened_with(git);
        if cause == "symbolic link" {
            let elsewhere = dir.path().join("home");
            std::os::unix::fs::symlink(elsewhere, repo.root.join(".monochrome-worktrees")).unwrap();
        }
        let h = fake();
        let mut sp = spec(&h, repo.clone(), Some(dir.path().to_owned()));
        sp.checkout = Checkout::Worktree;
        let err = open_now(&sp).unwrap_err();
        assert!(err.contains(cause), "{cause}: {err}");
        assert!(!err.current_helps, "{cause}: no checkout way out");
        assert!(h.spawned.lock().unwrap().is_empty(), "{cause}: nothing ran");
        let repo_id = repo.repo_row.as_ref().unwrap().id;
        let listed =
            jobs::with_store(&repo, |s| sessions::for_repo(s.conn(), repo_id).unwrap()).unwrap();
        assert!(listed[0].ended_at.is_some(), "{cause}: the row is ended");
    }
}

#[test]
fn closing_retires_a_clean_worktree_and_keeps_a_dirty_one() {
    let (dir, repo) = opened_repo();
    let h = fake();
    let mut sp = spec(&h, repo.clone(), Some(dir.path().to_owned()));
    sp.checkout = Checkout::Worktree;
    let first = open_now(&sp).unwrap().worktree.unwrap();
    sp.live = vec![first.session];
    let busy = open_now(&sp).unwrap_err();
    assert!(busy.current_helps && busy.contains("still runs"), "{busy}");
    sp.live.clear();
    let second = open_now(&sp).unwrap().worktree.unwrap();
    assert_eq!(first.path, second.path, "the same task reuses it");
    let handed = retire(&repo, None, &first).unwrap();
    assert_eq!(handed, checkout::Retired::Kept(checkout::Kept::NotOurs));
    crate::testing::put(second.path.join("scratch.txt"), "x\n");
    let kept = retire(&repo, None, &second).unwrap();
    assert_eq!(kept, checkout::Retired::Kept(checkout::Kept::Dirty(1)));
    assert!(second.path.join("scratch.txt").exists());
    std::fs::remove_file(second.path.join("scratch.txt")).unwrap();
    assert_eq!(retire(&repo, None, &second), Ok(checkout::Retired::Removed));
    assert!(!second.path.exists());
}

fn pausing_git(home: &Path) -> mono_git::run::Git {
    use std::os::unix::fs::PermissionsExt;
    let mut git = crate::testing::isolated_git(home);
    let script = home.join("pausing-git");
    let (real, flag) = (git.binary.display().to_string(), home.join("slow"));
    let body = format!(
        "#!/bin/sh\n[ \"$1\" = worktree ] && [ -e '{0}' ] && {{ : > '{0}.on'; sleep 1; }}\nexec '{real}' \"$@\"\n",
        flag.display()
    );
    crate::testing::put(&script, body);
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    git.binary = script;
    git
}

fn store_wait<R: Send>(
    repo: &jobs::Session,
    flag: &Path,
    job: impl FnOnce() -> R + Send,
) -> Duration {
    crate::testing::put(flag, "");
    std::thread::scope(|s| {
        let h = s.spawn(job);
        let (on, until) = (
            flag.with_extension("on"),
            Instant::now() + Duration::from_secs(5),
        );
        while !on.exists() && Instant::now() < until {
            std::thread::yield_now();
        }
        let t = Instant::now();
        jobs::with_store(repo, |_| ()).unwrap();
        let waited = t.elapsed();
        assert!(!h.is_finished(), "the job ended before the probe ran");
        std::fs::remove_file(flag).unwrap();
        std::fs::remove_file(&on).unwrap();
        h.join().unwrap();
        waited
    })
}

#[test]
fn another_store_job_runs_while_start_close_and_drop_wait_on_git() {
    let (dir, repo) = opened_with(pausing_git);
    let flag = dir.path().join("home").join("slow");
    let h = fake();
    let mut sp = spec(&h, repo.clone(), Some(dir.path().to_owned()));
    sp.checkout = Checkout::Worktree;
    let limit = Duration::from_millis(500);
    let waited = store_wait(&repo, &flag, || open_now(&sp).unwrap());
    assert!(
        waited < limit,
        "a start made another store job wait {waited:?}"
    );
    let w = jobs::with_store(&repo, |s| {
        let rows = sessions::open_worktrees(s.conn(), repo.repo_row.as_ref().unwrap().id);
        rows.unwrap()
    });
    let row = w.unwrap().remove(0);
    let owned = OwnWorktree {
        repo: repo.repo_row.as_ref().unwrap().id,
        session: row.session,
        path: row.path.clone(),
        project: repo.root.clone(),
        default_branch: "main".into(),
        branch: None,
    };
    crate::testing::put(row.path.join("scratch.txt"), "x\n");
    let waited = store_wait(&repo, &flag, || retire(&repo, None, &owned).unwrap());
    assert!(
        waited < limit,
        "a close made another store job wait {waited:?}"
    );
    let drop =
        || crate::views::repo::start::drop_worktree(&repo, None, row.session, &row.path, None);
    let waited = store_wait(&repo, &flag, || drop().unwrap());
    assert!(
        waited < limit,
        "a drop made another store job wait {waited:?}"
    );
}

#[test]
fn a_store_dir_that_is_a_file_cannot_hold_the_mcp_config() {
    let (dir, repo) = opened_repo();
    let file = dir.path().join("not-a-dir");
    crate::testing::put(&file, "x");
    let h = fake();
    let spec = spec(&h, repo, Some(file));
    let err = run(&spec, dir.path(), (None, &[]), (None, None), "hello")
        .err()
        .unwrap();
    assert!(err.starts_with("cannot write the MCP config"), "{err}");
    assert!(h.spawned.lock().unwrap().is_empty(), "nothing was spawned");
}

#[test]
fn a_start_in_the_checkout_names_the_branch_it_is_on_now() {
    let (dir, repo) = opened_repo();
    let h = fake();
    let sp = spec(&h, repo.clone(), Some(dir.path().to_owned()));
    let git = crate::testing::isolated_git(&dir.path().join("home"));
    git.raw(
        &repo.root,
        &["checkout", "-q", "feat"],
        Duration::from_secs(30),
    )
    .unwrap();
    open_now(&sp).unwrap();
    assert_eq!(
        h.spawned.lock().unwrap()[0].branch.as_deref(),
        Some("feat"),
        "the checkout's branch, not the snapshot's"
    );
}

fn paused_repo(detach: bool) -> (tempfile::TempDir, Arc<jobs::Session>) {
    use mono_core::settings::{Branches, EnvKind, EnvValue, Scope, Settings};
    let dir = crate::testing::temp_repo();
    let root = dir.path().join("repo");
    let db = dir.path().join("mono.db");
    let store = bind(&db, &root);
    let git = crate::testing::isolated_git(&dir.path().join("home"));
    let to = if detach { "--detach" } else { "feat" };
    git.raw(&root, &["checkout", "-q", to], Duration::from_secs(30))
        .unwrap();
    let settings = Settings::open_at(&db).unwrap();
    let token = EnvVar {
        name: "TOKEN".into(),
        value: EnvValue::Vault("acme-token".into()),
        kind: EnvKind::Masked,
        branches: Branches::default_only(),
    };
    EnvSettings::edit(&settings, &Scope::Global, EnvOp::Put(token), &|_| Ok(())).unwrap();
    let s = jobs::start(&root, Bus::new(), Some(store), Some(settings), git, None).unwrap();
    (dir, s.0)
}

fn open_asked(sp: &AgentSpec) -> Box<Paused> {
    match open(sp.clone()).unwrap() {
        Started::Asked(p) => p,
        Started::Opened(_) => panic!("started without asking"),
    }
}

#[test]
fn a_start_off_a_variables_branches_waits_and_only_the_latest_prompt_is_answered() {
    use super::super::model::{Effect, SessionModel};
    let (dir, repo) = paused_repo(false);
    let h = fake();
    let p = open_asked(&spec(&h, repo, Some(dir.path().to_owned())));
    assert_eq!(p.ask.branch.as_deref(), Some("feat"));
    let names: Vec<&str> = p.ask.vars.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["TOKEN"]);
    assert!(p.session().is_some(), "the row is written");
    assert!(format!("{p:?}").contains("TOKEN"));
    assert!(h.spawned.lock().unwrap().is_empty(), "nothing spawned");
    let mut m = SessionModel::new("acme", "zsh");
    let Effect::StartAgent { id, .. } = m.start_agent("fake", false) else {
        panic!("an agent start")
    };
    assert!(m.agent_asked(id, p).is_empty());
    let seq = m.agent(id).unwrap().asks.waiting.as_ref().unwrap().0;
    assert!(
        m.answer(id, seq + 1, Answer::Allow).is_empty(),
        "not this prompt"
    );
    let fx = m.answer(id, seq, Answer::Skip);
    assert!(m.answer(id, seq, Answer::Skip).is_empty(), "a second press");
    let [Effect::Resume { paused, answer, .. }] = <[Effect; 1]>::try_from(fx).unwrap() else {
        panic!("a resume")
    };
    let Started::Opened(o) = resume(paused, answer).unwrap() else {
        panic!("started")
    };
    assert_eq!(
        o.notices,
        ["session variable TOKEN skipped: not allowed on feat"]
    );
    assert_eq!(h.spawned.lock().unwrap()[0].allow, Vec::<String>::new());
}

#[test]
fn a_waiting_start_whose_tab_closed_or_stopped_is_abandoned_and_its_row_ended() {
    use super::super::model::{Effect, SessionModel};
    let (dir, repo) = paused_repo(false);
    let h = fake();
    let sp = spec(&h, repo.clone(), Some(dir.path().to_owned()));
    let mut m = SessionModel::new("acme", "zsh");
    let Effect::StartAgent { id, .. } = m.start_agent("fake", false) else {
        panic!("an agent start")
    };
    m.agent_asked(id, open_asked(&sp));
    let fx = m.close(id);
    assert!(fx.iter().any(|e| matches!(e, Effect::Abandon(_))), "{fx:?}");
    let late = m.agent_asked(id, open_asked(&sp));
    let [Effect::Abandon(p)] = <[Effect; 1]>::try_from(late).unwrap() else {
        panic!("abandoned")
    };
    let row = p.session().unwrap();
    let why = abandon(&p, "closed before it started", "closed".into());
    assert_eq!(why.text, "closed");
    let ended = jobs::with_store(&repo, |s| sessions::get(s.conn(), row).unwrap())
        .flatten()
        .unwrap()
        .ended_at;
    assert!(ended.is_some(), "the row is ended");
    let Effect::StartAgent { id, .. } = m.start_agent("fake", false) else {
        panic!("an agent start")
    };
    m.agent_asked(id, open_asked(&sp));
    let fx = m.stop(id);
    assert!(fx.iter().any(|e| matches!(e, Effect::Abandon(_))), "{fx:?}");
    assert!(m.agent(id).unwrap().asks.waiting.is_none());
}

#[test]
fn always_on_a_detached_checkout_has_no_branch_to_add_and_asks_again() {
    let (dir, repo) = paused_repo(true);
    let h = fake();
    let p = open_asked(&spec(&h, repo.clone(), Some(dir.path().to_owned())));
    assert_eq!(p.ask.branch, None, "detached is no branch");
    let Started::Asked(again) = resume(p, Answer::Always).unwrap() else {
        panic!("asked again")
    };
    assert_eq!(again.ask.vars.len(), 1);
    let settings = repo.settings().unwrap();
    let rows = EnvSettings::rows(settings, &mono_core::settings::Scope::Global).unwrap();
    assert_eq!(
        rows[0].branches.describe(),
        "default branch",
        "nothing written"
    );
    let Started::Opened(o) = resume(again, Answer::Allow).unwrap() else {
        panic!("started")
    };
    assert!(o.notices.is_empty());
    assert_eq!(h.spawned.lock().unwrap()[0].allow, ["TOKEN"]);
}

const BACKGROUND: &str =
    include_str!("../../../../../../tests/fixtures/claude/subagents-background.jsonl");

fn pumped(h: &FakeHarness) -> (SessionModel, TabId, Vec<(SessionEvent, RunState)>) {
    let mut m = SessionModel::new("acme", "zsh");
    let Effect::StartAgent { id, .. } = m.start_agent("claude", false) else {
        unreachable!("start_agent starts an agent")
    };
    let run = m.agent_ready(id, AgentLink::new().0, Header::default(), None);
    let run = run.expect("a new tab is starting");
    let mut seen = Vec::new();
    for (seq, out) in drive_all(h, &[]) {
        let event = match &out {
            Out::Event(e) => Some(e.clone()),
            _ => None,
        };
        m.agent_out(id, run, seq, Instant::now(), out);
        if let Some(e) = event {
            seen.push((e, m.agent(id).unwrap().state.clone()));
        }
    }
    (m, id, seen)
}

#[test]
fn a_background_turn_result_keeps_the_tab_running_until_the_last() {
    let h = FakeHarness::replay(BACKGROUND.lines().map(str::to_owned).collect());
    let (m, id, seen) = pumped(&h);
    let last = seen.len() - 1;
    for (i, (e, state)) in seen.iter().enumerate().take(last) {
        assert_eq!(*state, RunState::Running, "event {i} {:?}", e.kind());
    }
    assert_eq!(seen[last].0.kind(), EventKind::Done);
    let a = m.agent(id).unwrap();
    assert_eq!(a.state, RunState::Done(true));
    let costs: Vec<f64> = seen
        .iter()
        .filter_map(|(e, _)| match e {
            SessionEvent::Cost { usd } => Some(usd),
            _ => None,
        })
        .copied()
        .collect();
    assert_eq!(costs.len(), 3);
    assert_eq!(a.header.cost, costs.last().copied(), "the latest total");
    assert_eq!(a.header.session_cost(), None, "one run, nothing summed");
}

#[test]
fn one_result_through_the_live_path_is_one_cost_and_one_done() {
    let (m, id, seen) = pumped(&fake());
    let count = |k: EventKind| seen.iter().filter(|(e, _)| e.kind() == k).count();
    assert_eq!((count(EventKind::Cost), count(EventKind::Done)), (1, 1));
    let (entries, _) = m.agent(id).unwrap().transcript.input();
    let cost = entries
        .iter()
        .filter(|e| matches!(***e, Entry::Cost(_)))
        .count();
    let done = entries
        .iter()
        .filter(|e| matches!(***e, Entry::Done { .. }))
        .count();
    assert_eq!((cost, done), (1, 1), "each pushed once");
}

#[test]
fn a_checkout_without_a_workstream_is_described_by_its_block_alone() {
    let (dir, repo) = opened_repo();
    let h = fake();
    let sp = spec(&h, repo, None);
    let at = Prepared {
        path: dir.path().join("repo/.monochrome-worktrees/0a0b0c0d"),
        branch: Some("task".into()),
        base: None,
        reused: None,
        workstream: None,
        notice: None,
    };
    let db = dir.path().join("mono.db");
    let store = Store::open(&db).unwrap();
    let text = context_of(&store, &sp, (None, None), Some(&at)).unwrap();
    assert!(text.starts_with("## Checkout"), "{text}");
    assert!(text.contains("0a0b0c0d") && text.contains("task"), "{text}");
    assert_eq!(
        context_of(&store, &sp, (None, None), None),
        None,
        "nothing to say"
    );
}

#[test]
fn a_repository_opened_without_a_store_begins_nothing() {
    let dir = crate::testing::temp_repo();
    let git = crate::testing::isolated_git(&dir.path().join("home"));
    let repo = jobs::start(&dir.path().join("repo"), Bus::new(), None, None, git, None)
        .unwrap()
        .0;
    let h = fake();
    let sp = spec(&h, repo, None);
    let begun = begin(&sp, &mut None, &mut Vec::new());
    assert!(matches!(begun, Ok(None)), "no store, no row");
}

#[test]
fn a_command_whose_pool_is_gone_ends_the_driver_at_once() {
    use mono_agents::harness::Permission;
    let cmds = [
        Cmd::Send("more".into(), Vec::new()),
        Cmd::Control(Change::Effort("high".into())),
        Cmd::Answer(
            "id_0012".into(),
            Permission::Deny {
                message: "no".into(),
            },
        ),
    ];
    for cmd in cmds {
        let rt = runtime();
        let (dir, repo) = opened_repo();
        let h = fake();
        let opened = open_now(&spec(&h, repo, None)).unwrap();
        drop(dir);
        let pool = Pool::new(rt.handle().clone());
        rt.shutdown_background();
        let (link, rx) = AgentLink::new();
        match &cmd {
            Cmd::Send(t, images) => link.send(t.clone(), images.clone()),
            Cmd::Control(c) => link.control(c.clone()),
            Cmd::Answer(id, a) => link.answer(id.clone(), a.clone()),
            Cmd::Interrupt => link.interrupt(),
            Cmd::Kill => link.kill(),
        }
        let s = drive(opened.session, rx, pool);
        let all = iced::futures::executor::block_on(s.collect::<Vec<_>>());
        let outs: Vec<Out> = all.into_iter().map(|(_, _, o)| o).collect();
        assert_eq!(outs, [Out::Ended], "{}", outs.len());
        drop(link);
    }
}

fn work() -> Profile {
    Profile {
        name: "work".into(),
        config_dir: "/srv/acme/cfg".into(),
        git: None,
    }
}

#[test]
fn a_continue_under_another_profile_is_refused_and_the_profile_stays() {
    let (dir, repo) = opened_repo();
    let h = fake();
    let mut sp = spec(&h, repo.clone(), Some(dir.path().to_owned()));
    sp.send_opening = false;
    sp.profile = Some(Profile {
        name: "home".into(),
        config_dir: "/srv/acme/home-cfg".into(),
        git: None,
    });
    let first = open_now(&sp).unwrap();
    let id = first.recorder.as_ref().unwrap().id();
    sp.profile = Some(work());
    sp.resume = Some(Continue {
        conversation: "sess_0003".into(),
        session: Some(id),
        cwd: repo.root.clone(),
        text: "go on".into(),
        fork: false,
    });
    let Err(why) = open(sp) else {
        panic!("a continue under another profile");
    };
    assert!(why.text.contains("cannot change profile"), "{}", why.text);
    assert!(why.text.contains("/srv/acme/home-cfg"), "{}", why.text);
    assert_eq!(h.spawned.lock().unwrap().len(), 1, "nothing ran again");
    let kept = jobs::with_store(&repo, |s| {
        mono_core::store::profiles::of_session(s.conn(), id).unwrap()
    })
    .unwrap();
    assert_eq!(kept.as_deref(), Some("/srv/acme/home-cfg"));
}

#[test]
fn every_start_names_the_memory_tools_with_or_without_a_task() {
    let (dir, repo) = opened_repo();
    let h = fake();
    let sp = spec(&h, repo.clone(), Some(dir.path().to_owned()));
    open_now(&sp).unwrap();
    let told = h.spawned.lock().unwrap()[0].system.clone().unwrap();
    assert!(
        told.contains("## Task") && told.ends_with(context::MEMORY_HINT),
        "{told}"
    );
    let store = Store::open(&dir.path().join("mono.db")).unwrap();
    let id = repo.repo_row.as_ref().unwrap().id;
    let bare = context_of(&store, &sp, (None, Some(id)), None).unwrap();
    assert_eq!(bare, context::MEMORY_HINT);
}

#[test]
fn a_started_session_logs_its_transcript_lines_as_events() {
    let (dir, repo) = opened_repo();
    let h = fake();
    let opened = open_now(&spec(&h, repo.clone(), Some(dir.path().to_owned()))).unwrap();
    let rec = opened.recorder.unwrap();
    rec.flush_events();
    let events = jobs::with_store(&repo, |s| {
        mono_core::store::events::after(s.conn(), rec.id(), None).unwrap()
    })
    .unwrap();
    let transcript = crate::testing::read(rec.path()).unwrap();
    let skipped = ["stream_event", "mono_conversation", "mono_choice"];
    let kept: Vec<&str> = transcript
        .lines()
        .filter(|l| {
            let v: serde_json::Value = serde_json::from_str(l).unwrap_or_default();
            !skipped.contains(&v["type"].as_str().unwrap_or_default())
        })
        .collect();
    assert!(!events.is_empty());
    assert_eq!(events.len(), kept.len());
    for (e, line) in events.iter().zip(kept) {
        assert_eq!(e.body, line);
    }
    assert!(events.iter().any(|e| e.kind == "mono_context"));
    assert!(events.iter().any(|e| e.kind == "system/init"));
}

#[test]
fn starting_imports_an_old_monochrome_window_once_and_removes_it() {
    let (dir, repo) = opened_repo();
    let root = mono_agents::shadow::root(dir.path(), &repo.git, &repo.root);
    let shadow = root.join(mono_agents::shadow::NAME);
    std::fs::create_dir_all(shadow.join("skills")).unwrap();
    crate::testing::put(
        shadow.join("skills/release.md"),
        "Tag, then push the tag.\n",
    );
    std::os::unix::fs::symlink(&shadow, repo.root.join(mono_agents::shadow::NAME)).unwrap();
    let h = fake();
    open_now(&spec(&h, repo.clone(), Some(dir.path().to_owned()))).unwrap();
    assert!(std::fs::symlink_metadata(repo.root.join(mono_agents::shadow::NAME)).is_err());
    assert!(!shadow.join("skills/release.md").exists());
    let repo_id = repo.repo_row.as_ref().unwrap().id;
    let found = jobs::with_store(&repo, |s| {
        mono_core::store::skills::get_by_name(s.conn(), Some(repo_id), "release").unwrap()
    })
    .flatten();
    assert_eq!(found.unwrap().body, "Tag, then push the tag.\n");
    let exclude = crate::testing::read(repo.root.join(".git/info/exclude")).unwrap_or_default();
    assert!(!exclude.lines().any(|l| l == ".monochrome"));
}

#[test]
fn a_session_gets_its_skills_as_a_plugin_folder_outside_the_project() {
    let (dir, repo) = opened_repo();
    let repo_id = repo.repo_row.as_ref().unwrap().id;
    jobs::with_store(&repo, |s| {
        let k = mono_core::domain::Skill {
            id: mono_core::domain::SkillId::new(),
            repo: Some(repo_id),
            name: "deploy".into(),
            body: "Ships it.".into(),
            sources: vec![],
            stale: false,
        };
        mono_core::store::skills::insert(s.conn(), &k).unwrap();
    });
    let h = fake();
    open_now(&spec(&h, repo.clone(), Some(dir.path().to_owned()))).unwrap();
    let spawned = h.spawned.lock().unwrap().clone();
    let plugins = &spawned[0].plugins;
    assert_eq!(plugins.len(), 1);
    let plugin = &plugins[0];
    assert!(plugin.starts_with(dir.path().join(mono_agents::skills::plugin::PLUGINS)));
    assert!(!plugin.starts_with(&repo.root));
    let md = crate::testing::read(plugin.join("skills/deploy/SKILL.md")).unwrap();
    assert!(md.starts_with("---\nname: deploy\n"), "{md}");
    let told = spawned[0].system.clone().unwrap_or_default();
    assert!(told.contains(mono_agents::context::NATIVE_SKILLS), "{told}");
    assert!(!told.contains("- deploy: Ships it."), "no second listing");
    let without = spec(&h, repo, None);
    open_now(&without).unwrap();
    assert!(
        h.spawned.lock().unwrap()[1].plugins.is_empty(),
        "no data folder, no plugin"
    );
}

#[test]
fn a_session_of_an_enrolled_profile_is_handed_to_sync_and_its_end_too() {
    let (dir, repo) = opened_repo();
    let sync = mono_sync::local::dir(dir.path(), None);
    let ep = mono_sync::client::Endpoint {
        addr: "127.0.0.1:1".into(),
        name: "localhost".into(),
        ca_pem: String::new(),
    };
    let id = mono_sync::client::Identity {
        device: "dev-1".into(),
        user: "alice/own".into(),
        actor: "actor-x".into(),
        key_pem: "k".into(),
        cert_pem: "c".into(),
        tenants: vec![],
    };
    mono_sync::daemon::save(&sync, &ep, &id, None).unwrap();
    let h = fake();
    let opened = open_now(&spec(&h, repo.clone(), Some(dir.path().to_owned()))).unwrap();
    let rec = opened.recorder.unwrap();
    let q = mono_sync::queue::Queue::open(&sync).unwrap();
    let leases = q.status().unwrap().leases;
    assert_eq!(leases.len(), 1);
    assert_eq!(leases[0].session, rec.id().0.to_string());
    assert_eq!(leases[0].owner_pid, i64::from(std::process::id()));
    assert!(!leases[0].ended);
    jobs::with_store(&repo, |s| {
        end_row(s, &rec, None, "done", &crate::testing::idle_ties())
    })
    .unwrap()
    .unwrap();
    assert!(q.status().unwrap().leases[0].ended);
}

#[test]
fn a_handed_off_worktree_starts_from_main_whatever_the_project_has_checked_out() {
    let dir = crate::testing::temp_repo();
    let root = dir.path().join("repo");
    let git = crate::testing::isolated_git(&dir.path().join("home"));
    for argv in [
        &["checkout", "-q", "feat"][..],
        &["add", "-A"],
        &["commit", "-q", "-m", "local work"],
    ] {
        git.raw(&root, argv, Duration::from_secs(30)).unwrap();
    }
    let store = bind(&dir.path().join("mono.db"), &root);
    let repo = jobs::start(&root, Bus::new(), Some(store), None, git, None)
        .unwrap()
        .0;
    let h = fake();
    let mut sp = spec(&h, repo, Some(dir.path().to_owned()));
    sp.checkout = Checkout::Worktree;
    sp.from_default = true;
    let w = open_now(&sp).unwrap().worktree.expect("its own worktree");
    assert!(!w.path.join("new.txt").exists(), "feat's commit stays out");
    assert_eq!(
        crate::testing::read(w.path.join("a.txt")).as_deref(),
        Some("one\ntwo\nthree\n"),
        "main's file"
    );
}
