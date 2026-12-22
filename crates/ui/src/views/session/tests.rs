mod clip;
mod cov;
mod dictate_tests;
mod notes;
mod runs;
mod terminal;

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use iced::{Rectangle, Size};
use iced_test::selector::{Candidate, Target};
use mono_agents::harness::SessionEvent;
use mono_agents::harness::claude::parse_line;
use mono_agents::harness::fake::FakeHarness;
use mono_core::events::Bus;
use tokio::sync::watch;

use super::agent::Out;
use super::composer::at_end;
use super::effects::end_task;
use super::grid::GridSnap;
use super::launch::fresh_title;
use super::model::{AgentTab, Kind, RunState};
use super::model::{Focus, Header};
use super::term::TermHandle;
use super::transcript::{Row, Tone};
use super::*;
use crate::icons::ui::Ui;
use crate::testing::geometry::{first_overlap, inside};
use crate::testing::{drain, ph};
use crate::widgets::virtual_list::Port;
use mono_agents::harness::Profile;
use mono_core::domain::SessionId;
use mono_core::layout::splits::Axis;

const FIXTURE: &str = include_str!("../../../../../tests/fixtures/claude/session.jsonl");

impl SessionView {
    pub(crate) fn transcript_id(&self) -> iced::widget::Id {
        self.list.id().clone()
    }
}

fn fake() -> FakeHarness {
    FakeHarness::replay(FIXTURE.lines().map(str::to_owned).collect())
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .unwrap()
}

fn page(shell: Option<&str>) -> SessionView {
    page_wired(shell, crate::testing::wiring())
}

fn page_wired(shell: Option<&str>, wiring: AgentWiring) -> SessionView {
    let env = SessionEnv {
        shell: shell.map(PathBuf::from),
        path: Some("/usr/bin:/bin".into()),
        home: Some("/home/acme".into()),
        mcp_command: None,
    };
    page_in(env, wiring)
}

fn page_in(env: SessionEnv, wiring: AgentWiring) -> SessionView {
    let (wiring, bus) = crate::testing::wired(wiring);
    with_profile(SessionView::new(
        "acme",
        env,
        Arc::new(fake()),
        (wiring, bus),
    ))
}

fn with_profile(mut v: SessionView) -> SessionView {
    let p = mono_agents::harness::profiles::Profile {
        name: "Work".into(),
        config_dir: "/home/acme/.claude-work".into(),
        git: None,
    };
    v.launch.profile = Some(p.clone());
    v.launch.profiles = vec![p];
    v
}

fn ties(c: &Ctx<'_>) -> Ties {
    let (wiring, bus) = crate::testing::wired(crate::testing::wiring());
    Ties {
        wiring,
        bus,
        pool: c.pool.clone(),
    }
}

fn ctx<'a>(pool: &'a Pool, root: &'a Path) -> Ctx<'a> {
    Ctx {
        pool,
        root,
        repo: None,
        snapshot: None,
        store_dir: None,
        db: None,
        gate: None,
        dirty_buffers: false,
    }
}

fn settle(v: &mut SessionView, c: &Ctx<'_>, msgs: Vec<Msg>) {
    let mut queue: std::collections::VecDeque<Msg> = msgs.into();
    while let Some(m) = queue.pop_front() {
        queue.extend(drain(v.update(m, c)));
    }
}

#[test]
fn shared_values_are_taken_once() {
    let s = Shared::new(5);
    let t = s.clone();
    assert_eq!(s.take(), Some(5));
    assert_eq!(t.take(), None);
    assert_eq!(format!("{s:?}"), "Shared");
}

#[test]
fn the_shell_name_comes_from_the_injected_path() {
    assert_eq!(shell_name(Some(Path::new("/usr/bin/zsh"))), "zsh");
    assert_eq!(shell_name(None), "shell");
    assert_eq!(page(Some("/bin/fish")).model.tabs.len(), 0);
}

#[test]
fn a_shell_spec_carries_the_injected_environment() {
    let v = page(Some("/bin/zsh"));
    let s = v.shell_spec(Path::new("/src/acme"), START_CELLS).unwrap();
    assert_eq!(s.program, PathBuf::from("/bin/zsh"));
    assert!(s.args.is_empty());
    assert_eq!(s.cwd, PathBuf::from("/src/acme"));
    let has = |k: &str, val: &str| s.env.iter().any(|(a, b)| a == k && b == val);
    assert!(has("TERM", "xterm-256color"));
    assert!(has("PATH", "/usr/bin:/bin"));
    assert!(has("HOME", "/home/acme"));
    assert!(has("SHELL", "/bin/zsh"));
    assert_eq!(s.cells, START_CELLS);
    assert!(page(None).shell_spec(Path::new("/"), START_CELLS).is_err());
}

#[test]
fn an_acknowledged_pick_is_stored_through_the_pool() {
    use super::agent::{AgentLink, Out};
    use super::model::{Effect, Header};
    use mono_agents::harness::transcript::replay;
    use mono_agents::harness::{Recorder, Replayed};
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let mut v = page(None);
    let c = ctx(&pool, Path::new("/"));
    let Effect::StartAgent { id, .. } = v.model.start_agent("claude", false) else {
        panic!("an agent start");
    };
    let dir = tempfile::tempdir().unwrap();
    let store = mono_core::store::Store::open(&dir.path().join("db")).unwrap();
    let rec = Recorder::begin(
        &store,
        dir.path(),
        None,
        "fake",
        "",
        time::OffsetDateTime::UNIX_EPOCH,
    )
    .unwrap();
    let (link, _rx) = AgentLink::new();
    v.model
        .agent_ready(id, link, Header::default(), Some(rec.clone()));
    v.model.choose(id, choice::Knob::Model, Some("opus".into()));
    let out = Out::Asked(Ok(()));
    settle(
        &mut v,
        &c,
        vec![Msg::Agent(id, 1, 1, std::time::Instant::now(), out)],
    );
    let got = replay(dir.path(), rec.path(), 1 << 20).unwrap();
    let stored = got
        .iter()
        .any(|r| matches!(r, Replayed::Picks(p) if p.model.as_deref() == Some("opus")));
    assert!(stored, "{got:?}");
}

#[test]
fn without_a_shell_the_new_tab_says_why() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let mut v = page(None);
    settle(&mut v, &ctx(&pool, Path::new("/")), vec![Msg::NewShell]);
    let Kind::Shell(s) = &v.model.tabs[0].kind else {
        panic!()
    };
    assert_eq!(s.error.as_deref(), Some("SHELL is not set"));
}

#[test]
fn a_shell_that_cannot_start_says_why() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let dir = tempfile::tempdir().unwrap();
    let mut v = page(Some("/nonexistent/acme-shell"));
    settle(&mut v, &ctx(&pool, dir.path()), vec![Msg::NewShell]);
    let Kind::Shell(s) = &v.model.tabs[0].kind else {
        panic!()
    };
    assert!(
        s.error
            .as_deref()
            .unwrap()
            .contains("cannot start the shell")
    );
}

#[test]
fn a_started_shell_draws_its_frames_and_closes_when_they_end() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let _ = v.model.new_shell();
    let id = v.model.active.unwrap();
    let (handle, notes) = TermHandle::probe();
    let (tx, frames) = watch::channel(Arc::new(GridSnap::default()));
    tx.send_replace(Arc::new(GridSnap {
        cols: 7,
        ..GridSnap::default()
    }));
    drop(tx);
    let started = term::Started { handle, frames };
    let msgs = drain(v.update(Msg::ShellStarted(id, Ok(Shared::new(started))), &c));
    assert!(matches!(&msgs[..], [Msg::Frame(_, f), Msg::FramesEnded(_)] if f.cols == 7));
    let _ = v.update(msgs[0].clone(), &c);
    let Kind::Shell(s) = &v.model.tabs[0].kind else {
        panic!()
    };
    assert_eq!(s.frame.as_ref().unwrap().cols, 7);
    let _ = v.update(Msg::Key(id, b"x".to_vec()), &c);
    let _ = v.update(Msg::Resize(id, Cells { cols: 9, rows: 2 }), &c);
    assert_eq!(v.cells, Cells { cols: 9, rows: 2 });
    let _ = v.update(msgs[1].clone(), &c);
    assert!(v.model.tabs.is_empty());
    let got: Vec<_> = notes.try_iter().collect();
    assert!(got.contains(&term::Note::Input(b"x".to_vec())));
    assert!(got.contains(&term::Note::Shutdown));
}

#[test]
fn a_start_for_a_closed_or_failed_tab_is_dropped() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let _ = v.update(Msg::NewShell, &c);
    let id = v.model.active.unwrap();
    let shared = Shared::new(term::Started {
        handle: TermHandle::probe().0,
        frames: watch::channel(Arc::new(GridSnap::default())).1,
    });
    let _ = shared.take();
    assert!(drain(v.update(Msg::ShellStarted(id, Ok(shared)), &c)).is_empty());
    let _ = v.update(Msg::ShellStarted(id, Err("boom".into())), &c);
    let _ = v.update(Msg::Close(id), &c);
    let late = Shared::new(term::Started {
        handle: TermHandle::probe().0,
        frames: watch::channel(Arc::new(GridSnap::default())).1,
    });
    assert!(drain(v.update(Msg::ShellStarted(id, Ok(late)), &c)).is_empty());
}

#[test]
fn page_messages_reach_the_model() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    settle(&mut v, &c, vec![Msg::NewShell, Msg::Split(Axis::Row)]);
    assert!(v.model.split.is_some());
    let first = v.model.tabs[0].id;
    settle(
        &mut v,
        &c,
        vec![Msg::Unsplit, Msg::Zoom, Msg::Select(first)],
    );
    assert!(v.zoomed() && v.model.split.is_none());
    assert_eq!(v.model.active, Some(first));
    let frame = Arc::new(GridSnap::default());
    settle(&mut v, &c, vec![Msg::Frame(first, frame)]);
    settle(&mut v, &c, vec![Msg::Focus(Focus::Terminal(first))]);
    assert!(v.terminal_focused());
    assert!(
        drain(v.update(Msg::Copy("sel".into()), &c)).is_empty(),
        "a clipboard action"
    );
    assert!(drain(v.update(Msg::Copy(String::new()), &c)).is_empty());
    settle(
        &mut v,
        &c,
        vec![Msg::Finished(Err("x".into())), Msg::Finished(Ok(true))],
    );
    settle(&mut v, &c, vec![Msg::Stop(first), Msg::Close(first)]);
    assert_eq!(v.model.tabs.len(), 1);
}

fn opened_repo() -> (tempfile::TempDir, Arc<jobs::Session>) {
    let dir = crate::testing::temp_repo();
    let root = dir.path().join("repo");
    let git = crate::testing::isolated_git(&dir.path().join("home"));
    let store = mono_core::store::Store::open(&dir.path().join("mono.db")).unwrap();
    let s = jobs::start(&root, Bus::new(), Some(store), None, git, None).unwrap();
    (dir, s.0)
}

#[test]
fn resolve_with_agent_runs_the_fake_session_to_its_end() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let mut v = page(None);
    let first = drain(v.resolve(&c));
    assert!(matches!(&first[..], [Msg::AgentStarted(_, _, Ok(_), _)]));
    settle(&mut v, &c, first);
    let id = v.model.active.unwrap();
    let a = v.model.agent(id).unwrap();
    assert_eq!(a.state, RunState::Done(true));
    assert!(a.header.model.as_deref().is_some_and(|m| !m.is_empty()));
    assert!(a.header.cost.is_some());
    assert!(a.origin.resolve);
    let heads: Vec<usize> = a
        .page
        .laid
        .rows
        .iter()
        .filter_map(|r| match r {
            Row::Run {
                first, open: false, ..
            } => Some(*first),
            _ => None,
        })
        .collect();
    assert!(!heads.is_empty(), "the work folds under headers");
    let opened = heads.into_iter().map(|h| Msg::ToggleRun(id, h)).collect();
    settle(&mut v, &c, opened);
    let a = v.model.agent(id).unwrap();
    assert!(
        a.page
            .laid
            .rows
            .iter()
            .any(|r| matches!(r, Row::Fold { .. }))
    );
    let list = jobs::with_store(&repo, |s| {
        mono_core::store::sessions::running(s.conn()).unwrap()
    })
    .unwrap();
    assert!(list.is_empty(), "the row was ended");
    let fold = a
        .page
        .laid
        .rows
        .iter()
        .find_map(|r| match r {
            Row::Fold { entry, .. } => Some(*entry),
            _ => None,
        })
        .unwrap();
    assert!(
        a.page
            .laid
            .rows
            .iter()
            .any(|r| matches!(r, Row::Line { text, .. } if text == transcript::HIDDEN_THINKING))
    );
    settle(&mut v, &c, vec![Msg::Toggle(id, fold)]);
    let unfolded = v.model.agent(id).unwrap().page.laid.rows.len();
    assert!(unfolded > a_rows(&v, id, false));
}

#[test]
fn a_send_into_an_ended_session_continues_its_conversation() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let h = fake();
    let mut v = with_profile(SessionView::new(
        "acme",
        page(None).env,
        Arc::new(h.clone()),
        crate::testing::wired(crate::testing::wiring()),
    ));
    let first = drain(v.resolve(&c));
    settle(&mut v, &c, first);
    let id = v.model.active.unwrap();
    let a = v.model.agent(id).unwrap();
    assert!(matches!(a.state, RunState::Done(_)), "{:?}", a.state);
    assert_eq!(
        a.origin.resume_id.as_deref(),
        Some("6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e5f")
    );
    let session = a.session.unwrap();
    let typed = text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new("go on".into())));
    settle(&mut v, &c, vec![Msg::Composer(id, typed), Msg::Send(id)]);
    assert_eq!(v.composer_text(id).unwrap().trim(), "", "sent, so cleared");
    let spawned = h.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 2, "a second run");
    assert_eq!(
        spawned[1].resume.as_deref(),
        Some("6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e5f")
    );
    assert_eq!(spawned[0].resume, None);
    assert_eq!(spawned[1].cwd, spawned[0].cwd, "where it ran");
    let sent = h.sent.lock().unwrap().clone();
    assert!(sent.last().is_some_and(|l| l.contains("go on")), "{sent:?}");
    let a = v.model.agent(id).unwrap();
    assert_eq!(a.session, Some(session), "the same stored session");
    let (entries, _) = a.transcript.input();
    assert!(entries.len() > 2, "the old rows stay");
    let rows = &v.model.agent(id).unwrap().page.laid.rows;
    let said = rows.iter().any(|r| match r {
        Row::Md { segs, .. } => segs.iter().any(|s| s.text.contains("go on")),
        _ => false,
    });
    assert!(said, "the message is in the transcript");
    let stored = jobs::with_store(&repo, |s| {
        mono_core::store::sessions::get(s.conn(), session).unwrap()
    })
    .flatten()
    .unwrap();
    assert!(stored.ended_at.is_some(), "the continued run ended the row");
    let text = crate::testing::read(&stored.transcript_path).unwrap();
    assert!(text.contains("go on"), "appended to its transcript");
}

fn ended_session(c: &Ctx<'_>) -> (SessionView, FakeHarness, TabId) {
    let h = fake();
    let mut v = with_profile(SessionView::new(
        "acme",
        page(None).env,
        Arc::new(h.clone()),
        crate::testing::wired(crate::testing::wiring()),
    ));
    let first = drain(v.resolve(c));
    settle(&mut v, c, first);
    let id = v.model.active.unwrap();
    assert!(v.model.agent(id).unwrap().origin.resume_id.is_some());
    (v, h, id)
}

fn agent_tab(v: &mut SessionView, id: TabId) -> &mut AgentTab {
    let tab = v.model.tabs.iter_mut().find(|t| t.id == id).unwrap();
    let Kind::Agent(a) = &mut tab.kind else {
        panic!("not an agent tab");
    };
    a
}

fn send_text(v: &mut SessionView, c: &Ctx<'_>, id: TabId, text: &str) {
    let typed = text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new(text.into())));
    settle(v, c, vec![Msg::Composer(id, typed), Msg::Send(id)]);
}

#[test]
fn a_second_opinion_runs_the_same_conversation_forked_in_a_new_tab() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let (mut v, h, id) = ended_session(&c);
    let source = v.model.agent(id).unwrap().session;
    settle(&mut v, &c, vec![Msg::SecondOpinion(id)]);
    let fork = v.model.active.unwrap();
    assert_ne!(fork, id, "the fork is the open tab");
    let seen = texts(v.view(Look::DEFAULT), Size::new(1100.0, 700.0));
    assert!(
        !seen
            .iter()
            .any(|(t, _)| t == "no message box for this session"),
        "the fork takes messages: {seen:?}"
    );
    send_text(&mut v, &c, fork, "what would you do instead?");
    let spawned = h.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 2);
    assert_eq!(
        spawned[1].resume,
        v.model.agent(id).unwrap().origin.resume_id
    );
    assert!(spawned[1].fork && !spawned[0].fork);
    assert_eq!(
        (&spawned[1].cwd, &spawned[1].model),
        (&spawned[0].cwd, &spawned[0].model)
    );
    let forked = v.model.agent(fork).unwrap().session;
    assert!(forked.is_some() && forked != source, "its own row");
}

#[test]
fn split_panes_scroll_their_own_transcripts() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let (mut v, _h, id) = ended_session(&c);
    settle(
        &mut v,
        &c,
        vec![Msg::SecondOpinion(id), Msg::Split(Axis::Row)],
    );
    let active = v.model.active.unwrap();
    let (_, other) = v.model.split.expect("split");
    assert_ne!(active, other);
    let port = |offset| Port {
        offset,
        height: 300.0,
        width: 600.0,
        content: 3000.0,
    };
    settle(&mut v, &c, vec![Msg::Scrolled(active, port(0.0))]);
    settle(&mut v, &c, vec![Msg::Scrolled(other, port(900.0))]);
    assert!(
        v.list.offset().abs() < 0.5,
        "the active pane keeps its place"
    );
    settle(&mut v, &c, vec![Msg::Scrolled(active, port(120.0))]);
    assert!(
        (v.split_list.offset() - 900.0).abs() < 0.5,
        "the other keeps its own"
    );
}

#[test]
fn a_session_of_a_removed_worktree_takes_no_message_and_spawns_nothing() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let (mut v, h, id) = ended_session(&c);
    let gone = repo.root.join(".monochrome-worktrees/0a0b0c0d");
    let a = agent_tab(&mut v, id);
    a.origin.cwd = None;
    a.origin.gone = Some(gone);
    assert!(
        !v.model.agent(id).unwrap().sendable(),
        "the composer is off"
    );
    send_text(&mut v, &c, id, "go on");
    let spawned = h.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 1, "no second run: {spawned:?}");
    assert_eq!(
        v.composer_text(id).unwrap().trim(),
        "go on",
        "nothing was taken"
    );
}

#[test]
fn a_continue_into_a_vanished_worktree_stops_as_read_only() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let (mut v, h, id) = ended_session(&c);
    let gone = repo.root.join(".monochrome-worktrees/1a1b1c1d");
    agent_tab(&mut v, id).origin.cwd = Some(gone);
    send_text(&mut v, &c, id, "go on");
    let spawned = h.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 1, "no second run: {spawned:?}");
    let state = &v.model.agent(id).unwrap().state;
    assert_eq!(*state, RunState::Done(false));
    let rows = &v.model.agent(id).unwrap().page.laid.rows;
    let said = rows.iter().any(
        |r| matches!(r, Row::Line { text, .. } if text.contains(super::agent::WORKTREE_DELETED)),
    );
    assert!(said, "a transcript note, not an error");
    assert_eq!(
        v.composer_text(id).unwrap().trim(),
        "go on",
        "the draft is back"
    );
}

fn a_rows(v: &SessionView, id: TabId, current: bool) -> usize {
    let a = v.model.agent(id).unwrap();
    if current {
        return a.page.laid.rows.len();
    }
    let (entries, _) = a.transcript.input();
    transcript::layout(&entries, &transcript::Open::default(), a.page.cols)
        .rows
        .len()
}

#[test]
fn an_agent_without_an_open_repository_fails_visibly() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    assert!(drain(v.resolve(&c)).is_empty());
    let id = v.model.active.unwrap();
    assert!(matches!(
        &v.model.agent(id).unwrap().state,
        RunState::Failed(w) if w.contains("not open")
    ));
    let _ = v.update(
        Msg::AgentStarted(id, 0, Err("late".into()), Instant::now()),
        &c,
    );
    assert!(matches!(
        &v.model.agent(id).unwrap().state,
        RunState::Failed(_)
    ));
}

#[test]
fn an_agent_start_for_a_closed_tab_ends_the_session() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let mut v = page(None);
    let started = drain(v.resolve(&c));
    let id = v.model.active.unwrap();
    let _ = v.update(Msg::Close(id), &c);
    let ended = drain(v.update(started[0].clone(), &c));
    assert!(matches!(&ended[..], [Msg::Finished(Ok(true))]), "{ended:?}");
    assert!(running_rows(&repo).is_empty(), "the row was ended");
    let Msg::AgentStarted(_, _, Ok(shared), at) = &started[0] else {
        panic!()
    };
    assert!(drain(v.update(Msg::AgentStarted(id, 0, Ok(shared.clone()), *at), &c)).is_empty());
}

#[test]
fn scrolling_the_transcript_rewraps_it_at_the_new_width() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = transcript_page();
    let id = v.model.active.unwrap();
    let el = v.view(Look::DEFAULT);
    let got = crate::testing::scroll(el, Size::new(500.0, 360.0), iced::Point::new(200.0, 160.0));
    let scrolled: Vec<Msg> = got
        .into_iter()
        .filter(|m| matches!(m, Msg::Scrolled(..)))
        .collect();
    assert!(!scrolled.is_empty());
    settle(&mut v, &c, scrolled);
    let a = v.model.agent(id).unwrap();
    assert!(a.page.cols < transcript::DEFAULT_COLS);
    assert!(a.page.laid.rows.len() >= 3);
}

fn redrawn(el: Element<'_, Msg>, size: Size) -> Vec<Msg> {
    let mut ui = iced_test::Simulator::with_size(iced::Settings::default(), size, el);
    let _ = ui.simulate([iced::Event::Window(iced::window::Event::RedrawRequested(
        Instant::now(),
    ))]);
    ui.into_messages()
        .filter(|m| matches!(m, Msg::Scrolled(..)))
        .collect()
}

fn short_tab(v: &mut SessionView) -> TabId {
    let events = vec![SessionEvent::Text {
        text: "cd into the dev checkout and list it".into(),
    }];
    v.seat_agent(Header::default(), None, events)
}

#[test]
fn a_new_session_lays_its_transcript_at_the_pane_width_from_the_start() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let size = Size::new(1900.0, 900.0);
    let mut v = page(None);
    let first = short_tab(&mut v);
    let _ = v.shown_after(None);
    let got = redrawn(v.view(Look::DEFAULT), size);
    settle(&mut v, &c, got);
    let wide = v.model.agent(first).unwrap().page.cols;
    assert!(wide > transcript::DEFAULT_COLS, "{wide}");
    let a = long_tab(&mut v, 200);
    let _ = v.shown_after(Some(first));
    let got = crate::testing::scroll(v.view(Look::DEFAULT), size, iced::Point::new(900.0, 400.0));
    settle(&mut v, &c, got);
    let long = v.model.agent(a).unwrap().page.cols;
    assert!(
        long > transcript::DEFAULT_COLS && wide - long <= 1,
        "{long} beside {wide}"
    );
    let b = short_tab(&mut v);
    let _ = v.shown_after(Some(a));
    assert_eq!(v.model.active, Some(b));
    let got = redrawn(v.view(Look::DEFAULT), size);
    settle(&mut v, &c, got);
    assert_eq!(v.model.agent(b).unwrap().page.cols, wide);
}

fn transcript_page() -> SessionView {
    let mut v = page(None);
    let header = Header {
        task: Some("ENG-1 Make the widget resolve its conflicts".into()),
        workstream: Some("feat/widget".into()),
        started: Some(Instant::now()),
        ..Header::default()
    };
    let mut events: Vec<SessionEvent> = FIXTURE.lines().filter_map(parse_line).collect();
    events.push(SessionEvent::Diff {
        path: "src/widget.rs".into(),
        hunks: vec![mono_agents::harness::Hunk {
            old_start: 1,
            old_lines: 1,
            new_start: 1,
            new_lines: 1,
            lines: vec!["-old line".into(), "+new line".into()],
        }],
    });
    events.push(SessionEvent::Error {
        message: "a redacted failure".into(),
    });
    let _ = v.seat_agent(header, None, events);
    v
}

fn texts(el: Element<'_, Msg>, size: Size) -> Vec<(String, Rectangle)> {
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
    let mut seen = Vec::new();
    let _ = ui.find(|c: Candidate<'_>| {
        if let Candidate::Text {
            content,
            visible_bounds: Some(shown),
            ..
        } = c
            && !content.trim().is_empty()
        {
            seen.push((content.to_owned(), shown));
        }
        None::<Target>
    });
    seen
}

use iced::Element;

const SCENES: [(f32, f32); 4] = [(13.0, 640.0), (16.0, 640.0), (13.0, 1100.0), (16.0, 1100.0)];

fn look(ui: f32) -> Look {
    Look {
        ui,
        mono: ui + 1.0,
        ..Look::DEFAULT
    }
}

fn sane(seen: &[(String, Rectangle)], size: Size, what: &str) {
    let window = Rectangle::new(iced::Point::ORIGIN, size);
    for (t, r) in seen {
        assert!(
            inside(*r, window),
            "{what}: {t:?} at {r:?} leaves the window"
        );
    }
    let rects: Vec<Rectangle> = seen.iter().map(|(_, r)| *r).collect();
    if let Some((a, b)) = first_overlap(&rects) {
        panic!("{what}: {:?} overlaps {:?}", seen[a], seen[b]);
    }
}

#[test]
fn scene_an_empty_page_says_how_to_start() {
    for (ui, w) in SCENES {
        let mut v = page(None);
        v.follow(look(ui));
        let size = Size::new(w, 400.0);
        let seen = texts(v.view(look(ui)), size);
        sane(&seen, size, &format!("empty {ui} {w}"));
        assert!(seen.iter().any(|(t, _)| t.starts_with("no terminal yet")));
        let plus = ph(Ui::Plus);
        assert!(seen.iter().any(|(t, _)| *t == plus), "the new shell button");
    }
}

#[test]
fn scene_a_fake_transcript_lays_out_without_overlap() {
    for (ui, w) in SCENES {
        let mut v = transcript_page();
        v.follow(look(ui));
        let size = Size::new(w, 700.0);
        let seen = texts(v.view(look(ui)), size);
        let what = format!("transcript {ui} {w}");
        sane(&seen, size, &what);
        let has = |p: &str| seen.iter().any(|(t, _)| t.contains(p));
        assert!(has("acme — fake"), "{what}: the tab");
        assert!(has("Thinking"), "{what}: a folded thinking block");
        assert!(has("working…"), "{what}: the state");
        assert!(has(&ph(Ui::Stop)), "{what}: the stop button");
        assert!(has(&ph(Ui::PaperPlaneRight)), "{what}: the send button");
        assert!(!has("ENG-1"), "{what}: the task is not drawn");
        let model = v
            .model
            .agent(v.model.active.unwrap())
            .unwrap()
            .header
            .model
            .clone();
        let model = model.expect("Started names the model");
        assert!(
            has(&model),
            "{what}: the model from Started, in the composer"
        );
    }
}

fn finished_events() -> Vec<SessionEvent> {
    let mut turns = mono_agents::harness::claude::Turns::default();
    FIXTURE
        .lines()
        .filter_map(|l| turns.events(l))
        .flatten()
        .collect()
}

#[test]
fn scene_a_finished_session_body_has_no_cost_or_done_line() {
    for ui in [13.0, 16.0] {
        let mut v = page(None);
        let header = super::model::Header {
            task: Some("ENG-1 Fix the widget".into()),
            ..super::model::Header::default()
        };
        let id = v.seat_agent(header, None, finished_events());
        v.follow(look(ui));
        let size = Size::new(1100.0, 700.0);
        let seen = texts(v.view(look(ui)), size);
        let what = format!("finished {ui}");
        sane(&seen, size, &what);
        let a = v.model.agent(id).unwrap();
        assert_eq!(a.state, RunState::Done(true), "{what}");
        let meta = view::header_meta(&a.header, None);
        let cost = transcript::dollars(a.header.cost.expect("the result's cost"));
        assert_eq!(meta[0], cost, "{what}: the header keeps the run cost");
        let count = |p: &str| seen.iter().filter(|(t, _)| t == p).count();
        for label in &meta {
            assert_eq!(count(label), 1, "{what}: {label} once, in the header");
        }
        assert_eq!(count("done"), 1, "{what}: the header's state only");
        assert_eq!(count("failed"), 0, "{what}");
        assert!(
            !seen.iter().any(|(t, _)| t.starts_with("cost ")),
            "{what}: no cost row"
        );
    }
}

#[test]
fn scene_a_split_and_a_shell_error_fit() {
    for (ui, w) in SCENES {
        let rt = runtime();
        let pool = Pool::new(rt.handle().clone());
        let mut v = transcript_page();
        v.follow(look(ui));
        let c = ctx(&pool, Path::new("/"));
        settle(&mut v, &c, vec![Msg::Split(Axis::Row)]);
        let size = Size::new(w, 500.0);
        let seen = texts(v.view(look(ui)), size);
        sane(&seen, size, &format!("split {ui} {w}"));
        assert!(seen.iter().any(|(t, _)| t == "SHELL is not set"));
        settle(&mut v, &c, vec![Msg::Split(Axis::Column)]);
    }
}

const ASK: &str = include_str!("../../../../../tests/fixtures/claude/permission-ask.jsonl");

fn asked(command: Option<&str>) -> SessionEvent {
    let mut e = ASK
        .lines()
        .filter_map(parse_line)
        .find(|e| e.kind() == mono_agents::harness::EventKind::PermissionAsked)
        .unwrap();
    if let (SessionEvent::PermissionAsked(a), Some(c)) = (&mut e, command) {
        a.input["command"] = c.into();
    }
    e
}

fn asking_page(command: Option<&str>) -> (SessionView, model::TabId) {
    seated(vec![asked(command)])
}

fn seated(events: Vec<SessionEvent>) -> (SessionView, model::TabId) {
    seated_in(events, crate::testing::wiring())
}

fn seated_in(events: Vec<SessionEvent>, wiring: AgentWiring) -> (SessionView, model::TabId) {
    let mut v = page_wired(None, wiring);
    let id = v.seat_agent(Header::default(), None, events);
    v.model.age_asks(id, model::ARM * 2);
    (v, id)
}

fn asked_input(input: serde_json::Value) -> SessionEvent {
    let mut e = asked(None);
    if let SessionEvent::PermissionAsked(a) = &mut e {
        a.input = input;
    }
    e
}

fn click(v: &SessionView, label: &str) -> Vec<Msg> {
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    ui.click(label).unwrap();
    ui.into_messages().collect()
}

#[test]
fn an_empty_approval_slot_draws_nothing_and_a_card_draws() {
    assert!(view::approval(Look::DEFAULT, 1, None).is_none());
    let (v, id) = asking_page(None);
    let card = v
        .model
        .agent(id)
        .unwrap()
        .asks
        .approval
        .front()
        .cloned()
        .unwrap();
    let el = view::approval(Look::DEFAULT, id, Some(&card)).unwrap();
    let seen = texts(el, Size::new(400.0, 300.0));
    assert!(seen.iter().any(|(t, _)| t == "Bash asks for permission"));
    assert!(seen.iter().any(|(t, _)| t == "touch marker.txt"));
}

fn pixels(el: Element<'_, Msg>, size: Size) -> (Vec<u8>, usize) {
    let dir = tempfile::tempdir().unwrap();
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
    ui.snapshot(&iced::Theme::Dark)
        .unwrap()
        .matches_image(dir.path().join("s.png"))
        .unwrap();
    let written = dir.path().read_dir().unwrap().next().unwrap().unwrap();
    let file = std::fs::File::open(written.path()).unwrap();
    let mut reader = png::Decoder::new(std::io::BufReader::new(file))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    (buf, info.width as usize)
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "pixel arithmetic of a test, whole small numbers"
)]
fn inked(shot: &(Vec<u8>, usize), scale: f32, inside: Rectangle, rgb: u32) -> usize {
    let (buf, width) = shot;
    let want = &rgb.to_be_bytes()[1..];
    let (x0, x1) = (
        (inside.x * scale) as usize,
        ((inside.x + inside.width) * scale) as usize,
    );
    let (y0, y1) = (
        (inside.y * scale) as usize,
        ((inside.y + inside.height) * scale) as usize,
    );
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (y * width + x) * 4))
        .filter(|i| buf[*i..*i + 3] == *want)
        .count()
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "pixel arithmetic of a test, whole small numbers"
)]
#[test]
fn the_card_draws_each_detail_line_in_its_own_tone() {
    let (v, id) = asking_page(None);
    let mut card = v
        .model
        .agent(id)
        .unwrap()
        .asks
        .approval
        .front()
        .cloned()
        .unwrap();
    assert!(
        card.details
            .iter()
            .all(|d| d.text.starts_with("suggests: "))
    );
    card.details = vec![
        model::Detail::muted("quiet line of the card".into()),
        model::Detail {
            text: "loud line of the card".into(),
            tone: model::Tone::Alert,
        },
    ];
    let size = Size::new(400.0, 400.0);
    let (_, seen) = card_texts(
        view::approval(Look::DEFAULT, id, Some(&card)).unwrap(),
        size,
    );
    let at = |t: &str| seen.iter().find(|(s, ..)| s == t).unwrap().2;
    let shot = pixels(
        view::approval(Look::DEFAULT, id, Some(&card)).unwrap(),
        size,
    );
    let scale = (shot.1 as f32 / size.width).round();
    let (muted, red) = (crate::theme::TEXT_MUTED, crate::theme::REMOVED);
    let (quiet, loud) = (at("quiet line of the card"), at("loud line of the card"));
    assert!(
        inked(&shot, scale, quiet, muted) > 0,
        "the muted line is muted"
    );
    assert_eq!(inked(&shot, scale, quiet, red), 0);
    assert!(inked(&shot, scale, loud, red) > 0, "the alert line is red");
    assert_eq!(inked(&shot, scale, loud, muted), 0);
}

#[test]
fn the_cards_allow_and_deny_press_their_answer() {
    let (v, id) = asking_page(None);
    for (label, allowed) in [(view::PERMIT_ALLOW, true), (view::PERMIT_DENY, false)] {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        ui.click(label).unwrap();
        let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
        let want = format!("Permit({id}, 1, \"id_0012\", {allowed})");
        assert!(sent.contains(&want), "{label}: {sent:?}");
    }
}

#[test]
fn while_an_ask_waits_send_is_off_and_says_why() {
    let (v, id) = asking_page(None);
    assert_eq!(view::send_tip(v.model.agent(id).unwrap()), view::ASK_TIP);
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    ui.click(ph(Ui::PaperPlaneRight).as_str()).unwrap();
    let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(!sent.iter().any(|m| m.starts_with("Send(")), "{sent:?}");
}

#[test]
fn an_answer_through_the_page_reaches_the_link_and_the_transcript() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let (mut v, id) = asking_page(None);
    settle(
        &mut v,
        &c,
        vec![Msg::Permit(id, 1, "id_0012".into(), false)],
    );
    let answered = Msg::Agent(id, 1, 2, Instant::now(), Out::Answered(Ok(())));
    settle(&mut v, &c, vec![answered]);
    let a = v.model.agent(id).unwrap();
    assert!(a.asks.approval.is_empty() && a.sendable());
    let rows: Vec<String> = (0..a.page.laid.rows.len())
        .map(|ix| transcript::row_text(&a.page.laid, ix))
        .collect();
    assert!(
        rows.iter().any(|r| r == "denied by the engineer"),
        "{rows:?}"
    );
    assert!(
        rows.iter()
            .any(|r| r == "Bash asks for permission: touch marker.txt")
    );
}

#[test]
fn a_double_click_on_allow_answers_one_ask_only() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut b = asked(None);
    if let SessionEvent::PermissionAsked(a) = &mut b {
        a.request_id = "id_0013".into();
    }
    let (mut v, id) = seated(vec![asked(None), b]);
    let mut rx = v.model.relink(id);
    let first = click(&v, view::PERMIT_ALLOW);
    settle(&mut v, &c, first);
    let second = click(&v, view::PERMIT_ALLOW);
    let want = format!("Permit({id}, 1, \"id_0013\", true)");
    assert!(
        second.iter().any(|m| format!("{m:?}") == want),
        "{second:?}"
    );
    settle(&mut v, &c, second);
    let answers: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert_eq!(answers.len(), 1, "{answers:?}");
    let a = v.model.agent(id).unwrap();
    assert_eq!(a.asks.approval.front().unwrap().request_id, "id_0013");
    let waiting = a.transcript.input().0.iter().any(|e| {
        matches!(&**e,
        transcript::Entry::Ask { request_id, state: transcript::AskState::Waiting, .. }
            if request_id == "id_0013")
    });
    assert!(waiting, "card B still waits");
}

#[test]
fn scene_a_huge_input_keeps_the_answers_in_the_window() {
    let pad = "x".repeat(40);
    let content = (0..400).fold(String::new(), |mut out, i| {
        let _ = writeln!(out, "line {i} {pad}");
        out
    });
    assert!(content.len() > 19_000);
    let input = serde_json::json!({"file_path": "/home/acme/project/big.txt", "content": content});
    for (ui, w) in [(13.0, 360.0), (16.0, 360.0), (13.0, 640.0), (16.0, 640.0)] {
        let (mut v, _) = seated(vec![asked_input(input.clone())]);
        v.follow(look(ui));
        let size = Size::new(w, 500.0);
        let seen = texts(v.view(look(ui)), size);
        let what = format!("huge {ui} {w}");
        sane(&seen, size, &what);
        for label in [view::PERMIT_ALLOW, view::PERMIT_DENY, view::FULL_INPUT] {
            assert!(
                seen.iter().any(|(t, _)| t == label),
                "{what}: {label} in {seen:?}"
            );
        }
    }
}

#[test]
fn scene_an_approval_card_wraps_its_input_and_keeps_its_answers() {
    let long = format!("printf '%s' {} > out.txt", "word ".repeat(60));
    let mut scenes: Vec<(f32, f32)> = SCENES.to_vec();
    scenes.extend([(13.0, 360.0), (16.0, 360.0)]);
    for (ui, w) in scenes {
        let (mut v, _) = asking_page(Some(&long));
        v.follow(look(ui));
        let size = Size::new(w, 900.0);
        let seen = texts(v.view(look(ui)), size);
        let what = format!("ask {ui} {w}");
        sane(&seen, size, &what);
        let at = |t: &str| seen.iter().find(|(s, _)| s == t).map(|(_, r)| *r);
        let input = at(&long).unwrap_or_else(|| panic!("{what}: the input in {seen:?}"));
        assert!(
            input.height > look(ui).mono * 2.0,
            "{what}: the input wraps"
        );
        for label in [
            "Bash asks for permission",
            view::PERMIT_ALLOW,
            view::PERMIT_DENY,
        ] {
            assert!(at(label).is_some(), "{what}: {label}");
        }
        let allow = at(view::PERMIT_ALLOW).unwrap();
        assert!(
            allow.y > input.y + input.height,
            "{what}: answers below the input"
        );
    }
}

#[test]
fn a_running_agent_page_draws_a_shell_grid_and_a_composer() {
    let mut v = transcript_page();
    let c_shell = v.model.new_shell();
    let model::Effect::StartShell(sid) = c_shell else {
        panic!()
    };
    assert!(v.model.shell_ready(sid, Arc::new(TermHandle::probe().0)));
    let _ = v.model.frame(
        sid,
        Arc::new(GridSnap {
            cols: 3,
            rows: 1,
            runs: vec![vec![]],
            cells: vec![vec![' '; 3]],
            ..GridSnap::default()
        }),
    );
    v.model.split(Axis::Column);
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        Size::new(900.0, 700.0),
        v.view(Look::DEFAULT),
    );
    assert!(ui.find(ph(Ui::PaperPlaneRight).as_str()).is_ok());
}

#[test]
#[allow(clippy::cast_precision_loss, reason = "short labels")]
fn the_header_drops_whole_meta_labels_from_the_end() {
    let w = |s: &str| s.chars().count() as f32;
    let meta: Vec<String> = ["on feat", "36k", "$0.1000"].map(String::from).to_vec();
    assert_eq!(
        view::fit_meta(&meta, 100.0, &w),
        "on feat · 36k · $0.1000",
        "whole when it fits"
    );
    assert_eq!(
        view::fit_meta(&meta, 13.0, &w),
        "on feat · 36k",
        "the last label goes first"
    );
    assert_eq!(view::fit_meta(&meta, 7.0, &w), "on feat");
    let cut = view::fit_meta(&meta, 4.0, &w);
    assert!(
        cut.ends_with('…') && w(&cut) <= 4.0,
        "only then is the first cut: {cut}"
    );
    assert_eq!(view::fit_meta(&[], 10.0, &w), "");
}

#[test]
fn the_header_names_neither_the_tab_nor_the_task() {
    let mut v = page(None);
    let h = Header {
        task: Some("ENG-1 Fix the widget".into()),
        ..Header::default()
    };
    let id = v.seat_agent(h, None, Vec::new());
    let title = v.model.tab(id).unwrap().title.clone();
    let l = Look::DEFAULT;
    let mut ui = crate::testing::simulator(v.view(l));
    assert!(
        ui.find("ENG-1 Fix the widget").is_err(),
        "no task in the header"
    );
    assert_ne!(title, "ENG-1 Fix the widget");
    assert!(ui.find(title.as_str()).is_ok(), "the tab keeps the name");
}

#[test]
fn header_absorbs_context_and_limits_and_leaves_them_to_the_status_bar() {
    use mono_agents::limits::{Limits, Window};
    let mut h = Header::default();
    h.absorb(&SessionEvent::Context {
        used: Some(36_760),
        window: None,
    });
    h.absorb(&SessionEvent::Context {
        used: None,
        window: Some(1_000_000),
    });
    let window = |name: &str, used| Window {
        name: name.into(),
        used: Some(used),
        resets_at: None,
    };
    let mut limits = Limits {
        windows: vec![window("five_hour", 47.0), window("seven_day", 8.0)],
        limited: false,
        refused: None,
    };
    h.absorb(&SessionEvent::Limits(limits.clone()));
    h.absorb(&SessionEvent::Text { text: "x".into() });
    assert_eq!((h.context, h.window), (Some(36_760), Some(1_000_000)));
    assert!(
        view::header_meta(&h, None).is_empty(),
        "D1: no ctx, no limits"
    );
    limits.limited = true;
    h.absorb(&SessionEvent::Limits(limits));
    h.window = None;
    assert!(view::header_meta(&h, None).is_empty());
    assert!(h.limits.as_ref().is_some_and(|l| l.limited));
}

#[test]
fn a_worktree_count_follows_the_workstream_and_a_fresh_start_names_its_branch() {
    let h = Header {
        workstream: Some("feat".into()),
        changed: Some(23),
        ..Header::default()
    };
    assert_eq!(view::header_meta(&h, None), ["on feat", "23 changed"]);
    let branch = Some("mc/0a0b0c0d");
    let title = fresh_title(true, None, branch);
    assert_eq!(title.as_deref(), Some("Session on mc/0a0b0c0d"));
    let task = fresh_title(true, Some("ENG-1 Fix"), branch);
    assert_eq!(task.as_deref(), Some("ENG-1 Fix"), "a task wins");
    assert_eq!(fresh_title(false, Some("ENG-1 Fix"), branch), None);
    assert_eq!(
        fresh_title(true, None, None),
        None,
        "detached keeps its title"
    );
}

#[test]
fn header_fields_tones_and_states_read_as_words() {
    let t = Instant::now();
    let h = Header {
        task: Some("ENG-1 Fix".into()),
        workstream: Some("feat".into()),
        model: Some("m".into()),
        cost: Some(0.25),
        started: Some(t),
        last: Some(t + std::time::Duration::from_secs(3)),
        ..Header::default()
    };
    assert_eq!(
        view::header_meta(&h, None),
        ["on feat", "$0.2500", "3s"],
        "the task is the title and the model the composer's tag"
    );
    let later = t + std::time::Duration::from_secs(61);
    assert_eq!(view::header_meta(&h, Some(later))[2], "1m 01s");
    assert!(view::header_meta(&Header::default(), None).is_empty());
    for s in [
        RunState::Starting,
        RunState::Running,
        RunState::Done(true),
        RunState::Done(false),
        RunState::Stopped,
        RunState::Failed("x".into()),
    ] {
        assert!(!view::state_word(Look::DEFAULT, &s).0.is_empty());
    }
    for tone in [
        Tone::Plain,
        Tone::Muted,
        Tone::Thinking,
        Tone::Error,
        Tone::Good,
        Tone::Bad,
        Tone::User,
    ] {
        assert_ne!(view::tone(Look::DEFAULT, tone), 0);
    }
    assert_eq!(view::tone(Look::DEFAULT, Tone::Error), crate::theme::ERROR);
    assert!(view::columns(Look::DEFAULT, 500.0) > 10);
}

#[test]
fn ctrl_enter_sends_and_other_keys_edit() {
    use iced::keyboard::{Key, Modifiers, key::Named};
    use iced::widget::text_editor::{Binding, KeyPress, Status};
    let kp = |key: Key, modifiers| KeyPress {
        key: key.clone(),
        modified_key: key,
        physical_key: iced::keyboard::key::Physical::Unidentified(
            iced::keyboard::key::NativeCode::Unidentified,
        ),
        modifiers,
        text: None,
        status: Status::Focused { is_hovered: false },
    };
    let enter = Key::Named(Named::Enter);
    assert!(matches!(
        view::composer_keys(4, false, kp(enter.clone(), Modifiers::COMMAND)),
        Some(Binding::Custom(Msg::Send(4)))
    ));
    assert!(matches!(
        view::composer_keys(4, false, kp(enter.clone(), Modifiers::empty())),
        Some(Binding::Enter)
    ));
    let tab = Key::Named(Named::Tab);
    for (key, want) in [
        (enter, slash::Act::Accept),
        (tab, slash::Act::Accept),
        (Key::Named(Named::ArrowDown), slash::Act::Move(1)),
        (Key::Named(Named::ArrowUp), slash::Act::Move(-1)),
        (Key::Named(Named::Escape), slash::Act::Close),
    ] {
        let got = view::composer_keys(4, true, kp(key.clone(), Modifiers::empty()));
        assert!(
            matches!(got, Some(Binding::Custom(Msg::Slash(4, ref a))) if *a == want),
            "{key:?}"
        );
    }
}

#[test]
fn ctrl_insert_in_the_composer_copies_like_ctrl_c() {
    use iced::keyboard::{Key, Modifiers, key::Named};
    use iced::widget::text_editor::{Binding, KeyPress, Status};
    let kp = |modifiers| KeyPress {
        key: Key::Named(Named::Insert),
        modified_key: Key::Named(Named::Insert),
        physical_key: iced::keyboard::key::Physical::Unidentified(
            iced::keyboard::key::NativeCode::Unidentified,
        ),
        modifiers,
        text: None,
        status: Status::Focused { is_hovered: false },
    };
    assert!(matches!(
        view::composer_keys(4, false, kp(Modifiers::CTRL)),
        Some(Binding::Copy)
    ));
    assert!(!matches!(
        view::composer_keys(4, false, kp(Modifiers::CTRL | Modifiers::SHIFT)),
        Some(Binding::Copy)
    ));
}

#[test]
fn shift_insert_in_the_composer_pastes_like_ctrl_v() {
    use iced::keyboard::{Key, Modifiers, key::Named};
    use iced::widget::text_editor::{Binding, KeyPress, Status};
    let kp = |modifiers| KeyPress {
        key: Key::Named(Named::Insert),
        modified_key: Key::Named(Named::Insert),
        physical_key: iced::keyboard::key::Physical::Unidentified(
            iced::keyboard::key::NativeCode::Unidentified,
        ),
        modifiers,
        text: None,
        status: Status::Focused { is_hovered: false },
    };
    assert!(matches!(
        view::composer_keys(4, false, kp(Modifiers::SHIFT)),
        Some(Binding::Custom(Msg::Paste(4)))
    ));
    assert!(!matches!(
        view::composer_keys(4, false, kp(Modifiers::empty())),
        Some(Binding::Custom(Msg::Paste(_)))
    ));
}

#[test]
fn another_tab_and_back_keeps_the_transcripts_place() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let agent = long_tab(&mut v, 300);
    let _ = v.restore();
    assert!(v.transcript_at().1, "it opens at its end");
    let el = v.view(Look::DEFAULT);
    let got = crate::testing::scroll(el, Size::new(500.0, 400.0), iced::Point::new(200.0, 180.0));
    let n = got.len();
    for m in got {
        let _ = v.update(m, &c);
    }
    let (read, follows) = v.transcript_at();
    let end = end_of(&v, agent);
    assert!(
        read > 0.0 && read < end && !follows,
        "{n} reports: {read} of {end}"
    );
    let _ = v.update(Msg::NewShell, &c);
    let _ = v.update(Msg::Select(agent), &c);
    assert!((v.list.offset() - read).abs() < f32::EPSILON, "not the top");
}

fn running_rows(repo: &Arc<jobs::Session>) -> Vec<mono_core::domain::Session> {
    jobs::with_store(repo, |s| {
        mono_core::store::sessions::running(s.conn()).unwrap()
    })
    .unwrap()
}

#[test]
fn a_stopped_starting_agent_ends_its_row_when_the_start_lands() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: None,
        gate: None,
        dirty_buffers: false,
    };
    let mut v = page(None);
    let started = drain(v.resolve(&c));
    let id = v.model.active.unwrap();
    assert!(
        drain(v.update(Msg::Stop(id), &c)).is_empty(),
        "nothing recorded yet"
    );
    assert_eq!(running_rows(&repo).len(), 1);
    let ended = drain(v.update(started[0].clone(), &c));
    assert!(matches!(&ended[..], [Msg::Finished(Ok(true))]), "{ended:?}");
    assert!(running_rows(&repo).is_empty());
}

#[test]
fn a_row_ends_through_the_db_when_no_repository_is_open() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("mono.db");
    let store = mono_core::store::Store::open(&db).unwrap();
    let t0 = time::OffsetDateTime::UNIX_EPOCH;
    let rec =
        mono_agents::harness::Recorder::begin(&store, dir.path(), None, "fake", "", t0).unwrap();
    let mut c = ctx(&pool, Path::new("/"));
    let got = drain(end_task(
        &c,
        ties(&c),
        rec.clone(),
        Some("m".into()),
        "stopped",
        || (),
    ));
    assert!(
        matches!(&got[..], [Msg::Finished(Err(_))]),
        "no store at all"
    );
    c.db = Some(db);
    let got = drain(end_task(
        &c,
        ties(&c),
        rec.clone(),
        Some("m".into()),
        "stopped",
        || (),
    ));
    assert!(matches!(&got[..], [Msg::Finished(Ok(true))]), "{got:?}");
    let row = mono_core::store::sessions::get(store.conn(), rec.id())
        .unwrap()
        .unwrap();
    assert!(row.ended_at.is_some());
    assert_eq!(row.model, "m");
    let text = crate::testing::read(rec.path()).unwrap();
    assert!(text.contains(r#""outcome":"stopped""#));
    c.db = Some(dir.path().join("missing/dir/mono.db"));
    let got = drain(end_task(&c, ties(&c), rec, None, "ended", || ()));
    assert!(matches!(&got[..], [Msg::Finished(Err(_))]));
}

fn stubborn_shell(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join("stubborn-shell");
    crate::testing::put(&p, "#!/bin/sh\ntrap '' HUP\nwhile :; do sleep 1; done\n");
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn gone_soon(pid: u32) -> bool {
    let until = Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let gone = crate::testing::proc_state(pid).is_none_or(|s| s.starts_with('Z'));
        if gone || Instant::now() > until {
            return gone;
        }
        let (_tx, rx) = std::sync::mpsc::channel::<()>();
        let _ = rx.recv_timeout(std::time::Duration::from_millis(20));
    }
}

fn started_shell(v: &mut SessionView, c: &Ctx<'_>) -> (TabId, Arc<TermHandle>) {
    let started = drain(v.update(Msg::NewShell, c));
    let id = v.model.active.unwrap();
    assert!(
        matches!(&started[..], [Msg::ShellStarted(_, Ok(_))]),
        "{started:?}"
    );
    let _frames = v.update(started[0].clone(), c);
    let Kind::Shell(s) = &v.model.tab(id).unwrap().kind else {
        panic!()
    };
    (id, s.handle.clone().unwrap())
}

#[test]
fn closing_a_tab_or_quitting_ends_a_shell_that_ignores_hangup() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let dir = tempfile::tempdir().unwrap();
    let sh = stubborn_shell(dir.path());
    let c = ctx(&pool, dir.path());
    let mut v = page(Some(sh.to_str().unwrap()));
    let (id, h) = started_shell(&mut v, &c);
    let pid = h.pid().unwrap();
    assert!(!gone_soon_now(pid));
    let _ = v.update(Msg::Close(id), &c);
    assert!(h.ended().wait(term::END_LIMIT), "the terminal ended");
    assert!(gone_soon(pid), "the shell is gone");
    let (_, h) = started_shell(&mut v, &c);
    let pid = h.pid().unwrap();
    let ends = v.end_all();
    assert_eq!(ends.len(), 1);
    assert!(ends[0].wait(term::END_LIMIT));
    assert!(gone_soon(pid), "quit ends it too");
}

fn gone_soon_now(pid: u32) -> bool {
    crate::testing::proc_state(pid).is_none()
}

#[test]
fn the_composer_reports_typing_and_a_full_page_draws() {
    let mut v = transcript_page();
    let size = Size::new(1100.0, 800.0);
    let mut ui =
        iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(Look::DEFAULT));
    let bounds = ui.find(ph(Ui::PaperPlaneRight).as_str()).unwrap().bounds();
    ui.point_at(iced::Point::new(
        bounds.x - 200.0,
        bounds.y - 3.0 * bounds.height,
    ));
    ui.simulate(iced_test::simulator::click());
    ui.typewrite("q");
    let sent: Vec<Msg> = ui.into_messages().collect();
    assert!(
        sent.iter().any(|m| matches!(m, Msg::Composer(..))),
        "{}",
        sent.len()
    );
    let id = v.model.active.unwrap();
    for t in &mut v.model.tabs {
        if let Kind::Agent(a) = &mut t.kind {
            a.asks.approval.push_back(model::ApprovalCard {
                question: false,
                run: 1,
                request_id: "id_1".into(),
                tool: "Run deploy?".into(),
                tool_name: "Run deploy?".into(),
                summary: String::new(),
                input: "deploy --prod".into(),
                cut: false,
                description: String::new(),
                front_since: None,
                details: Vec::new(),
                gate: None,
            });
        }
    }
    let model::Effect::StartShell(sid) = v.model.new_shell() else {
        panic!()
    };
    assert!(v.model.shell_ready(sid, Arc::new(TermHandle::probe().0)));
    v.model.split(Axis::Row);
    assert_ne!(v.model.active, Some(id));
    let mut ui =
        iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(Look::DEFAULT));
    assert!(ui.find("Run deploy? asks for permission").is_ok());
    assert!(ui.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
}

#[test]
fn a_pool_that_is_gone_ends_the_session_jobs_in_their_own_words() {
    let live = runtime();
    let (dir, repo) = opened_repo();
    let store = mono_core::store::Store::open(&dir.path().join("mono.db")).unwrap();
    let t0 = time::OffsetDateTime::UNIX_EPOCH;
    let rec =
        mono_agents::harness::Recorder::begin(&store, dir.path(), None, "fake", "", t0).unwrap();
    let handle = live.handle().clone();
    drop(live);
    let pool = Pool::new(handle);
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: None,
        gate: None,
        dirty_buffers: false,
    };
    let mut v = page(Some("/bin/sh"));
    let _ = v.model.new_shell();
    let id = v.model.active.unwrap();
    let got = drain(v.effect(model::Effect::StartShell(id), &c));
    assert!(
        matches!(&got[..], [Msg::ShellStarted(_, Err(e))] if e.contains("lost")),
        "{got:?}"
    );
    let got = drain(v.effect(model::Effect::StartAgent { id, resolve: false }, &c));
    assert!(
        matches!(&got[..], [Msg::AgentStarted(_, _, Err(e), _)] if e.contains("lost")),
        "{got:?}"
    );
    let got = drain(end_task(&c, ties(&c), rec, None, "ended", || ()));
    assert!(
        matches!(&got[..], [Msg::Finished(Err(e))] if e.contains("lost")),
        "{got:?}"
    );
}

#[test]
fn a_prompted_agent_is_titled_and_holds_its_prompt_unsent() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let _ = drain(v.start_prompted(&c, "ENG-1 Fix the widget".into(), "Work on this"));
    let id = v.model.active.unwrap();
    assert_eq!(v.model.tab(id).unwrap().title, "ENG-1 Fix the widget");
    assert_eq!(v.composer_text(id).unwrap().trim_end(), "Work on this");
    assert_eq!(v.model.tabs.len(), 1);
}

#[test]
fn a_mono_start_carries_its_binding_once_and_a_later_start_none() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let mono = mono_core::domain::Mono {
        id: mono_core::domain::MonoId::new(),
        name: "Laya".into(),
        soul: String::new(),
        profile: None,
        model: None,
        effort: None,
        projects: Vec::new(),
        memory_dir: None,
        created_at: time::OffsetDateTime::UNIX_EPOCH,
        archived: false,
    };
    let start = crate::views::monos::start::MonoStart {
        mono,
        repo: mono_core::domain::RepoId::new(),
        files: Vec::new(),
        parent: None,
        run: None,
    };
    let _ = drain(v.start_mono(&c, "Laya · acme".into(), start));
    let id = v.model.active.unwrap();
    assert_eq!(v.model.tab(id).unwrap().title, "Laya · acme");
    assert!(v.mono_next.is_none(), "nothing left behind");
    let _ = drain(v.start_prompted(&c, "ENG-1".into(), ""));
    assert!(v.mono_next.is_none());
}

#[test]
fn a_mono_start_checks_the_window_profile() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let work = Profile {
        name: "work".into(),
        config_dir: std::path::PathBuf::from("/srv/cfg"),
        git: None,
    };
    let gone = Profile {
        name: "gone".into(),
        config_dir: std::path::PathBuf::from("/srv/cfg"),
        git: None,
    };
    v.launch = Launch {
        profile: Some(gone),
        profiles: vec![work.clone()],
        ..Launch::default()
    };
    let why = |v: &SessionView| {
        let a = v.model.agent(v.model.active.unwrap()).unwrap();
        match &a.state {
            RunState::Failed(w) => w.clone(),
            s => format!("{s:?}"),
        }
    };
    let _ = drain(v.start_prompted(&c, "plain".into(), ""));
    assert!(why(&v).contains("profile gone was removed"), "{}", why(&v));
    let mono = mono_core::domain::Mono {
        id: mono_core::domain::MonoId::new(),
        name: "Laya".into(),
        soul: String::new(),
        profile: Some("work".into()),
        model: None,
        effort: None,
        projects: Vec::new(),
        memory_dir: None,
        created_at: time::OffsetDateTime::UNIX_EPOCH,
        archived: false,
    };
    let start = crate::views::monos::start::MonoStart {
        mono,
        repo: mono_core::domain::RepoId::new(),
        files: Vec::new(),
        parent: None,
        run: None,
    };
    let _ = drain(v.start_mono(&c, "Laya · acme".into(), start.clone()));
    assert!(why(&v).contains("profile gone was removed"), "{}", why(&v));
    v.launch.profile = Some(work);
    let _ = drain(v.start_mono(&c, "Laya · acme".into(), start));
    assert_eq!(why(&v), "the repository is not open yet", "past the check");
}

#[test]
fn scene_the_review_button_shows_only_for_a_session_in_its_own_worktree() {
    let mut v = transcript_page();
    let id = v.model.active.unwrap();
    let glyph = view::REVIEW.to_owned();
    for (ui, w) in SCENES {
        v.follow(look(ui));
        let size = Size::new(w, 700.0);
        let seen = texts(v.view(look(ui)), size);
        assert!(!seen.iter().any(|(t, _)| *t == glyph), "{ui} {w}: none yet");
    }
    v.model.set_changed(id, Some(23));
    let own = agent::OwnWorktree {
        repo: mono_core::domain::RepoId::new(),
        session: mono_core::domain::SessionId::new(),
        path: "/srv/acme/widget/.monochrome-worktrees/0a0b0c0d".into(),
        project: "/srv/acme/widget".into(),
        default_branch: "main".into(),
        branch: None,
    };
    v.model.set_worktree(id, own);
    for (ui, w) in SCENES {
        v.follow(look(ui));
        let size = Size::new(w, 700.0);
        let seen = texts(v.view(look(ui)), size);
        let what = format!("review {ui} {w}");
        sane(&seen, size, &what);
        let at = |t: &str| seen.iter().find(|(s, _)| s == t).map(|(_, r)| *r);
        let review = at(&glyph).unwrap_or_else(|| panic!("{what}: {seen:?}"));
        let stop = at(&ph(Ui::Stop)).unwrap();
        let count = seen
            .iter()
            .find(|(s, _)| s.starts_with("on feat/widget"))
            .map(|(_, r)| *r);
        let count = count.unwrap_or_else(|| panic!("{what}: {seen:?}"));
        assert!(count.x + count.width <= review.x, "{what}: the meta first");
        assert!(review.x + review.width <= stop.x, "{what}: before Stop");
        assert!((review.center_y() - stop.center_y()).abs() < 1.0, "{what}");
    }
    let mut sim = crate::testing::simulator(v.view(Look::DEFAULT));
    sim.click(glyph.as_str()).unwrap();
    let sent: Vec<Msg> = sim.into_messages().collect();
    assert!(
        matches!(&sent[..], [Msg::Review(t)] if *t == id),
        "{sent:?}"
    );
}

#[test]
fn a_lost_pool_ends_a_worktree_retire_with_its_own_words() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    drop(rt);
    let (_dir, repo) = opened_repo();
    let c = Ctx {
        repo: Some(repo.clone()),
        ..ctx(&pool, &repo.root)
    };
    let own = agent::OwnWorktree {
        repo: mono_core::domain::RepoId::new(),
        session: SessionId::new(),
        path: "/srv/acme/widget/.monochrome-worktrees/0a0b0c0d".into(),
        project: repo.root.clone(),
        default_branch: "main".into(),
        branch: None,
    };
    let id = own.session;
    let mut v = page(None);
    let got = drain(v.effect(Effect::Retire(own), &c));
    let want = Msg::Retired(id, Err("the job was lost".into()));
    assert!(
        matches!(&got[..], [m] if format!("{m:?}") == format!("{want:?}")),
        "{got:?}"
    );
}

#[test]
fn an_agent_started_with_a_chosen_profile_keeps_its_name_on_the_tab() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let mut v = page(None);
    let work = Profile {
        name: "work".into(),
        config_dir: std::path::PathBuf::from("/srv/cfg"),
        git: None,
    };
    v.choose(Launch {
        profile: Some(work.clone()),
        profiles: vec![work],
        ..Launch::default()
    });
    let first = drain(v.resolve(&c));
    settle(&mut v, &c, first);
    let id = v.model.active.unwrap();
    let a = v.model.agent(id).unwrap();
    assert_eq!(a.origin.profile.as_deref(), Some("work"));
}

#[test]
fn only_a_live_threads_tab_takes_a_prompt_and_it_lands_after_a_blank_line() {
    let mut v = page(None);
    let id = SessionId::new();
    let tab = v.seat_agent(model::Header::default(), None, Vec::new());
    assert_eq!(v.model.takes(id), None, "not that session's tab");
    v.model.set_session(tab, id);
    assert_eq!(v.model.takes(id), Some(tab));
    v.put_prompt(tab, "## Review comments\n- a:1 (new, unstaged)");
    assert_eq!(
        v.composer_text(tab).unwrap().trim_end(),
        "## Review comments\n- a:1 (new, unstaged)"
    );
    v.put_prompt(tab, "## Review comments\n- b:2 (old, range)");
    let text = v.composer_text(tab).unwrap();
    assert!(
        text.starts_with("## Review comments\n- a:1 (new, unstaged)\n\n## Review comments"),
        "{text}"
    );
    assert_eq!(v.model.focus, model::Focus::Composer);
    v.model.stop(tab);
    assert_eq!(v.model.takes(id), None, "a stopped thread has ended");
    let stored = SessionId::new();
    v.model
        .open_stored("t".into(), stored, Vec::new(), model::Origin::default());
    assert_eq!(v.model.takes(stored), None, "a replayed thread cannot send");
}

#[test]
fn an_ended_session_without_a_conversation_has_a_disabled_send_saying_why() {
    let started = SessionEvent::Started {
        model: "m1".into(),
        mode: String::new(),
        session: "6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e51".into(),
        commands: Vec::new(),
    };
    for (events, enabled, tip) in [
        (Vec::new(), false, view::ENDED_TIP),
        (vec![started], true, view::CONTINUE_TIP),
    ] {
        let mut v = page(None);
        let id = v.seat_agent(model::Header::default(), None, events);
        assert_eq!(view::send_tip(v.model.agent(id).unwrap()), view::SEND_TIP);
        let _ = v.model.agent_out(id, 1, 99, Instant::now(), Out::Ended);
        let a = v.model.agent(id).unwrap();
        assert_eq!(view::send_tip(a), tip);
        let mut sim = crate::testing::simulator(v.view(Look::DEFAULT));
        sim.click(ph(Ui::PaperPlaneRight).as_str()).unwrap();
        let sent: Vec<Msg> = sim.into_messages().collect();
        let pressed = sent.iter().any(|m| matches!(m, Msg::Send(t) if *t == id));
        assert_eq!(pressed, enabled, "{tip}: {sent:?}");
    }
}

#[test]
fn scene_the_composer_holds_model_mode_and_effort_chips_left_of_send() {
    for (ui, w) in SCENES {
        let mut v = transcript_page();
        let id = v.model.active.unwrap();
        v.launch.mode = Some("acceptEdits".into());
        v.model
            .choose(id, choice::Knob::Model, Some("sonnet".into()));
        v.model
            .choose(id, choice::Knob::Mode, Some("acceptEdits".into()));
        v.model
            .choose(id, choice::Knob::Effort, Some("xhigh".into()));
        v.follow(look(ui));
        let size = Size::new(w, 700.0);
        let seen = texts(v.view(look(ui)), size);
        let what = format!("composer {ui} {w}");
        sane(&seen, size, &what);
        let at = |t: &str| seen.iter().find(|(s, _)| s == t).map(|(_, r)| *r);
        let send = at(&ph(Ui::PaperPlaneRight)).unwrap();
        let mut last: Option<Rectangle> = None;
        for label in ["Sonnet", "Accept edits", "Xhigh"] {
            let r = at(label).unwrap_or_else(|| panic!("{what}: {label} in {seen:?}"));
            assert!(r.x + r.width <= send.x, "{what}: {label} left of send");
            if let Some(p) = last {
                let same = (r.center_y() - p.center_y()).abs() < p.height;
                assert!(
                    (same && r.x >= p.x + p.width) || (!same && r.y > p.y),
                    "{what}: {label} after the chip before it"
                );
            }
            last = Some(r);
        }
    }
}

#[test]
fn scene_the_composer_chips_are_control_sized_and_wrap_whole() {
    for (ui, w) in SCENES {
        let l = look(ui);
        let mut v = transcript_page();
        let id = v.model.active.unwrap();
        v.launch = Launch {
            model: Some("sonnet".into()),
            mode: Some("bypassPermissions".into()),
            effort: Some("medium".into()),
            ..Launch::default()
        };
        v.model
            .choose(id, choice::Knob::Model, Some("sonnet".into()));
        v.model
            .choose(id, choice::Knob::Mode, Some("bypassPermissions".into()));
        v.model
            .choose(id, choice::Knob::Effort, Some("medium".into()));
        v.follow(l);
        let size = Size::new(w, 700.0);
        let seen = texts(v.view(l), size);
        let what = format!("chips {ui} {w}");
        sane(&seen, size, &what);
        let at = |t: &str| seen.iter().find(|(s, _)| s == t).map(|(_, r)| *r);
        for label in ["Sonnet", "Bypass permissions", "Medium"] {
            let r = at(label).unwrap_or_else(|| panic!("{what}: {label} whole in {seen:?}"));
            assert!(r.height >= l.ui - 1.0, "{what}: {label} at the ui size");
        }
        let narrow = Size::new(360.0, 700.0);
        let seen = texts(v.view(l), narrow);
        let at = |t: &str| seen.iter().find(|(s, _)| s == t).map(|(_, r)| *r);
        let mut ys = Vec::new();
        for label in ["Sonnet", "Bypass permissions", "Medium"] {
            let r = at(label).unwrap_or_else(|| panic!("{what} narrow: {label} in {seen:?}"));
            ys.push(r.y);
        }
        let (top, bottom) = (ys[0], ys[ys.len() - 1]);
        assert!(
            bottom - top >= l.ctrl() - 1.0,
            "{what}: the chips wrap at 360 px: {ys:?}"
        );
    }
}

#[test]
fn scene_the_chips_show_the_report_elide_long_names_and_fit_the_mark() {
    const LONG: &str = "claude-model-with-a-really-long-dated-name-20261028";
    for (ui, w) in SCENES {
        let l = look(ui);
        let mut v = transcript_page();
        let id = v.model.active.unwrap();
        v.follow(l);
        let size = Size::new(w, 700.0);
        let seen = texts(v.view(l), size);
        let what = format!("report {ui} {w}");
        let has = |seen: &[(String, Rectangle)], t: &str| seen.iter().any(|(s, _)| s == t);
        for said in ["claude-haiku-5-5", "Bypass permissions", "effort —"] {
            assert!(has(&seen, said), "{what}: {said} in {seen:?}");
        }
        assert!(!seen.iter().any(|(s, _)| s.contains("Default")), "{what}");
        v.launch.mode = Some("auto".into());
        v.model.choose(id, choice::Knob::Model, Some(LONG.into()));
        v.model.choose(id, choice::Knob::Mode, Some("plan".into()));
        for width in [w, 360.0] {
            let pane = Size::new(width, 700.0);
            let seen = texts(v.view(l), pane);
            let what = format!("picked {ui} {width}");
            sane(&seen, pane, &what);
            let model = seen
                .iter()
                .find(|(s, _)| s.starts_with("claude-m") && s.contains('…'))
                .unwrap_or_else(|| panic!("{what}: the long name elided in {seen:?}"));
            assert!(model.0.chars().count() <= 24, "{what}: {}", model.0);
            let marks: Vec<Rectangle> = seen
                .iter()
                .filter(|(s, _)| s == choice::SESSION_MARK)
                .map(|(_, r)| *r)
                .collect();
            assert_eq!(marks.len(), 2, "{what}: model and mode differ");
            let plan = seen.iter().find(|(s, _)| s == "Plan").unwrap().1;
            let beside = |r: &&Rectangle| {
                (r.center_y() - plan.center_y()).abs() < 2.0 && r.x >= plan.x + plan.width
            };
            let mark = marks.iter().find(beside);
            let mark = mark.unwrap_or_else(|| panic!("{what}: the mark after Plan {marks:?}"));
            assert!(mark.x + mark.width <= width, "{what}: the mark fits");
        }
    }
}

#[test]
fn a_live_init_line_fills_an_empty_project_model_and_mode_once() {
    use super::agent::Out;
    let ask = include_str!("../../../../../tests/fixtures/claude/permission-ask.jsonl");
    let started = || ask.lines().find_map(parse_line).unwrap();
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = v.seat_agent(model::Header::default(), None, Vec::new());
    let run = v.model.agent(id).unwrap().wire.run_no();
    let stale = Msg::Agent(id, run + 1, 1, Instant::now(), Out::Event(started()));
    settle(&mut v, &c, vec![stale]);
    assert!(v.take_fills().is_empty(), "an older run fills nothing");
    let live = Msg::Agent(id, run, 1, Instant::now(), Out::Event(started()));
    settle(&mut v, &c, vec![live]);
    assert_eq!(
        v.take_fills(),
        [
            (choice::Knob::Model, "claude-haiku-5-5".to_owned()),
            (choice::Knob::Mode, "manual".to_owned()),
        ],
        "the reported default is saved as manual"
    );
    assert_eq!(v.launch.mode, None, "not saved until a load says so");
    let again = Msg::Agent(id, run, 2, Instant::now(), Out::Event(started()));
    settle(&mut v, &c, vec![again]);
    assert!(v.take_fills().is_empty(), "once");
    v.choose(Launch::default());
    let third = Msg::Agent(id, run, 3, Instant::now(), Out::Event(started()));
    settle(&mut v, &c, vec![third]);
    assert!(v.take_fills().is_empty(), "a load older than the save");
    let confirmed = Launch {
        mode: Some("manual".into()),
        ..Launch::default()
    };
    v.choose(confirmed);
    assert_eq!(v.launch.mode.as_deref(), Some("manual"), "read back");
    let mut saved = page(None);
    saved.launch.mode = Some("plan".into());
    let id = saved.seat_agent(model::Header::default(), None, Vec::new());
    let run = saved.model.agent(id).unwrap().wire.run_no();
    let live = Msg::Agent(id, run, 1, Instant::now(), Out::Event(started()));
    settle(&mut saved, &c, vec![live]);
    assert_eq!(
        saved.take_fills(),
        [(choice::Knob::Model, "claude-haiku-5-5".to_owned())],
        "a saved mode is kept"
    );
    assert_eq!(saved.launch.mode.as_deref(), Some("plan"));
}

#[test]
fn a_composer_chip_opens_its_menu_and_a_pick_sets_the_tab_and_the_launch() {
    let mut v = page(None);
    let id = v.seat_agent(model::Header::default(), None, Vec::new());
    let help = include_str!("../../../../../tests/fixtures/claude/help.txt");
    v.set_choices(Ok(mono_agents::harness::models::parse_help(help).unwrap()));
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    assert!(v.menu_view(Look::DEFAULT).is_none());
    settle(
        &mut v,
        &c,
        vec![Msg::Knob(id, choice::Knob::Mode, (4.0, 5.0))],
    );
    assert!(v.menu_view(Look::DEFAULT).is_some());
    let mut sim = crate::testing::simulator(v.menu_view(Look::DEFAULT).unwrap());
    sim.click("Plan").unwrap();
    let picked: Vec<Msg> = sim.into_messages().collect();
    assert!(
        matches!(&picked[..], [Msg::Menu(crate::widgets::menu::Msg::Act(choice::Pick::Set(choice::Knob::Mode, Some(m))))] if m == "plan"),
        "{picked:?}"
    );
    settle(
        &mut v,
        &c,
        vec![Msg::Menu(crate::widgets::menu::Msg::Hover(vec![1]))],
    );
    settle(&mut v, &c, picked);
    assert!(v.menu_view(Look::DEFAULT).is_none(), "a pick closes it");
    let a = v.model.agent(id).unwrap();
    assert_eq!(a.knobs.choice.mode.as_deref(), Some("plan"));
    assert_eq!(
        v.launch.choice().mode,
        None,
        "a session's pick is its own, not the project's"
    );
    settle(
        &mut v,
        &c,
        vec![Msg::Menu(crate::widgets::menu::Msg::Act(
            choice::Pick::Project(choice::Knob::Mode, Some("plan".into())),
        ))],
    );
    assert_eq!(v.launch.choice().mode.as_deref(), Some("plan"), "by intent");
    settle(
        &mut v,
        &c,
        vec![Msg::Knob(id, choice::Knob::Model, (4.0, 5.0))],
    );
    settle(
        &mut v,
        &c,
        vec![Msg::Knob(id, choice::Knob::Model, (4.0, 5.0))],
    );
    assert!(
        v.menu_view(Look::DEFAULT).is_none(),
        "a second press closes it"
    );
    settle(
        &mut v,
        &c,
        vec![Msg::Knob(id, choice::Knob::Effort, (4.0, 5.0))],
    );
    let none = crate::widgets::menu::Msg::Act(choice::Pick::Nothing);
    settle(&mut v, &c, vec![Msg::Menu(none)]);
    assert!(
        v.menu_view(Look::DEFAULT).is_some(),
        "a row that says something"
    );
    settle(
        &mut v,
        &c,
        vec![Msg::Menu(crate::widgets::menu::Msg::Dismiss)],
    );
    assert!(v.menu_view(Look::DEFAULT).is_none());
}

fn long_tab(v: &mut SessionView, n: usize) -> TabId {
    let events = (0..n)
        .map(|i| SessionEvent::Text {
            text: format!("line {i}"),
        })
        .collect();
    v.seat_agent(model::Header::default(), None, events)
}

fn port_of(v: &SessionView, id: TabId, offset: f32) -> Port {
    let laid = &v.model.agent(id).unwrap().page.laid;
    let extra = transcript::extra_at(v.look, laid);
    let sparse = crate::widgets::virtual_list::Sparse::new(v.list.row_height(), &extra);
    let mut width = 100.0;
    while view::columns(v.look, width) < transcript::DEFAULT_COLS {
        width += 1.0;
    }
    Port {
        offset,
        height: 200.0,
        width,
        content: sparse.top(laid.rows.len()),
    }
}

fn top_row(v: &SessionView, id: TabId) -> usize {
    let laid = &v.model.agent(id).unwrap().page.laid;
    let extra = transcript::extra_at(v.look, laid);
    let sparse = crate::widgets::virtual_list::Sparse::new(v.list.row_height(), &extra);
    sparse.range(v.list.offset(), 0.0, laid.rows.len()).start
}

fn scroll(v: &mut SessionView, c: &Ctx<'_>, id: TabId, offset: f32) {
    let p = port_of(v, id, offset);
    settle(v, c, vec![Msg::Scrolled(id, p)]);
}

fn scroll_end(v: &mut SessionView, c: &Ctx<'_>, id: TabId) {
    let end = end_of(v, id);
    scroll(v, c, id, end);
}

fn end_of(v: &SessionView, id: TabId) -> f32 {
    let p = port_of(v, id, 0.0);
    p.content - p.height
}

#[test]
#[allow(clippy::float_cmp, reason = "offsets are whole pixels, exact")]
fn each_tab_keeps_its_place_and_a_new_one_opens_at_its_end() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let a = long_tab(&mut v, 200);
    scroll_end(&mut v, &c, a);
    scroll(&mut v, &c, a, 300.0);
    assert!(!v.follow, "scrolled back up");
    let b = long_tab(&mut v, 120);
    let _ = v.shown_after(Some(a));
    assert_eq!(v.model.active, Some(b));
    assert!(v.follow, "a tab seen for the first time follows");
    scroll_end(&mut v, &c, b);
    assert!(v.follow, "at its end");
    settle(&mut v, &c, vec![Msg::Select(a)]);
    assert_eq!(v.list.offset(), 300.0, "a is where it was left");
    assert!(!v.follow);
    settle(&mut v, &c, vec![Msg::Select(b)]);
    assert!(v.follow, "b was left at its end");
    assert_eq!(v.list.offset(), end_of(&v, b));
    let done = SessionEvent::Done {
        success: true,
        text: String::new(),
    };
    let at = std::time::Instant::now();
    let done = Msg::Agent(a, 1, 201, at, super::agent::Out::Event(done));
    settle(&mut v, &c, vec![done]);
    settle(&mut v, &c, vec![Msg::Close(a)]);
    assert!(
        !v.states.contains_key(&a),
        "a closed tab's place is dropped"
    );
}

#[test]
#[allow(clippy::float_cmp, reason = "offsets are whole pixels, exact")]
fn new_output_lands_at_the_bottom_and_a_transcript_at_its_end_follows_it() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = long_tab(&mut v, 100);
    scroll_end(&mut v, &c, id);
    assert!(v.follow);
    let more = |v: &mut SessionView, seq: u64| {
        let out = Out::Event(SessionEvent::Text {
            text: "more\nand more\nand last".into(),
        });
        settle(v, &c, vec![Msg::Agent(id, 1, seq, Instant::now(), out)]);
    };
    more(&mut v, 200);
    let laid = v.model.agent(id).unwrap().page.laid.clone();
    assert_eq!(transcript::row_text(&laid, 0), "line 0", "oldest first");
    assert_eq!(
        transcript::row_text(&laid, laid.rows.len() - 1),
        "and last",
        "newest last"
    );
    assert_eq!(v.list.offset(), end_of(&v, id), "kept at the new end");
    assert!(v.follows(port_of(&v, id, end_of(&v, id))));
    assert!(!v.follows(port_of(&v, id, end_of(&v, id) - 60.0)));
    let at = {
        let laid = &v.model.agent(id).unwrap().page.laid;
        let extra = transcript::extra_at(v.look, laid);
        crate::widgets::virtual_list::Sparse::new(v.list.row_height(), &extra).top(20)
    };
    let back = port_of(&v, id, at);
    settle(&mut v, &c, vec![Msg::Scrolled(id, back)]);
    assert!(!v.follow, "scrolled back");
    let seen = transcript::row_text(&v.model.agent(id).unwrap().page.laid, 20);
    more(&mut v, 201);
    let laid = v.model.agent(id).unwrap().page.laid.clone();
    let row = top_row(&v, id);
    assert_eq!(row, 20, "new rows came in below");
    assert_eq!(
        transcript::row_text(&laid, row),
        seen,
        "the same line on top"
    );
}

#[test]
#[allow(clippy::float_cmp, reason = "offsets are whole pixels, exact")]
fn the_page_shown_again_puts_the_transcript_back() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = long_tab(&mut v, 200);
    scroll_end(&mut v, &c, id);
    scroll(&mut v, &c, id, 120.0);
    let _ = v.restore();
    assert_eq!(v.list.offset(), 120.0, "where it was read");
    scroll_end(&mut v, &c, id);
    let _ = v.restore();
    assert_eq!(v.list.offset(), end_of(&v, id), "at its end");
    assert!(v.follow);
    let mut empty = page(None);
    let _ = empty.restore();
}

fn press_to_end(v: &SessionView) -> Option<Vec<Msg>> {
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    ui.click(ph(Ui::ArrowLineDown).as_str()).ok()?;
    Some(ui.into_messages().collect())
}

#[test]
#[allow(clippy::float_cmp, reason = "offsets are whole pixels, exact")]
fn the_to_end_button_shows_off_the_end_and_brings_the_transcript_back_to_follow() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = long_tab(&mut v, 200);
    scroll_end(&mut v, &c, id);
    assert!(!v.offers_end(id));
    assert!(press_to_end(&v).is_none(), "hidden at the end");
    scroll(&mut v, &c, id, 300.0);
    assert!(v.offers_end(id), "shown after scrolling up");
    {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        let b = ui.find(ph(Ui::ArrowLineDown).as_str()).unwrap().bounds();
        let send = ui.find(ph(Ui::PaperPlaneRight).as_str()).unwrap().bounds();
        assert!(
            b.y + b.height <= send.y,
            "over the list, above the composer"
        );
        assert!(b.x + b.width > send.x, "at the right, over the send button");
    }
    let more = |v: &mut SessionView, seq: u64| {
        let out = Out::Event(SessionEvent::Text {
            text: "more\nand last".into(),
        });
        settle(v, &c, vec![Msg::Agent(id, 1, seq, Instant::now(), out)]);
    };
    more(&mut v, 200);
    assert_eq!(v.list.offset(), 300.0, "new rows land below the reader");
    assert!(v.offers_end(id), "still shown: the new rows are below");
    let sent = press_to_end(&v).expect("the button is drawn");
    assert!(
        matches!(sent.as_slice(), [Msg::ToEnd(t)] if *t == id),
        "{sent:?}"
    );
    settle(&mut v, &c, sent);
    assert!(v.follow, "following again");
    assert_eq!(v.list.offset(), end_of(&v, id), "at the end");
    assert!(!v.offers_end(id));
    assert!(press_to_end(&v).is_none(), "hidden once at the end");
    more(&mut v, 201);
    assert_eq!(v.list.offset(), end_of(&v, id), "new rows are followed");
}

#[test]
#[allow(clippy::float_cmp, reason = "offsets are whole pixels, exact")]
fn to_end_for_a_tab_that_is_not_shown_moves_nothing() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let a = long_tab(&mut v, 200);
    scroll_end(&mut v, &c, a);
    scroll(&mut v, &c, a, 300.0);
    settle(&mut v, &c, vec![Msg::ToEnd(a + 1)]);
    assert!(!v.follow);
    assert_eq!(v.list.offset(), 300.0);
}

#[test]
fn model_effort_and_mode_show_only_in_the_composer() {
    use super::choice::Knob;
    let mut v = page(None);
    let started = SessionEvent::Started {
        model: "claude-opus-4-5".into(),
        mode: "acceptEdits".into(),
        session: "0b6e4c1e-6b8d-4c39-9d4e-2f3a8b7c9d10".into(),
        commands: Vec::new(),
    };
    let id = v.seat_agent(model::Header::default(), None, vec![started]);
    let knobs = |v: &SessionView| v.model.agent(id).unwrap().knobs.knobs();
    assert_eq!(
        knobs(&v),
        [
            (Knob::Model, "claude-opus-4-5".to_owned()),
            (Knob::Mode, "acceptEdits".to_owned())
        ],
        "an effort not picked is left out"
    );
    for t in &mut v.model.tabs {
        if let Kind::Agent(a) = &mut t.kind {
            a.knobs.choice.effort = Some("high".into());
        }
    }
    let want = [
        (Ui::Cpu, "claude-opus-4-5"),
        (Ui::Gauge, "high"),
        (Ui::PencilSimpleLine, "acceptEdits"),
    ];
    let names: Vec<String> = knobs(&v).into_iter().map(|(_, v)| v).collect();
    assert_eq!(names, want.map(|(_, t)| t), "model, effort, mode");
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    let l = Look::DEFAULT;
    let inset = crate::kit::block::inset(l);
    let strip = crate::tabs::tab_height(l) + 2.0 * inset;
    let top = strip + crate::kit::block::GAP;
    let head = top + l.header() + 2.0 * inset;
    for (_, value) in want {
        if let Ok(t) = ui.find(value) {
            let text = t.bounds();
            assert!(
                text.y >= head,
                "{value}: not in the header {text:?} (top {top})"
            );
        }
    }
    let a = v.model.agent(id).unwrap();
    let none = super::choice::Choice::default();
    for knob in [Knob::Model, Knob::Effort, Knob::Mode] {
        let said = super::choice::shown(knob, &a.knobs.choice, &a.knobs.reported, &none).text;
        let text = ui.find(said.as_str()).unwrap().bounds();
        assert!(text.y >= head, "{said}: in the composer {text:?}");
    }
}

#[test]
fn the_meta_shows_the_run_and_the_session_cost_after_a_resume() {
    let h = Header {
        cost: Some(0.25),
        prior_cost: 0.5,
        ..Header::default()
    };
    assert_eq!(
        view::header_meta(&h, None),
        ["$0.2500 run", "$0.7500 total"]
    );
    let fresh = Header {
        prior_cost: 0.5,
        ..Header::default()
    };
    assert_eq!(
        view::header_meta(&fresh, None),
        ["$0.0000 run", "$0.5000 total"],
        "a resumed run that has not cost anything yet"
    );
}

#[test]
fn a_secret_in_the_composer_asks_first_and_sends_masked() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let h = fake();
    let mut v = with_profile(SessionView::new(
        "acme",
        page(None).env,
        Arc::new(h.clone()),
        crate::testing::wired(crate::testing::wiring()),
    ));
    let first = drain(v.resolve(&c));
    settle(&mut v, &c, first);
    let id = v.model.active.unwrap();
    let secret = "- `TOKEN=qmzr&*Kxtwplo4ve;u31%*`, ťóþťó";
    let typed = text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new(secret.into())));
    settle(&mut v, &c, vec![Msg::Composer(id, typed), Msg::Send(id)]);
    assert!(matches!(
        v.guards.get(id),
        Some(guard::Guard::Asking { .. })
    ));
    assert_eq!(
        v.composer_text(id).unwrap().trim(),
        secret,
        "nothing sent yet"
    );
    {
        let mut ui = crate::testing::simulator(v.view(crate::theme::Look::DEFAULT));
        for label in [
            view::GUARD_TITLE,
            view::GUARD_STORE,
            view::GUARD_MASKED,
            view::GUARD_CANCEL,
        ] {
            assert!(ui.find(label).is_ok(), "{label}");
        }
        assert!(
            ui.snapshot(&crate::theme::Look::DEFAULT.iced_theme())
                .is_ok(),
            "the card draws on the raised surface"
        );
        ui.click(view::GUARD_MASKED).unwrap();
        let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
        assert!(
            sent.iter().any(|m| m == &format!("GuardMasked({id})")),
            "{sent:?}"
        );
    }
    settle(&mut v, &c, vec![Msg::GuardMasked(id)]);
    assert!(v.guards.get(id).is_none());
    assert_eq!(v.composer_text(id).unwrap().trim(), "", "sent, so cleared");
    let sent = h.sent.lock().unwrap().clone();
    let last = sent.last().cloned().unwrap_or_default();
    assert!(last.contains("TOKEN=*") && !last.contains("Kxtw"), "{last}");
    let typed = text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new(secret.into())));
    settle(
        &mut v,
        &c,
        vec![
            Msg::Composer(id, typed),
            Msg::Send(id),
            Msg::GuardCancel(id),
        ],
    );
    assert!(v.guards.get(id).is_none());
    assert_eq!(v.composer_text(id).unwrap().trim(), secret);
    assert_eq!(h.sent.lock().unwrap().len(), sent.len());
}

#[test]
fn a_drag_over_an_agent_answer_copies_it_without_markers() {
    let v = transcript_page();
    let size = Size::new(1100.0, 800.0);
    let mut ui =
        iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(Look::DEFAULT));
    let head = ui
        .find(r#"I appended "hello" as a new line after "notes" in "#)
        .unwrap()
        .bounds();
    let code = ui.find("notes.txt").unwrap().bounds();
    assert!((code.y - head.y).abs() < 1.0, "one row: {head:?} {code:?}");
    let tail = ui.find(".").unwrap().bounds();
    ui.point_at(iced::Point::new(head.x + 1.0, head.center_y()));
    let _ = ui.simulate([
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)),
        iced::Event::Mouse(iced::mouse::Event::CursorMoved {
            position: iced::Point::new(tail.x + tail.width + 1.0, tail.center_y()),
        }),
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
            iced::mouse::Button::Left,
        )),
    ]);
    let copied: Vec<String> = ui
        .into_messages()
        .filter_map(|m| match m {
            Msg::Copy(t) => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(
        copied,
        [r#"I appended "hello" as a new line after "notes" in notes.txt."#]
    );
}

#[test]
fn a_code_fence_in_a_reply_draws_on_the_raised_surface() {
    let mut v = page(None);
    let events = vec![SessionEvent::Text {
        text: "Run this:\n\n```\ncargo test\n```".into(),
    }];
    let id = v.seat_agent(model::Header::default(), None, events);
    let laid = &v.model.agent(id).unwrap().page.laid;
    assert!(
        laid.rows
            .iter()
            .any(|r| matches!(r, transcript::Row::Md { code: true, .. })),
        "the fence is a code row"
    );
    let mut ui = crate::testing::simulator(v.view(crate::theme::Look::DEFAULT));
    assert!(ui.find("cargo test").is_ok());
    assert!(
        ui.snapshot(&crate::theme::Look::DEFAULT.iced_theme())
            .is_ok()
    );
}

fn type_into(v: &mut SessionView, c: &Ctx<'_>, id: TabId, text: &str) {
    for ch in text.chars() {
        let edit = iced::widget::text_editor::Edit::Insert(ch);
        settle(
            v,
            c,
            vec![Msg::Composer(
                id,
                iced::widget::text_editor::Action::Edit(edit),
            )],
        );
    }
}

fn tab_with_commands(v: &mut SessionView, commands: &[&str]) -> TabId {
    v.seat_agent(
        Header::default(),
        None,
        vec![SessionEvent::Started {
            model: "m".into(),
            mode: String::new(),
            session: "6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e5f".into(),
            commands: commands.iter().map(|c| (*c).to_owned()).collect(),
        }],
    )
}

#[test]
fn a_slash_offers_the_commands_the_harness_named_and_tab_takes_one() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &["review", "clear", "compact", "model"]);
    assert_eq!(
        v.model.agent(id).unwrap().commands.len(),
        4,
        "the start named them"
    );
    type_into(&mut v, &c, id, "/c");
    let seen = texts(v.view(Look::DEFAULT), Size::new(1100.0, 800.0));
    let at = |t: &str| seen.iter().find(|(s, _)| s == t).map(|(_, r)| *r);
    let row = at("/clear").unwrap_or_else(|| panic!("no list in {seen:?}"));
    assert!(at("/compact").is_some(), "both matches are listed");
    assert!(at("/review").is_none(), "a miss is not listed");
    let send = at(&ph(Ui::PaperPlaneRight)).unwrap();
    assert!(row.y + row.height <= send.y, "the list is over the box");
    settle(&mut v, &c, vec![Msg::Slash(id, slash::Act::Accept)]);
    assert_eq!(v.composer_text(id).as_deref(), Some("/clear "));
    let seen = texts(v.view(Look::DEFAULT), Size::new(1100.0, 800.0));
    assert!(
        !seen.iter().any(|(s, _)| s == "/compact"),
        "taking one closes the list"
    );
}

#[test]
fn the_list_moves_with_the_arrows_and_closes_on_escape_or_a_space() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &["clear", "compact"]);
    type_into(&mut v, &c, id, "/c");
    settle(&mut v, &c, vec![Msg::Slash(id, slash::Act::Move(1))]);
    settle(&mut v, &c, vec![Msg::Slash(id, slash::Act::Accept)]);
    assert_eq!(
        v.composer_text(id).as_deref(),
        Some("/compact "),
        "the second row"
    );
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &["clear", "compact"]);
    type_into(&mut v, &c, id, "/c");
    settle(&mut v, &c, vec![Msg::Slash(id, slash::Act::Close)]);
    let seen = texts(v.view(Look::DEFAULT), Size::new(1100.0, 800.0));
    assert!(!seen.iter().any(|(s, _)| s == "/clear"), "Escape closes it");
    type_into(&mut v, &c, id, "lear now");
    let seen = texts(v.view(Look::DEFAULT), Size::new(1100.0, 800.0));
    assert!(
        !seen.iter().any(|(s, _)| s == "/clear"),
        "a space ends the command"
    );
}

#[test]
fn a_tab_whose_harness_named_no_command_offers_none() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &[]);
    type_into(&mut v, &c, id, "/c");
    assert!(v.slash.is_none(), "nothing to offer");
    assert_eq!(v.composer_text(id).as_deref(), Some("/c"));
}

fn rows_of(v: &SessionView, id: TabId) -> Vec<String> {
    v.model
        .agent(id)
        .unwrap()
        .page
        .laid
        .rows
        .iter()
        .filter_map(|r| match r {
            Row::Line { text, .. } => Some(text.clone()),
            Row::Md { segs, .. } => Some(segs.iter().map(|s| s.text.as_str()).collect()),
            _ => None,
        })
        .collect()
}

#[test]
fn slash_model_sets_the_chip_and_an_unknown_name_is_refused() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let help = include_str!("../../../../../tests/fixtures/claude/help.txt");
    v.set_choices(Ok(mono_agents::harness::models::parse_help(help).unwrap()));
    let id = tab_with_commands(&mut v, &["model"]);
    let known = mono_agents::harness::models::parse_help(help)
        .unwrap()
        .aliases
        .first()
        .unwrap()
        .clone();
    type_into(&mut v, &c, id, &format!("/model {known}"));
    settle(&mut v, &c, vec![Msg::Send(id)]);
    assert_eq!(
        v.model.agent(id).unwrap().knobs.choice.model.as_deref(),
        Some(known.as_str()),
        "the chip took it"
    );
    assert_eq!(v.composer_text(id).as_deref(), Some(""), "box emptied");
    let said = rows_of(&v, id).join(" ");
    assert!(said.contains(&known), "{said}");
    type_into(&mut v, &c, id, "/model nosuchmodel");
    settle(&mut v, &c, vec![Msg::Send(id)]);
    assert_eq!(
        v.model.agent(id).unwrap().knobs.choice.model.as_deref(),
        Some(known.as_str()),
        "an unknown name changes nothing"
    );
    let said = rows_of(&v, id).join(" ");
    assert!(said.contains("No model named nosuchmodel"), "{said}");
    type_into(&mut v, &c, id, "/model default");
    settle(&mut v, &c, vec![Msg::Send(id)]);
    assert_eq!(
        v.model.agent(id).unwrap().knobs.choice.model.as_deref(),
        Some(known.as_str()),
        "no opaque default: the word is refused like any unknown name"
    );
    let said = rows_of(&v, id).join(" ");
    assert!(said.contains("No model named default"), "{said}");
}

#[test]
fn slash_model_alone_names_the_model_and_sends_nothing() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &["model"]);
    let before = v.model.agent(id).unwrap().transcript.len();
    type_into(&mut v, &c, id, "/model");
    settle(&mut v, &c, vec![Msg::Send(id)]);
    let said = rows_of(&v, id).join(" ");
    assert!(said.contains("Model: m"), "{said}");
    assert!(
        v.model.agent(id).unwrap().transcript.len() > before,
        "a note, not a message"
    );
    assert!(
        !rows_of(&v, id).iter().any(|r| r.contains("/model")),
        "the command is not sent"
    );
}

#[test]
fn slash_clear_opens_a_new_session_and_keeps_the_old_transcript() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &["clear"]);
    let tabs = v.model.tabs.len();
    type_into(&mut v, &c, id, "/clear");
    settle(&mut v, &c, vec![Msg::Send(id)]);
    assert_eq!(v.model.tabs.len(), tabs + 1, "a session was started");
    assert_ne!(v.model.active, Some(id), "the new one is shown");
    let said = rows_of(&v, id).join(" ");
    assert!(said.contains("Cleared"), "{said}");
}

#[test]
fn a_command_the_page_does_not_own_goes_to_the_harness() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &["compact", "review"]);
    type_into(&mut v, &c, id, "/compact");
    settle(&mut v, &c, vec![Msg::Send(id)]);
    let said = rows_of(&v, id).join(" ");
    assert!(said.contains("/compact"), "sent as typed: {said}");
    assert_eq!(v.composer_text(id).as_deref(), Some(""));
}

fn shot() -> crate::clipboard::Pasted {
    let rgba: Vec<u8> = (0..8 * 8).flat_map(|_| [220, 20, 20, 255]).collect();
    crate::clipboard::take(8, 8, &rgba).unwrap()
}

#[test]
fn closing_a_tab_leaves_no_view_state_of_it_behind() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &[]);
    let other = tab_with_commands(&mut v, &[]);
    settle(
        &mut v,
        &c,
        vec![
            Msg::Pasted(id, Ok(Some(Box::new(shot())))),
            Msg::ShotSend(id),
            Msg::Select(id),
        ],
    );
    let state = v.state(id);
    state.unsent = Some(("sent".into(), vec![shot()]));
    state.lead = Some("lead".into());
    state.checking = true;
    state.crowded = Some("Other".into());
    state.queued = Some("queued".into());
    state.cache_ok = Some(time::OffsetDateTime::UNIX_EPOCH);
    v.asking = Some(id);
    v.cache_asking = Some(id);
    v.set_composer(other, text_editor::Content::new());
    let done = SessionEvent::Done {
        success: true,
        text: String::new(),
    };
    let at = std::time::Instant::now();
    let done = Msg::Agent(id, 1, 2, at, super::agent::Out::Event(done));
    settle(&mut v, &c, vec![done]);
    settle(&mut v, &c, vec![Msg::Close(id)]);
    assert!(!v.states.contains_key(&id), "nothing of the tab is kept");
    assert!(v.states.contains_key(&other), "the other tab keeps its own");
    assert_eq!((v.asking, v.cache_asking), (None, None));
    settle(
        &mut v,
        &c,
        vec![
            Msg::AgentStarted(id, 0, Err("late".into()), Instant::now()),
            Msg::Pasted(id, Ok(Some(Box::new(shot())))),
            Msg::BranchChecked(id, Err("late".into())),
        ],
    );
    assert!(
        !v.states.contains_key(&id),
        "a late result does not bring a closed tab's state back"
    );
}

#[test]
fn a_pasted_image_waits_in_the_composer_and_can_be_dropped() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &[]);
    settle(
        &mut v,
        &c,
        vec![Msg::Pasted(id, Ok(Some(Box::new(shot()))))],
    );
    let seen = texts(v.view(Look::DEFAULT), Size::new(1100.0, 800.0));
    let said: Vec<&str> = seen.iter().map(|(s, _)| s.as_str()).collect();
    assert!(said.contains(&"PNG 8×8 · 0 KiB"), "{said:?}");
    assert!(said.contains(&"not masked"), "{said:?}");
    settle(&mut v, &c, vec![Msg::Unpaste(id)]);
    assert!(v.shots_of(id).is_empty());
    let seen = texts(v.view(Look::DEFAULT), Size::new(1100.0, 800.0));
    assert!(!seen.iter().any(|(s, _)| s == "not masked"));
}

#[test]
fn an_image_asks_once_a_session_before_it_goes_to_the_model() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &[]);
    settle(
        &mut v,
        &c,
        vec![Msg::Pasted(id, Ok(Some(Box::new(shot()))))],
    );
    type_into(&mut v, &c, id, "what is this");
    settle(&mut v, &c, vec![Msg::Send(id)]);
    assert!(v.asking_image(id), "the card asks first");
    let seen = texts(v.view(Look::DEFAULT), Size::new(1100.0, 800.0));
    assert!(seen.iter().any(|(s, _)| s == view::IMAGE_TITLE), "{seen:?}");
    assert!(!v.shots_of(id).is_empty(), "nothing was sent yet");
    {
        let mut drawn = iced_test::Simulator::with_size(
            crate::testing::settings(),
            Size::new(1100.0, 800.0),
            v.view(Look::DEFAULT),
        );
        assert!(drawn.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
    }
    settle(&mut v, &c, vec![Msg::ShotSend(id)]);
    assert!(!v.asking_image(id));
    assert!(v.shots_of(id).is_empty(), "the image went with the message");
    let said = rows_of(&v, id).join(" ");
    assert!(said.contains("[image/png,"), "the mark: {said}");
    assert!(said.contains("what is this"), "{said}");
    settle(
        &mut v,
        &c,
        vec![Msg::Pasted(id, Ok(Some(Box::new(shot()))))],
    );
    type_into(&mut v, &c, id, "and this");
    settle(&mut v, &c, vec![Msg::Send(id)]);
    assert!(!v.asking_image(id), "asked once a session");
    assert!(v.shots_of(id).is_empty(), "sent at once");
}

#[test]
fn several_pasted_images_wait_and_go_as_several_attachments() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &[]);
    let paste = || Msg::Pasted(id, Ok(Some(Box::new(shot()))));
    settle(&mut v, &c, vec![paste(), paste(), paste()]);
    assert_eq!(v.shots_of(id).len(), 3);
    let seen = texts(v.view(Look::DEFAULT), Size::new(1100.0, 800.0));
    let labels = seen.iter().filter(|(s, _)| s == "PNG 8×8 · 0 KiB").count();
    assert_eq!(labels, 3, "one row per image");
    settle(&mut v, &c, vec![Msg::UnpasteOne(id, 1)]);
    assert_eq!(v.shots_of(id).len(), 2, "the X drops one");
    type_into(&mut v, &c, id, "two pictures");
    settle(&mut v, &c, vec![Msg::Send(id), Msg::ShotSend(id)]);
    assert!(v.shots_of(id).is_empty(), "both went");
    let said = rows_of(&v, id).join(" ");
    assert_eq!(said.matches("[image/png,").count(), 2, "{said}");
}

#[test]
fn a_clipboard_without_an_image_pastes_its_text_and_a_failure_is_told() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &[]);
    settle(
        &mut v,
        &c,
        vec![Msg::PasteText(id, Some("pasted text".into()))],
    );
    assert_eq!(v.composer_text(id).as_deref(), Some("pasted text"));
    settle(&mut v, &c, vec![Msg::PasteText(id, None)]);
    assert_eq!(v.composer_text(id).as_deref(), Some("pasted text"), "kept");
    settle(
        &mut v,
        &c,
        vec![Msg::Pasted(
            id,
            Err("the clipboard: no window system".into()),
        )],
    );
    let said = rows_of(&v, id).join(" ");
    assert!(said.contains("no window system"), "{said}");
    assert!(v.shots_of(id).is_empty());
}

#[test]
fn ctrl_v_in_the_message_box_asks_for_the_clipboard() {
    use iced::keyboard::{Key, Modifiers};
    let kp = |key: Key, modifiers: Modifiers| iced::widget::text_editor::KeyPress {
        key: key.clone(),
        modified_key: key,
        physical_key: iced::keyboard::key::Physical::Unidentified(
            iced::keyboard::key::NativeCode::Unidentified,
        ),
        modifiers,
        text: None,
        status: iced::widget::text_editor::Status::Focused { is_hovered: false },
    };
    let v = Key::Character("v".into());
    assert!(matches!(
        view::composer_keys(7, false, kp(v.clone(), Modifiers::COMMAND)),
        Some(iced::widget::text_editor::Binding::Custom(Msg::Paste(7)))
    ));
    assert!(!matches!(
        view::composer_keys(7, false, kp(v, Modifiers::empty())),
        Some(iced::widget::text_editor::Binding::Custom(Msg::Paste(_)))
    ));
}

#[test]
fn the_message_box_reads_the_latin_key_and_only_while_focused() {
    use iced::keyboard::key::{Code, Physical};
    use iced::keyboard::{Key, Modifiers};
    use iced::widget::text_editor::{Binding, KeyPress, Status};
    let kp = |key: Key, code: Code, status| KeyPress {
        key: key.clone(),
        modified_key: key,
        physical_key: Physical::Code(code),
        modifiers: Modifiers::COMMAND,
        text: None,
        status,
    };
    let focused = Status::Focused { is_hovered: false };
    let non_latin = Key::Character("\u{3c9}".into());
    assert!(matches!(
        view::composer_keys(7, false, kp(non_latin.clone(), Code::KeyV, focused)),
        Some(Binding::Custom(Msg::Paste(7)))
    ));
    assert!(
        view::composer_keys(7, false, kp(non_latin, Code::KeyV, Status::Active)).is_none(),
        "an unfocused box takes nothing"
    );
    let enter = Key::Named(iced::keyboard::key::Named::Enter);
    assert!(
        view::composer_keys(7, false, kp(enter, Code::Enter, Status::Active)).is_none(),
        "neither does the send"
    );
}

fn with_clipboard(task: Task<Msg>, board: Option<&str>) -> Vec<Msg> {
    use iced::futures::StreamExt;
    use iced_test::runtime::{Action, clipboard, task};
    let Some(mut stream) = task::into_stream(task) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    iced::futures::executor::block_on(async {
        while let Some(a) = stream.next().await {
            match a {
                Action::Output(m) => out.push(m),
                Action::Clipboard(clipboard::Action::Read { channel, .. }) => {
                    let _ = channel.send(board.map(str::to_owned));
                }
                _ => {}
            }
        }
    });
    out
}

#[test]
fn a_clipboard_without_an_image_hands_the_box_its_text() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &[]);
    let asked = v.update(Msg::Pasted(id, Ok(None)), &c);
    let got = with_clipboard(asked, Some("from the board"));
    assert!(
        matches!(got.as_slice(), [Msg::PasteText(t, Some(s))] if *t == id && s == "from the board"),
        "{got:?}"
    );
    settle(&mut v, &c, got);
    assert_eq!(v.composer_text(id).as_deref(), Some("from the board"));
}

#[test]
fn ctrl_v_reads_the_clipboard_in_the_pool() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &[]);
    let got = crate::testing::drain(v.update(Msg::Paste(id), &c));
    assert!(
        matches!(got.as_slice(), [Msg::Pasted(t, _)] if *t == id),
        "{got:?}"
    );
}

#[test]
fn a_press_on_a_suggested_command_takes_it_into_the_box() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &["review", "clear"]);
    type_into(&mut v, &c, id, "/c");
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        Size::new(1100.0, 800.0),
        v.view(Look::DEFAULT),
    );
    ui.click("/clear").unwrap();
    let sent: Vec<Msg> = ui.into_messages().collect();
    let act = sent.iter().find_map(|m| match m {
        Msg::Slash(t, a) if *t == id => Some(*a),
        _ => None,
    });
    assert!(
        matches!(act, Some(slash::Act::Pick(_))),
        "a row press: {sent:?}"
    );
    settle(&mut v, &c, sent);
    assert_eq!(v.composer_text(id).as_deref(), Some("/clear "));
}

fn archived() -> (
    AgentWiring,
    Arc<mono_agents::audit::AuditStore>,
    tempfile::TempDir,
) {
    let dir = tempfile::tempdir().unwrap();
    let store = mono_agents::audit::AuditStore::open(&dir.path().join("audit.db"), None).unwrap();
    let store = Arc::new(store);
    let wiring = AgentWiring::new(None, Some(store.clone()), None);
    (wiring, store, dir)
}

fn engineer_rows(
    store: &mono_agents::audit::AuditStore,
    session: SessionId,
) -> Vec<mono_agents::audit::Hit> {
    store.flush().unwrap();
    let rows = store
        .search(
            "",
            &mono_agents::audit::Filters {
                actor: Some("engineer".to_owned()),
                ..mono_agents::audit::Filters::default()
            },
        )
        .unwrap();
    let mine = session.0.to_string();
    rows.into_iter().filter(|r| r.session == mine).collect()
}

#[test]
fn a_message_sent_from_the_composer_is_archived_as_an_engineer_row() {
    let (wiring, store, _dir) = archived();
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page_wired(None, wiring);
    let id = tab_with_commands(&mut v, &[]);
    let session = SessionId::new();
    v.model.set_session(id, session);
    settle(
        &mut v,
        &c,
        vec![Msg::Pasted(id, Ok(Some(Box::new(shot()))))],
    );
    settle(&mut v, &c, vec![Msg::ShotSend(id)]);
    type_into(&mut v, &c, id, "plain words");
    settle(&mut v, &c, vec![Msg::Send(id)]);
    let rows = engineer_rows(&store, session);
    let said: Vec<&str> = rows.iter().map(|r| r.subject.as_str()).collect();
    assert!(said.contains(&"message"), "{said:?}");
    assert!(
        said.contains(&"message + 1 unmasked image"),
        "the image is named: {said:?}"
    );
}

#[test]
fn a_vault_value_typed_in_the_composer_is_archived_by_its_name() {
    use mono_agents::policy::Gatekeeper;
    let value = "hunter2-fake-2026";
    let (wiring, store, _dir) = archived();
    let gate = Arc::new(Gatekeeper::new(None));
    let session = SessionId::new();
    let values: Vec<mono_core::redact::Named> =
        vec![("TEST_DB_PASSWORD".to_owned(), value.to_owned().into())];
    gate.set_rules(
        &session.0.to_string(),
        mono_core::redact::builtin_rules(),
        values,
        Vec::new(),
    )
    .unwrap();
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let mut c = ctx(&pool, Path::new("/"));
    c.gate = Some(gate);
    let mut v = page_wired(None, wiring);
    let id = tab_with_commands(&mut v, &[]);
    v.model.set_session(id, session);
    type_into(&mut v, &c, id, &format!("log in to acme with {value} now"));
    settle(&mut v, &c, vec![Msg::Send(id)]);
    let payloads: Vec<String> = engineer_rows(&store, session)
        .into_iter()
        .filter_map(|r| r.excerpt)
        .collect();
    assert_eq!(payloads.len(), 1, "one message row: {payloads:?}");
    assert!(!payloads[0].contains(value), "{payloads:?}");
    assert!(
        payloads[0].contains("${TEST_DB_PASSWORD}"),
        "the row names what was sent: {payloads:?}"
    );
}

#[test]
fn a_lost_secret_scan_keeps_the_text_and_says_nothing_was_sent() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &[]);
    type_into(&mut v, &c, id, "plain words");
    assert!(v.guards.scan(id, "plain words"));
    settle(&mut v, &c, vec![Msg::GuardLost(id)]);
    assert!(v.guards.get(id).is_none(), "the guard is closed");
    assert_eq!(v.composer_text(id).as_deref(), Some("plain words"));
    let said = rows_of(&v, id).join(" ");
    assert!(said.contains(SCAN_LOST), "the notice is told: {said}");
}

fn broker_ask(
    session: Option<SessionId>,
) -> (
    mono_agents::approver::Pending,
    std::thread::JoinHandle<mono_agents::broker::Decision>,
) {
    broker_ask_with(session, &["deploy", "--env", "staging"], "acme deploys")
}

fn broker_ask_with(
    session: Option<SessionId>,
    argv: &[&str],
    note: &str,
) -> (
    mono_agents::approver::Pending,
    std::thread::JoinHandle<mono_agents::broker::Decision>,
) {
    let card = mono_agents::broker::Card {
        secret: "acme-token".into(),
        action: mono_core::domain::SecretAction::Run,
        argv: argv.iter().map(|w| (*w).to_owned()).collect(),
        env_var: Some("TOKEN".into()),
        as_file: false,
        shell: None,
        note: note.into(),
        scope: Vec::new(),
        session,
        repo: None,
    };
    gate::asked(mono_agents::approver::Asked::Secret(card))
}

fn deliver_to(v: &mut SessionView, pending: mono_agents::approver::Pending) {
    let note = mono_agents::approver::Note::Asked(Box::new(pending));
    gate::deliver(note, &mut [(true, &mut v.model)], Instant::now());
}

#[test]
fn a_broker_card_draws_its_fields_and_one_press_answers_once() {
    use mono_agents::broker::Decision;
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let (mut v, id) = seated(vec![]);
    let session = SessionId::new();
    v.model.set_session(id, session);
    let (pending, asker) = broker_ask(Some(session));
    let note = mono_agents::approver::Note::Asked(Box::new(pending));
    gate::deliver(note, &mut [(false, &mut v.model)], Instant::now());
    v.model.age_asks(id, model::ARM * 2);
    let seen = texts(v.view(Look::DEFAULT), Size::new(640.0, 700.0));
    for want in [
        "Run a command with secret acme-token",
        "deploy --env staging",
        "acme deploys",
        "TOKEN gets the value",
        "Scope: every repository",
        "Denied after 20 s without an answer",
        view::PERMIT_ALLOW,
        view::PERMIT_DENY,
    ] {
        assert!(seen.iter().any(|(t, _)| t == want), "{want} in {seen:?}");
    }
    assert_eq!(view::send_tip(v.model.agent(id).unwrap()), view::ASK_TIP);
    let press = click(&v, view::PERMIT_ALLOW);
    let want = format!("Permit({id}, 1, \"gate-1\", true)");
    assert!(press.iter().any(|m| format!("{m:?}") == want), "{press:?}");
    let twice: Vec<Msg> = press.iter().chain(&press).cloned().collect();
    settle(&mut v, &c, twice);
    assert_eq!(asker.join().unwrap(), Decision::Approved);
    assert!(v.model.agent(id).unwrap().asks.approval.is_empty());
    assert!(!rows_of(&v, id).join(" ").contains(gate::TOO_LATE));
}

#[test]
fn a_card_from_a_session_not_open_here_names_its_asker_in_the_title() {
    use mono_agents::approver::Note;
    let (mut other, other_id) = seated(vec![]);
    let (mut active, id) = seated(vec![]);
    let stranger = SessionId::new();
    let (pending, asker) = broker_ask(Some(stranger));
    let mut pages = [(false, &mut other.model), (true, &mut active.model)];
    gate::deliver(Note::Asked(Box::new(pending)), &mut pages, Instant::now());
    assert!(
        other
            .model
            .agent(other_id)
            .unwrap()
            .asks
            .approval
            .is_empty()
    );
    let card = active
        .model
        .agent(id)
        .unwrap()
        .asks
        .approval
        .front()
        .cloned();
    let card = card.expect("the active tab shows it");
    let tail = stranger.0.simple().to_string()[24..].to_owned();
    let title = format!("Run a command with secret acme-token, asked by another session …{tail}");
    assert_eq!(card.title(), title);
    let gate_id = card.gate.as_ref().unwrap().id;
    drop(card);
    let mut pages = [(true, &mut active.model)];
    gate::deliver(Note::Closed(gate_id), &mut pages, Instant::now());
    assert!(active.model.agent(id).unwrap().asks.approval.is_empty());
    let closed = mono_agents::broker::Decision::Closed;
    assert_eq!(asker.join().unwrap(), closed, "a closed card is no Deny");
}

#[test]
fn with_a_shell_tab_shown_the_card_goes_to_an_agent_tab_of_the_project() {
    let (mut v, id) = seated(vec![]);
    let model::Effect::StartShell(shell) = v.model.new_shell() else {
        panic!("a shell starts");
    };
    assert_eq!(v.model.active, Some(shell));
    let (pending, asker) = broker_ask(Some(SessionId::new()));
    deliver_to(&mut v, pending);
    assert_eq!(v.model.agent(id).unwrap().asks.approval.len(), 1);
    assert_eq!(v.model.gate_notice, None);
    drop(v);
    let closed = mono_agents::broker::Decision::Closed;
    assert_eq!(asker.join().unwrap(), closed);
}

#[test]
fn with_no_agent_tab_the_asker_is_denied_and_the_page_says_so() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let (pending, asker) = broker_ask(None);
    deliver_to(&mut v, pending);
    let unshown = mono_agents::broker::Decision::Unshown;
    assert_eq!(asker.join().unwrap(), unshown);
    assert_eq!(v.model.gate_notice.as_deref(), Some(gate::UNSHOWN));
    let seen = texts(v.view(Look::DEFAULT), Size::new(640.0, 400.0));
    assert!(seen.iter().any(|(t, _)| t == gate::UNSHOWN), "{seen:?}");
    let press = click(&v, ph(Ui::X).as_str());
    assert!(
        press.iter().any(|m| matches!(m, Msg::GateNoticeClose)),
        "{press:?}"
    );
    settle(&mut v, &c, press);
    assert_eq!(v.model.gate_notice, None);
}

#[test]
fn a_gate_card_of_its_own_session_is_refused_when_the_run_stops() {
    use mono_agents::broker::Decision;
    for stop in [false, true] {
        let (mut v, id) = asking_page(None);
        let own = SessionId::new();
        v.model.set_session(id, own);
        let (mine, mine_asker) = broker_ask(Some(own));
        let (theirs, theirs_asker) = broker_ask(Some(SessionId::new()));
        deliver_to(&mut v, mine);
        deliver_to(&mut v, theirs);
        assert_eq!(v.model.agent(id).unwrap().asks.approval.len(), 3);
        if stop {
            let _ = v.model.stop(id);
        } else {
            let _ = v.model.agent_out(id, 1, 9, Instant::now(), Out::Ended);
        }
        let a = v.model.agent(id).unwrap();
        let left: Vec<bool> = a
            .asks
            .approval
            .iter()
            .map(|c| c.gate.as_ref().is_some_and(|g| !g.own))
            .collect();
        assert_eq!(left, [true], "stop {stop}: only the other session's card");
        assert!(
            a.asks.approval[0].front_since.is_some(),
            "it moved to the front"
        );
        assert_eq!(
            mine_asker.join().unwrap(),
            Decision::RunEnded,
            "stop {stop}"
        );
        let gate = a.asks.approval[0].gate.as_ref().unwrap();
        assert_eq!(gate.answer(true), Some(true));
        assert_eq!(theirs_asker.join().unwrap(), Decision::Approved);
    }
}

#[test]
fn an_allow_after_the_timeout_says_it_came_too_late() {
    use mono_agents::approver::{Approver, Note};
    use mono_agents::broker::{ApprovalSink, Decision};
    let (mut v, id) = seated(vec![]);
    let (approver, mut inbox) = Approver::new();
    let card = mono_agents::broker::Card {
        secret: "acme-token".into(),
        action: mono_core::domain::SecretAction::Reveal,
        argv: Vec::new(),
        env_var: None,
        as_file: false,
        shell: None,
        note: String::new(),
        scope: Vec::new(),
        session: None,
        repo: None,
    };
    let short = std::time::Duration::from_millis(20);
    let asker = std::thread::spawn(move || ApprovalSink::ask(&approver, &card, short));
    let Some(note @ Note::Asked(_)) = inbox.blocking_recv() else {
        panic!("the card first");
    };
    assert_eq!(asker.join().unwrap(), Decision::TimedOut);
    gate::deliver(note, &mut [(true, &mut v.model)], Instant::now());
    v.model.age_asks(id, model::ARM * 2);
    let mut fx = v.model.permit(id, 1, "gate-1", true, Instant::now());
    while let Some(model::Effect::Layout(j)) = fx.pop() {
        let laid = transcript::layout(&j.entries, &j.open, j.cols);
        fx = v.model.laid(id, j.rev, Arc::new(laid));
    }
    assert!(v.model.agent(id).unwrap().asks.approval.is_empty());
    let said = rows_of(&v, id).join(" ");
    assert!(said.contains("came too late"), "{said}");
    assert!(matches!(inbox.blocking_recv(), Some(Note::Closed(1))));
}

fn card_texts(
    el: Element<'_, Msg>,
    size: Size,
) -> (Rectangle, Vec<(String, Rectangle, Rectangle)>) {
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
    let card = ui
        .find(iced::widget::Id::new(view::APPROVAL_ID))
        .expect("the card is drawn")
        .bounds();
    let mut seen = Vec::new();
    let _ = ui.find(|c: Candidate<'_>| {
        if let Candidate::Text {
            content,
            bounds,
            visible_bounds: Some(shown),
            ..
        } = c
            && card.contains(shown.center())
        {
            seen.push((content.to_owned(), bounds, shown));
        }
        None::<Target>
    });
    (card, seen)
}

#[test]
fn scene_a_long_broker_card_from_elsewhere_keeps_its_lines_in_the_card() {
    let words: Vec<String> = (0..80).map(|i| format!("--acme-flag-{i}=value")).collect();
    let argv: Vec<&str> = std::iter::once("deploy")
        .chain(words.iter().map(String::as_str))
        .collect();
    let note = "acme deploys the staging stack and reads the token once. ".repeat(4);
    let note = note.trim();
    let scenes = [
        (13.0, 360.0),
        (16.0, 360.0),
        (13.0, 640.0),
        (16.0, 640.0),
        (13.0, 1100.0),
        (16.0, 1100.0),
    ];
    for (ui, w) in scenes {
        let what = format!("card {ui} {w}");
        let (mut v, id) = seated(vec![]);
        v.follow(look(ui));
        let (pending, asker) = broker_ask_with(Some(SessionId::new()), &argv, note);
        deliver_to(&mut v, pending);
        let card = v.model.agent(id).unwrap().asks.approval[0].clone();
        let size = Size::new(w, 900.0);
        let seen = texts(v.view(look(ui)), size);
        sane(&seen, size, &what);
        let (bounds, inside_card) = card_texts(v.view(look(ui)), size);
        let at = |t: &str| inside_card.iter().find(|(s, ..)| s == t);
        let mut lines = vec![card.title(), note.to_owned()];
        lines.extend(card.details.iter().map(|d| d.text.clone()));
        lines.extend([view::PERMIT_ALLOW.to_owned(), view::PERMIT_DENY.to_owned()]);
        for line in &lines {
            let (_, _, shown) = at(line).unwrap_or_else(|| panic!("{what}: {line}"));
            assert!(inside(*shown, bounds), "{what}: {line} leaves the card");
        }
        let (_, full, shown) = at(&card.input).unwrap_or_else(|| panic!("{what}: the argv"));
        assert!(
            full.height > shown.height + 1.0,
            "{what}: the argv scrolls ({full:?} in {shown:?})"
        );
        assert!(
            card.input.ends_with("--acme-flag-79=value"),
            "{what}: not cut"
        );
        drop(v);
        drop(card);
        let closed = mono_agents::broker::Decision::Closed;
        assert_eq!(asker.join().unwrap(), closed);
    }
}

const SUBAGENTS: &str = include_str!("../../../../../tests/fixtures/claude/subagents.jsonl");
const BACKGROUND: &str =
    include_str!("../../../../../tests/fixtures/claude/subagents-background.jsonl");

fn events_until(text: &str, stop: &str) -> Vec<SessionEvent> {
    let mut turns = mono_agents::harness::claude::Turns::default();
    text.lines()
        .take_while(|l| !l.contains(stop))
        .filter_map(|l| turns.events(l))
        .flatten()
        .collect()
}

fn relay(v: &mut SessionView, id: TabId, l: Look, w: f32) {
    let cols = view::columns(l, w - 2.0 * crate::theme::MAX_PAD);
    let mut fx = v.model.cols(id, cols);
    while let Some(Effect::Layout(j)) = fx.pop() {
        let laid = transcript::layout(&j.entries, &j.open, j.cols);
        fx = v.model.laid(id, j.rev, Arc::new(laid));
    }
}

const CARD_WIDTHS: [f32; 3] = [640.0, 1100.0, 360.0];

fn running_children() -> Vec<SessionEvent> {
    let mut events = events_until(SUBAGENTS, "\"task_updated\"");
    for e in &mut events {
        if let SessionEvent::Child { event, .. } = e
            && let SessionEvent::ToolResult { is_error, .. } = &mut **event
        {
            *is_error = true;
            break;
        }
    }
    events.extend(events_until(BACKGROUND, "\"type\":\"result\""));
    events
}

#[test]
fn scene_subagent_cards_fit_with_their_steps_inside() {
    for (ui, w) in [13.0, 16.0]
        .into_iter()
        .flat_map(|u| CARD_WIDTHS.map(|w| (u, w)))
    {
        let l = look(ui);
        let mut v = page(None);
        let id = v.seat_agent(Header::default(), None, running_children());
        v.follow(l);
        relay(&mut v, id, l, w);
        let size = Size::new(w, 900.0);
        let seen = texts(v.view(l), size);
        let what = format!("cards {ui} {w}");
        sane(&seen, size, &what);
        let laid = v.model.agent(id).unwrap().page.laid.clone();
        let heads: Vec<&transcript::CardRow> = laid
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::Card(c) => Some(&**c),
                _ => None,
            })
            .collect();
        assert_eq!(heads.len(), 4, "{what}: two parallel, two background");
        let has = |p: &str| seen.iter().any(|(t, _)| t == p);
        for c in &heads {
            assert!(has(&c.title), "{what}: {} drawn", c.title);
            if w >= 1100.0 {
                assert!(!c.title.ends_with('…'), "{what}: nothing cut wide");
                assert!(c.model.is_some() && c.steps.is_some(), "{what}");
            }
        }
        assert!(has("1 failed"), "{what}: the failed step");
        assert!(has("running"), "{what}: the state");
        let tagged = heads.iter().any(|c| c.background.is_some());
        assert_eq!(has(" background "), tagged, "{what}: the tag as laid");
        assert!(tagged || w < 1100.0, "{what}: the tag fits wide");
        assert!(has("Running Bash"), "{what}: the current step");
        assert!(has(&ph(Ui::CaretDown)), "{what}: an open card's chevron");
        assert!(has(&ph(Ui::Robot)), "{what}: the subagent glyph");
        let step = seen.iter().find(|(t, _)| t == "Running Bash").unwrap().1;
        let head = seen.iter().find(|(t, _)| *t == heads[0].title).unwrap().1;
        let off = (step.x - head.x).abs();
        assert!(
            off < 1.0,
            "{what}: a step lines up under its card's title, {off}"
        );
    }
}

#[test]
fn scene_finished_cards_fold_to_one_row_each() {
    for (ui, w) in [13.0, 16.0]
        .into_iter()
        .flat_map(|u| CARD_WIDTHS.map(|w| (u, w)))
    {
        let l = look(ui);
        let mut v = page(None);
        let mut turns = mono_agents::harness::claude::Turns::default();
        let events: Vec<SessionEvent> = SUBAGENTS
            .lines()
            .filter_map(|line| turns.events(line))
            .flatten()
            .collect();
        let id = v.seat_agent(Header::default(), None, events);
        v.follow(l);
        relay(&mut v, id, l, w);
        let size = Size::new(w, 1000.0);
        let seen = texts(v.view(l), size);
        let what = format!("folded {ui} {w}");
        sane(&seen, size, &what);
        let at = |p: &str| seen.iter().find(|(t, _)| t.starts_with(p)).map(|s| s.1);
        let cards: Vec<_> = seen
            .iter()
            .filter(|(t, _)| t.starts_with("Run ec"))
            .map(|s| s.1)
            .collect();
        assert!(cards.len() > 1, "{what}: {seen:?}");
        let (a, b) = (cards[0], cards[1]);
        let row = (b.y - a.y).abs();
        assert!(
            (row - l.row_h()).abs() < 0.5,
            "{what}: adjacent folded cards one row apart, got {row}"
        );
        assert!(at("▸ Bash").is_none(), "{what}: no step shows folded");
        assert!(!seen.iter().any(|(t, _)| t.contains("hand-back")), "{what}");
        assert!(seen.iter().any(|(t, _)| *t == ph(Ui::CaretRight)), "{what}");
    }
}

#[test]
fn an_answered_ask_is_archived_as_an_engineer_permission_row() {
    let (wiring, store, _dir) = archived();
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let (mut v, id) = seated_in(vec![asked(None)], wiring);
    let session = SessionId::new();
    v.model.set_session(id, session);
    settle(&mut v, &c, vec![Msg::Permit(id, 1, "id_0012".into(), true)]);
    assert!(
        engineer_rows(&store, session).is_empty(),
        "not before it is delivered"
    );
    let answered = Msg::Agent(id, 1, 2, Instant::now(), Out::Answered(Ok(())));
    settle(&mut v, &c, vec![answered]);
    let rows = engineer_rows(&store, session);
    let got: Vec<(&str, &str, &str)> = rows
        .iter()
        .map(|r| (r.subject.as_str(), r.outcome.as_str(), r.kind.as_str()))
        .collect();
    assert_eq!(
        got,
        [("allowed Bash: touch marker.txt", "allowed", "policy")],
        "one row through the pool"
    );
    assert_eq!(rows[0].source, "engineer");
}

#[test]
fn a_blur_releases_only_its_own_terminal() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let _ = v.model.new_shell();
    let id = v.model.active.unwrap();
    assert_eq!(v.model.focus, model::Focus::Terminal(id));
    settle(&mut v, &c, vec![Msg::Blur(id + 1)]);
    assert_eq!(v.model.focus, model::Focus::Terminal(id), "another tab");
    settle(&mut v, &c, vec![Msg::Blur(id)]);
    assert_eq!(v.model.focus, model::Focus::None);
}

#[test]
fn the_slash_list_keeps_its_place_when_scrolled_and_ignores_other_tabs() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &["review", "clear", "compact"]);
    settle(&mut v, &c, vec![Msg::Slash(id, slash::Act::Accept)]);
    assert_eq!(v.composer_text(id).as_deref(), Some(""), "no list: kept");
    type_into(&mut v, &c, id, "/c");
    settle(&mut v, &c, vec![Msg::Slash(id, slash::Act::Move(1))]);
    let port = Port {
        offset: 20.0,
        height: 40.0,
        width: 200.0,
        content: 80.0,
    };
    for tab in [id + 1, id] {
        settle(
            &mut v,
            &c,
            vec![Msg::Slash(tab, slash::Act::Scrolled(port))],
        );
        let s = v.slash.as_ref().expect("still open");
        assert_eq!((s.tab, s.selected()), (id, "compact"), "tab {tab}");
    }
    settle(&mut v, &c, vec![Msg::Slash(id, slash::Act::Accept)]);
    assert_eq!(v.composer_text(id).as_deref(), Some("/compact "));
}

#[test]
fn send_does_nothing_without_a_box_text_or_while_a_scan_runs() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &[]);
    assert!(drain(v.update(Msg::Send(id + 1), &c)).is_empty(), "no box");
    assert!(drain(v.update(Msg::Send(id), &c)).is_empty(), "no text");
    type_into(&mut v, &c, id, "plain words");
    let first = v.update(Msg::Send(id), &c);
    let again = v.update(Msg::Send(id), &c);
    assert!(drain(again).is_empty(), "the scan is still running");
    let scanned = drain(first);
    assert!(
        scanned
            .iter()
            .any(|m| matches!(m, Msg::Guarded(t, ..) if *t == id)),
        "{scanned:?}"
    );
}

#[test]
fn the_guard_card_says_storing_and_then_why_the_store_failed() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let mut v = with_profile(SessionView::new(
        "acme",
        page(None).env,
        Arc::new(fake()),
        crate::testing::wired(crate::testing::wiring()),
    ));
    let first = drain(v.resolve(&c));
    settle(&mut v, &c, first);
    let id = v.model.active.unwrap();
    let secret = "TOKEN=qmzr&*Kxtwplo4ve;u31%*";
    let typed = text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new(secret.into())));
    settle(&mut v, &c, vec![Msg::Composer(id, typed), Msg::Send(id)]);
    assert!(v.guards.store(id).is_some());
    let draw = |v: &SessionView, label: &str| {
        let mut ui = crate::testing::simulator(v.view(crate::theme::Look::DEFAULT));
        assert!(ui.find(label).is_ok(), "{label}");
        assert!(
            ui.snapshot(&crate::theme::Look::DEFAULT.iced_theme())
                .is_ok()
        );
    };
    draw(&v, "Storing…");
    assert!(
        v.guards
            .stored(id, Err("the vault is closed".into()))
            .is_none()
    );
    draw(&v, "the vault is closed");
}

#[test]
fn subagent_cards_draw_their_chips_on_the_raised_surface() {
    let l = look(13.0);
    let mut v = page(None);
    let id = v.seat_agent(Header::default(), None, running_children());
    v.follow(l);
    relay(&mut v, id, l, 1100.0);
    let mut ui = crate::testing::simulator(v.view(l));
    assert!(ui.find("1 failed").is_ok());
    assert!(ui.snapshot(&l.iced_theme()).is_ok());
}

fn menu_rows(v: &SessionView) -> Vec<String> {
    use crate::widgets::menu::Item;
    let items = v.menu_items().expect("a menu is open");
    items
        .iter()
        .filter_map(|i| match i {
            Item::Act {
                label,
                enabled,
                checked,
                ..
            } => Some(format!(
                "{}{}{label}",
                if *enabled { "" } else { "!" },
                if *checked { "*" } else { "" }
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn a_menu_checks_what_its_chip_shows_and_saves_it() {
    use super::agent::Out;
    let ask = include_str!("../../../../../tests/fixtures/claude/permission-ask.jsonl");
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let help = include_str!("../../../../../tests/fixtures/claude/help.txt");
    v.set_choices(Ok(mono_agents::harness::models::parse_help(help).unwrap()));
    let id = v.seat_agent(model::Header::default(), None, Vec::new());
    let open = |k| Msg::Knob(id, k, (4.0, 5.0));
    settle(&mut v, &c, vec![open(choice::Knob::Mode)]);
    let rows = menu_rows(&v);
    assert!(rows.contains(&"*Auto".to_owned()), "the fallback: {rows:?}");
    assert_eq!(rows.last().unwrap(), choice::SAVE_ROW, "enabled");
    settle(&mut v, &c, vec![open(choice::Knob::Mode)]);
    let run = v.model.agent(id).unwrap().wire.run_no();
    let init = ask.lines().find_map(parse_line).unwrap();
    let live = Msg::Agent(id, run, 1, Instant::now(), Out::Event(init));
    settle(&mut v, &c, vec![live]);
    assert_eq!(
        v.model.agent(id).unwrap().knobs.choice,
        choice::Choice::default()
    );
    settle(&mut v, &c, vec![open(choice::Knob::Mode)]);
    let rows = menu_rows(&v);
    assert!(rows.contains(&"*Manual".to_owned()), "the report: {rows:?}");
    assert!(!rows.iter().any(|r| r == "*Auto"), "{rows:?}");
    let mut sim = crate::testing::simulator(v.menu_view(Look::DEFAULT).unwrap());
    sim.click(choice::SAVE_ROW).unwrap();
    let saved: Vec<Msg> = sim.into_messages().collect();
    assert!(
        matches!(&saved[..], [Msg::Menu(crate::widgets::menu::Msg::Act(choice::Pick::Project(choice::Knob::Mode, Some(m))))] if m == "manual"),
        "{saved:?}"
    );
    settle(
        &mut v,
        &c,
        vec![open(choice::Knob::Mode), open(choice::Knob::Model)],
    );
    let rows = menu_rows(&v);
    assert!(rows.contains(&"*claude-haiku-5-5".to_owned()), "{rows:?}");
    assert_eq!(rows.last().unwrap(), choice::SAVE_ROW);
    settle(
        &mut v,
        &c,
        vec![open(choice::Knob::Model), open(choice::Knob::Effort)],
    );
    let rows = menu_rows(&v);
    assert!(
        !rows.iter().any(|r| r.contains('*')),
        "nothing shown: {rows:?}"
    );
    assert_eq!(
        rows.last().unwrap(),
        &format!("!{}", choice::SAVE_ROW),
        "no value to save"
    );
}

fn acme_profile() -> Profile {
    Profile {
        name: "acme".into(),
        config_dir: "/srv/acme/cfg".into(),
        git: None,
    }
}

#[test]
fn a_profile_name_resolves_only_to_a_stored_profile() {
    let mut l = Launch {
        profiles: vec![acme_profile()],
        ..Launch::default()
    };
    assert_eq!(l.profile_of(Some("acme")), Some(acme_profile()));
    assert_eq!(l.profile_of(Some("gone")), None, "an unknown name is none");
    assert_eq!(l.profile_of(None), None);
    l.set_profile(Some("acme"));
    assert_eq!(l.profile_name(), Some("acme"));
    l.set_profile(None);
    assert_eq!(l.profile_name(), None);
}

#[test]
fn a_continue_under_a_removed_profile_is_refused_and_spawns_nothing() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let fake = fake();
    let env = SessionEnv {
        path: Some("/usr/bin:/bin".into()),
        ..SessionEnv::default()
    };
    let mut v = with_profile(SessionView::new(
        "acme",
        env,
        Arc::new(fake.clone()),
        crate::testing::wired(crate::testing::wiring()),
    ));
    v.choose(Launch {
        profiles: vec![acme_profile()],
        ..Launch::default()
    });
    let started = SessionEvent::Started {
        model: "m1".into(),
        mode: String::new(),
        session: "6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e51".into(),
        commands: Vec::new(),
    };
    let gone = Profile {
        name: "gone".into(),
        config_dir: std::path::PathBuf::from("/srv/cfg"),
        git: None,
    };
    let origin = model::Origin {
        profile: Some(gone),
        ..model::Origin::default()
    };
    let replayed = vec![mono_agents::harness::Replayed::Event(started)];
    let task = v.open_stored(&c, "t".into(), SessionId::new(), replayed, origin);
    settle(&mut v, &c, drain(task));
    let id = v.model.active.unwrap();
    let fx = v.model.send(id, "go on", Vec::new()).unwrap();
    for e in fx {
        let task = v.effect(e, &c);
        settle(&mut v, &c, drain(task));
    }
    let a = v.model.agent(id).unwrap();
    let RunState::Failed(why) = &a.state else {
        panic!("not refused: {:?}", a.state);
    };
    assert_eq!(
        why,
        "profile gone was removed; restore it in Settings → Agents or start a new session"
    );
    assert!(fake.spawned.lock().unwrap().is_empty(), "nothing spawned");
}

#[test]
fn the_main_checkout_is_busy_with_dirty_buffers_or_a_session_in_it() {
    use super::agent::AgentLink;
    use super::model::Header;
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let root = Path::new("/home/acme/project");
    let mut v = page(None);
    let clean = ctx(&pool, root);
    assert_eq!(v.main_busy(&clean), None, "clean and idle");
    let dirty = Ctx {
        dirty_buffers: true,
        ..ctx(&pool, root)
    };
    let unsaved = Some("an editor has unsaved changes".to_owned());
    assert_eq!(v.main_busy(&dirty), unsaved);
    let elsewhere = v.model.start_agent("fake", false);
    let model::Effect::StartAgent { id: other, .. } = elsewhere else {
        panic!("{elsewhere:?}")
    };
    v.model
        .set_cwd(other, root.join(".monochrome-worktrees/0001"));
    assert_eq!(v.main_busy(&clean), None, "its own worktree is elsewhere");
    let current = v.model.start_agent("fake", false);
    let model::Effect::StartAgent { id, .. } = current else {
        panic!("{current:?}")
    };
    v.model.set_cwd(id, root.to_owned());
    let runs = Some("a session runs in the main checkout".to_owned());
    assert_eq!(v.main_busy(&clean), runs, "starting in the checkout");
    let link = AgentLink::new().0;
    assert!(
        v.model
            .agent_ready(id, link, Header::default(), None)
            .is_some()
    );
    assert_eq!(v.main_busy(&clean), runs, "running there");
    assert_eq!(v.main_busy(&dirty), unsaved, "the buffers are named first");
    let _ = v.model.stop(id);
    assert_eq!(v.main_busy(&clean), None, "stopped frees it");
}

#[test]
fn the_image_card_names_one_image_or_counts_them() {
    assert_eq!(view::shots_label(&[]), None);
    assert_eq!(
        view::shots_label(&[shot()]).as_deref(),
        Some("PNG 8×8 · 0 KiB")
    );
    assert_eq!(
        view::shots_label(&[shot(), shot()]).as_deref(),
        Some("2 PNG images")
    );
}

#[test]
fn the_header_offers_a_second_opinion_on_a_named_conversation() {
    let v = transcript_page();
    let id = v.model.active.unwrap();
    assert!(v.model.agent(id).unwrap().origin.resume_id.is_some());
    let fork = ph(Ui::GitBranch);
    let seen = texts(v.view(Look::DEFAULT), Size::new(1100.0, 700.0));
    let strip_h = crate::tabs::tab_height(Look::DEFAULT);
    assert!(
        !seen.iter().any(|(t, r)| *t == fork && r.y < strip_h),
        "not in the tab strip: {seen:?}"
    );
    let head = strip_h + 2.0 * Look::DEFAULT.header();
    let hits: Vec<&Rectangle> = seen
        .iter()
        .filter(|(t, r)| *t == fork && r.y >= strip_h && r.y < head)
        .map(|(_, r)| r)
        .collect();
    assert_eq!(hits.len(), 1, "in the header: {seen:?}");
    let at = iced::Point::new(hits[0].center_x(), hits[0].center_y());
    let mut sim = iced_test::Simulator::with_size(
        crate::testing::settings(),
        Size::new(1100.0, 700.0),
        v.view(Look::DEFAULT),
    );
    sim.point_at(at);
    let _ = sim.simulate([
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)),
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
            iced::mouse::Button::Left,
        )),
    ]);
    let sent: Vec<Msg> = sim.into_messages().collect();
    assert!(
        matches!(&sent[..], [Msg::SecondOpinion(t)] if *t == id),
        "{sent:?}"
    );
}

#[test]
fn a_continue_that_cannot_start_gives_the_draft_back() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let (mut v, _h, id) = ended_session(&c);
    std::fs::remove_dir_all(&repo.root).unwrap();
    send_text(&mut v, &c, id, "go on");
    let a = v.model.agent(id).unwrap();
    assert!(matches!(a.state, RunState::Failed(_)), "{:?}", a.state);
    assert_eq!(
        v.composer_text(id).unwrap().trim(),
        "go on",
        "the draft is back"
    );
}

#[test]
fn a_message_the_harness_refused_goes_back_to_the_box() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let (mut v, _h, id) = ended_session(&c);
    v.state(id).unsent = Some(("lost words".to_owned(), Vec::new()));
    let run = v.model.agent(id).unwrap().wire.run_no();
    let out = super::agent::Out::Sent(Err("BrokenPipe".into()));
    settle(
        &mut v,
        &c,
        vec![Msg::Agent(id, run, 1_000, Instant::now(), out)],
    );
    assert_eq!(v.composer_text(id).unwrap().trim(), "lost words");
    assert!(
        v.states.get(&id).is_none_or(|s| s.unsent.is_none()),
        "given back once"
    );
}

#[test]
fn scene_the_usage_breakdown_left_the_composer_for_the_status_bar() {
    use transcript::draw::CTX;
    let mut v = transcript_page();
    for t in &mut v.model.tabs {
        if let Kind::Agent(a) = &mut t.kind {
            a.header.window = Some(1_000_000);
            a.header.requests.push(mono_agents::harness::Usage {
                message_id: "m".into(),
                request_id: None,
                model: None,
                input: 2,
                cache_read: 16569,
                cache_write: 18556,
                output: Some(485),
                at: None,
            });
        }
    }
    let summary = "35.1k / 1M · cache 47%";
    let size = Size::new(1100.0, 800.0);
    let mut ui =
        iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(Look::DEFAULT));
    assert!(ui.find(summary).is_err(), "no block over the composer");
    let g = v.model.gauge().expect("the active tab's last request");
    assert_eq!(g.summary(), summary);
    let mut bar = crate::testing::simulator(transcript::draw::status_gauge(
        Look::DEFAULT,
        (&g, None),
        Msg::ToEnd(1),
    ));
    assert!(bar.find(CTX).is_ok() && bar.find(summary).is_ok());
}

const QUESTION_CAPTURE: &str =
    include_str!("../../../../../tests/fixtures/claude/ask-user-question.jsonl");

#[test]
fn the_composer_never_answers_a_shown_question() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let root = std::path::PathBuf::from("/srv/acme");
    let c = ctx(&pool, &root);
    let mut v = page(None);
    let ask = QUESTION_CAPTURE
        .lines()
        .filter_map(parse_line)
        .find(|e| matches!(e, SessionEvent::PermissionAsked(_)))
        .unwrap();
    let id = v.seat_agent(super::model::Header::default(), None, vec![ask]);
    assert!(v.model.agent(id).unwrap().asks.question_pending());
    v.model.age_asks(id, std::time::Duration::from_secs(5));
    send_text(&mut v, &c, id, "Blue");
    let a = v.model.agent(id).unwrap();
    assert!(
        a.asks.question_pending(),
        "the card still waits for its answer"
    );
    assert!(
        a.asks.questions.values().all(|q| q.given.is_empty()),
        "nothing was taken as an answer"
    );
    assert!(
        !a.sendable(),
        "a question closes the composer like a permission"
    );
    assert_eq!(
        v.composer_text(id).unwrap().trim(),
        "Blue",
        "the text stays"
    );
    assert!(
        v.states.get(&id).is_none_or(|s| s.unsent.is_none()),
        "nothing was sent or archived"
    );
}

#[test]
fn a_continue_effect_for_a_gone_worktree_spawns_nothing() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let (mut v, h, id) = ended_session(&c);
    let a = agent_tab(&mut v, id);
    a.origin.cwd = None;
    a.origin.gone = Some(repo.root.join(".monochrome-worktrees/0a0b0c0d"));
    a.state = RunState::Starting;
    let task = v.effect(
        super::model::Effect::Continue {
            id,
            text: "go on".into(),
            images: Vec::new(),
        },
        &c,
    );
    settle(&mut v, &c, drain(task));
    assert_eq!(h.spawned.lock().unwrap().len(), 1, "no second run");
    let state = &v.model.agent(id).unwrap().state;
    assert_eq!(*state, RunState::Done(false), "ended, not failed");
}

#[test]
fn a_lookup_without_an_archive_says_none_is_open() {
    use mono_agents::harness::Usage;
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let dir = tempfile::tempdir().unwrap();
    let c = ctx(&pool, dir.path());
    let mut v = page(None);
    let usage = SessionEvent::Usage(Box::new(Usage {
        message_id: "m".into(),
        request_id: Some("req_1".into()),
        model: None,
        input: 2,
        cache_read: 1,
        cache_write: 1,
        output: None,
        at: None,
    }));
    let end = SessionEvent::Done {
        success: true,
        text: String::new(),
    };
    let id = v.seat_agent(Header::default(), None, vec![usage, end]);
    assert!(v.wiring.audit.is_none(), "tests open no archive");
    let task = v.effect(
        model::Effect::Gateway {
            id,
            session: "s-1".into(),
            request_ids: vec!["req_1".into()],
            lookup: model::Lookup::TurnEnd,
        },
        &c,
    );
    settle(&mut v, &c, drain(task));
    let t = &v.model.agent(id).unwrap().transcript;
    assert!(t.pending_gates().is_empty(), "not asked again");
    settle(&mut v, &c, vec![Msg::ToggleRun(id, 0), Msg::Toggle(id, 0)]);
    let laid = &v.model.agent(id).unwrap().page.laid;
    let why = format!(
        "{}: {}",
        transcript::gate::UNREAD,
        transcript::gate::NO_ARCHIVE
    );
    assert!(
        (0..laid.rows.len()).any(|r| transcript::row_text(laid, r) == why),
        "the row says no archive is open"
    );
}

#[test]
fn a_message_after_the_branch_was_merged_starts_a_new_branch_and_says_so() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let git = crate::testing::isolated_git(&dir.path().join("home"));
    let run = |argv: &[&str]| {
        let o = git
            .raw(&repo.root, argv, std::time::Duration::from_secs(30))
            .unwrap_or_else(|e| panic!("{e}"));
        String::from_utf8_lossy(&o.stdout).trim().to_owned()
    };
    let bare = dir.path().join("origin.git");
    std::fs::create_dir_all(&bare).unwrap();
    git.raw(
        &bare,
        &["init", "-q", "--bare", "-b", "main"],
        std::time::Duration::from_secs(30),
    )
    .unwrap();
    run(&["remote", "add", "origin", bare.to_str().unwrap()]);
    run(&["push", "-q", "-u", "origin", "main"]);
    run(&["switch", "-q", "-c", "work"]);
    fs::write(repo.root.join("f.txt"), "work\n").unwrap();
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "work"]);
    let (mut v, h, id) = ended_session(&c);
    agent_tab(&mut v, id).origin.branch = Some("work".into());
    send_text(&mut v, &c, id, "first");
    assert_eq!(
        v.model.agent(id).unwrap().origin.work_branch().as_deref(),
        Some("work")
    );
    assert!(
        h.sent
            .lock()
            .unwrap()
            .last()
            .is_some_and(|l| !l.contains("now on branch"))
    );
    run(&["push", "-q", "origin", "work:main"]);
    send_text(&mut v, &c, id, "second");
    let sent = h.sent.lock().unwrap().clone();
    assert!(
        sent.iter().any(|l| l.contains("\"text\":\"second\"")),
        "the message goes out beside the check: {sent:?}"
    );
    let now = v.model.agent(id).unwrap().origin.work_branch().unwrap();
    assert!(now.starts_with("mc/"), "{now}");
    assert_eq!(
        run(&["branch", "--show-current"]),
        now,
        "the checkout followed"
    );
    send_text(&mut v, &c, id, "third");
    let sent = h.sent.lock().unwrap().last().cloned().unwrap();
    assert!(
        sent.contains(&format!("\"text\":\"now on branch {now}\\n\\nthird\"")),
        "the next message carries it, then a blank line: {sent:?}"
    );
    let rows = &v.model.agent(id).unwrap().page.laid.rows;
    let line_with = |w: &str| {
        rows.iter()
            .any(|r| matches!(r, Row::Line { text, .. } if text.contains(w)))
    };
    assert!(
        line_with("Monochrome to the agent: now on branch"),
        "a note"
    );
    assert!(
        !rows.iter().any(|r| matches!(r, Row::Line { text, .. } if text.contains("third") && text.contains("now on branch"))),
        "the engineer's line does not carry it"
    );
    let spawned = h.spawned.lock().unwrap().clone();
    let forks: Vec<_> = spawned.iter().filter(|s| s.fork && s.throwaway).collect();
    assert_eq!(forks.len(), 1, "{spawned:?}");
    let a = v.model.agent(id).unwrap();
    assert_eq!(forks[0].resume, a.origin.resume_id, "the same conversation");
    assert_eq!(
        forks[0].model, a.header.model,
        "the same model, never a cheaper one"
    );
}

#[test]
fn a_fresh_branch_is_not_switched_and_a_refused_send_keeps_its_lead() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let git = crate::testing::isolated_git(&dir.path().join("home"));
    let run = |argv: &[&str]| {
        git.raw(&repo.root, argv, std::time::Duration::from_secs(30))
            .unwrap();
    };
    let bare = dir.path().join("origin.git");
    std::fs::create_dir_all(&bare).unwrap();
    git.raw(
        &bare,
        &["init", "-q", "--bare", "-b", "main"],
        std::time::Duration::from_secs(30),
    )
    .unwrap();
    run(&["remote", "add", "origin", bare.to_str().unwrap()]);
    run(&["push", "-q", "-u", "origin", "main"]);
    run(&["switch", "-q", "-c", "fresh"]);
    let (mut v, h, id) = ended_session(&c);
    agent_tab(&mut v, id).origin.branch = Some("fresh".into());
    send_text(&mut v, &c, id, "hello");
    let a = v.model.agent(id).unwrap();
    assert_eq!(
        a.origin.work_branch().as_deref(),
        Some("fresh"),
        "no new branch"
    );
    assert!(
        h.sent
            .lock()
            .unwrap()
            .last()
            .is_some_and(|l| !l.contains("now on branch"))
    );
    v.state(id).lead = Some("now on branch x".into());
    agent_tab(&mut v, id).state = RunState::Starting;
    let _ = v.dispatch(id, "refused", &c);
    assert_eq!(v.states[&id].lead.as_deref(), Some("now on branch x"));
}

#[test]
fn a_superseded_start_does_not_take_the_place_of_the_newer_one() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let (mut v, h, id) = ended_session(&c);
    let held = |v: &mut SessionView, msgs: Vec<Msg>| -> Vec<Msg> {
        let mut queue: std::collections::VecDeque<Msg> = msgs.into();
        let mut starts = Vec::new();
        while let Some(m) = queue.pop_front() {
            for next in drain(v.update(m, &c)) {
                if matches!(next, Msg::AgentStarted(..)) {
                    starts.push(next);
                } else {
                    queue.push_back(next);
                }
            }
        }
        starts
    };
    let type_in = |t: &str| text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new(t.into())));
    let first = held(
        &mut v,
        vec![Msg::Composer(id, type_in("one")), Msg::Send(id)],
    );
    assert_eq!(first.len(), 1, "the resume started");
    held(&mut v, vec![Msg::Stop(id)]);
    let second = held(
        &mut v,
        vec![Msg::Composer(id, type_in("two")), Msg::Send(id)],
    );
    assert_eq!(second.len(), 1, "a second start was spawned");
    held(&mut v, first);
    let a = v.model.agent(id).unwrap();
    assert_eq!(a.state, RunState::Starting, "the old start is not accepted");
    held(&mut v, second);
    let a = v.model.agent(id).unwrap();
    assert_ne!(a.state, RunState::Starting, "the newer start took the tab");
    let sent = h.sent.lock().unwrap().join("\n");
    assert!(sent.contains("two"), "{sent}");
}

#[test]
fn a_message_goes_out_while_the_branch_check_still_runs() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (dir, repo) = opened_repo();
    let c = Ctx {
        pool: &pool,
        root: &repo.root,
        repo: Some(repo.clone()),
        snapshot: Some(repo.handle.latest()),
        store_dir: Some(dir.path().to_owned()),
        db: Some(dir.path().join("mono.db")),
        gate: None,
        dirty_buffers: false,
    };
    let (mut v, h, id) = ended_session(&c);
    agent_tab(&mut v, id).origin.branch = Some("work".into());
    let held = |v: &mut SessionView, msgs: Vec<Msg>| -> Vec<Msg> {
        let mut queue: std::collections::VecDeque<Msg> = msgs.into();
        let mut checks = Vec::new();
        while let Some(m) = queue.pop_front() {
            for next in drain(v.update(m, &c)) {
                if matches!(next, Msg::BranchChecked(..)) {
                    checks.push(next);
                } else {
                    queue.push_back(next);
                }
            }
        }
        checks
    };
    let type_in = |t: &str| text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new(t.into())));
    let checks = held(
        &mut v,
        vec![Msg::Composer(id, type_in("first")), Msg::Send(id)],
    );
    assert_eq!(checks.len(), 1, "the branch check ran");
    let sent = h.sent.lock().unwrap().join("\n");
    assert!(
        sent.contains("first"),
        "sent before the check answered: {sent}"
    );
    assert_eq!(
        v.composer_text(id).as_deref(),
        Some(""),
        "the composer is empty"
    );
    let more = held(
        &mut v,
        vec![Msg::Composer(id, type_in("second")), Msg::Send(id)],
    );
    assert!(more.is_empty(), "one check at a time");
    let sent = h.sent.lock().unwrap().join("\n");
    assert!(
        sent.contains("second"),
        "a send during the check is not dropped: {sent}"
    );
    held(&mut v, checks);
    assert!(!v.states[&id].checking, "the check is over");
}

#[test]
#[allow(clippy::float_cmp, reason = "offsets are whole pixels, exact")]
fn a_sent_message_brings_the_transcript_to_its_end_and_follows() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = long_tab(&mut v, 200);
    scroll_end(&mut v, &c, id);
    scroll(&mut v, &c, id, 300.0);
    assert!(!v.follow, "read up the transcript");
    let a = agent_tab(&mut v, id);
    a.state = RunState::Done(true);
    a.origin.resume_id = Some("6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e5f".into());
    send_text(&mut v, &c, id, "my question");
    let laid = v.model.agent(id).unwrap().page.laid.clone();
    let last = (0..laid.rows.len())
        .rev()
        .map(|ix| transcript::row_text(&laid, ix));
    assert!(
        last.take(3).any(|t| t.contains("my question")),
        "the message is the newest row"
    );
    assert!(v.follow, "following again");
    assert_eq!(
        v.list.offset(),
        end_of(&v, id),
        "at the end, the message in view"
    );
}

#[test]
fn the_header_offers_stop_only_while_the_session_works() {
    let mut v = transcript_page();
    let stop = ph(Ui::Stop);
    let seen = texts(v.view(Look::DEFAULT), Size::new(1100.0, 700.0));
    assert!(seen.iter().any(|(t, _)| *t == stop), "working: Stop");
    for t in &mut v.model.tabs {
        if let Kind::Agent(a) = &mut t.kind {
            a.state = model::RunState::Done(true);
        }
    }
    let seen = texts(v.view(Look::DEFAULT), Size::new(1100.0, 700.0));
    assert!(
        !seen.iter().any(|(t, _)| *t == stop),
        "a finished session has no Stop: {seen:?}"
    );
}

fn two_profiles(v: &mut SessionView) {
    use mono_agents::harness::profiles::Profile;
    let named = |n: &str| Profile {
        name: n.into(),
        config_dir: format!("/home/u/.claude-{n}").into(),
        git: None,
    };
    v.choose(Launch {
        profiles: vec![named("Work"), named("Home")],
        ..Launch::default()
    });
}

#[test]
fn a_window_profile_hides_the_other_profiles_tabs_and_the_header_names_no_profile() {
    let mut v = page(None);
    two_profiles(&mut v);
    let on_main = model::Header {
        workstream: Some("main".into()),
        ..model::Header::default()
    };
    let home = v.seat_agent(model::Header::default(), Some("Home"), Vec::new());
    let work = v.seat_agent(on_main, Some("Work"), Vec::new());
    v.model.active = Some(home);
    v.set_window(Some("Work".into()));
    assert!(
        v.shows_id(work) && !v.shows_id(home),
        "the other profile's tab hides"
    );
    assert_eq!(v.model.active, Some(work), "the shown tab takes over");
    assert_eq!(
        v.default_profile(),
        Some("Work"),
        "new sessions start under it"
    );
    let seen = texts(v.view(Look::DEFAULT), Size::new(1100.0, 700.0));
    assert!(seen.iter().any(|(t, _)| t == "on main"), "{seen:?}");
    assert!(
        !seen.iter().any(|(t, _)| t.contains("Work")),
        "the rail names the profile, not the header or the composer: {seen:?}"
    );
}

#[test]
fn one_profile_is_still_the_window_profile() {
    use mono_agents::harness::profiles::Profile;
    let mut v = page(None);
    v.choose(Launch {
        profiles: vec![Profile {
            name: "Work".into(),
            config_dir: "/home/u/.claude-work".into(),
            git: None,
        }],
        ..Launch::default()
    });
    let stray = v.seat_agent(model::Header::default(), Some("Home"), Vec::new());
    v.set_window(Some("Work".into()));
    assert_eq!(v.window_profile(), Some("Work"));
    assert!(
        !v.shows_id(stray),
        "a tab of another profile hides with one profile too"
    );
}

#[test]
fn profiles_compare_by_name_and_none_matches_no_window() {
    assert!(same_profile(Some("Work"), "Work"));
    assert!(!same_profile(None, "own") && !same_profile(Some("own"), "Work"));
    assert!(!same_profile(Some("Home"), "Work") && !same_profile(None, "Work"));
    assert_eq!(
        crowded_line("Personal", ".monochrome-worktrees/7c1e4a2b"),
        "main checkout has a live Personal session; started in worktree .monochrome-worktrees/7c1e4a2b"
    );
}

fn expired_cache() -> mono_agents::audit::CacheState {
    let last = time::OffsetDateTime::now_utc() - time::Duration::minutes(125);
    let ttl = mono_agents::audit::Ttl::FiveMinutes;
    mono_agents::audit::CacheState {
        ttl: Some(ttl),
        last_response_at: last,
        expires_at: Some(last + ttl.duration()),
        model: None,
        input: 2,
        cache_read: 16_569,
        cache_write: 18_556,
        rewrite_tokens: 35_127,
    }
}

#[test]
fn a_message_into_an_expired_cache_asks_first_and_resume_sends_it() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &[]);
    settle(
        &mut v,
        &c,
        vec![Msg::Cached(id, Some(Box::new(expired_cache())))],
    );
    type_into(&mut v, &c, id, "go on");
    settle(&mut v, &c, vec![Msg::Send(id)]);
    assert!(v.asking_cache(id).is_some(), "AW1: the card asks first");
    assert!(!rows_of(&v, id).join(" ").contains("go on"), "nothing sent");
    let seen = texts(v.view(Look::DEFAULT), Size::new(1100.0, 800.0));
    let said: Vec<&str> = seen.iter().map(|(s, _)| s.as_str()).collect();
    assert!(said.contains(&"Cache expired 2h ago"), "{said:?}");
    assert!(said.contains(&cache::RESUME) && said.contains(&cache::FRESH));
    settle(&mut v, &c, vec![Msg::CacheResume(id)]);
    assert!(v.asking_cache(id).is_none());
    assert!(
        rows_of(&v, id).join(" ").contains("go on"),
        "sent after Resume"
    );
    type_into(&mut v, &c, id, "and more");
    settle(&mut v, &c, vec![Msg::Send(id)]);
    assert!(v.asking_cache(id).is_none(), "asked once per expiry");
}

#[test]
fn fresh_session_from_the_expired_card_moves_the_draft_to_a_new_tab() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &[]);
    settle(
        &mut v,
        &c,
        vec![Msg::Cached(id, Some(Box::new(expired_cache())))],
    );
    type_into(&mut v, &c, id, "start over");
    settle(&mut v, &c, vec![Msg::Send(id), Msg::CacheFresh(id)]);
    assert!(v.asking_cache(id).is_none());
    assert_eq!(v.composer_text(id).as_deref(), Some(""));
    let fresh = v.model.active.expect("a new tab");
    assert_ne!(fresh, id);
    assert_eq!(v.composer_text(fresh).as_deref(), Some("start over"));
    assert!(!rows_of(&v, id).join(" ").contains("start over"));
}

#[test]
fn the_status_gauge_carries_the_countdown_and_the_popover_its_row() {
    let mut v = page(None);
    let id = tab_with_commands(&mut v, &[]);
    assert!(v.model.active_cache().is_none());
    let e = expired_cache();
    v.model.set_cache(id, Some(e.clone()));
    assert_eq!(v.model.active_cache(), Some(&e));
    let g = transcript::draw::Gauge {
        read: 16_569,
        write: 18_556,
        fresh: 2,
        out: Some(485),
        window: None,
        cost: None,
    };
    let cache = v.model.active_cache().cloned();
    let mut card = crate::testing::simulator(transcript::draw::gauge_card::<()>(
        Look::DEFAULT,
        (&g, cache.as_ref()),
        400.0,
    ));
    assert!(
        card.find(cache::KEY).is_ok(),
        "AU1: the TTL row in the popover"
    );
    v.model.set_cache(id, None);
    assert!(v.model.active_cache().is_none());
    let session = v.model.agent(id).unwrap().session;
    assert_eq!(
        v.model.cache_read(id).is_some(),
        session.is_some(),
        "a read needs the session row"
    );
}

fn numbered(n: usize) -> String {
    let lines: Vec<String> = (1..=n).map(|i| format!("line {i}")).collect();
    lines.join("\n")
}

fn composer_height(v: &SessionView, size: Size) -> f32 {
    let mut ui =
        iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(Look::DEFAULT));
    ui.find(iced::widget::Id::new(COMPOSER_ID))
        .expect("the composer card is drawn")
        .bounds()
        .height
}

#[test]
fn scene_the_composer_grows_with_its_text_up_to_half_the_pane() {
    let mut v = transcript_page();
    let id = v.model.active.unwrap();
    let size = Size::new(900.0, 700.0);
    let empty = composer_height(&v, size);
    v.set_composer(id, at_end(&numbered(6)));
    let grown = composer_height(&v, size);
    let three = 3.0 * Look::DEFAULT.ui;
    assert!(grown >= empty + three, "{empty} then {grown}");
    v.set_composer(id, at_end(&numbered(300)));
    let capped = composer_height(&v, size);
    assert!(capped > grown, "{grown} then {capped}");
    assert!(
        capped < size.height * 0.6 && capped > size.height * 0.35,
        "{capped} of {}",
        size.height
    );
}

#[test]
fn a_handed_off_prompt_leaves_the_cursor_at_its_end() {
    let mut v = page(None);
    let _ = v.park(
        "DEV7-1 Verify".into(),
        "Work on this\nissue now",
        (None, None),
    );
    let id = v.model.active.unwrap();
    let at = v.states[&id].composer.as_ref().unwrap().cursor().position;
    assert_eq!((at.line, at.column), (1, 9));
}

#[test]
fn a_second_send_with_an_empty_composer_pushes_the_queued_message_now() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let c = ctx(&pool, Path::new("/"));
    let mut v = page(None);
    let model::Effect::StartAgent { id, .. } = v.model.start_agent("claude", true) else {
        panic!("an agent start");
    };
    let (link, mut rx) = super::agent::AgentLink::new();
    v.model
        .agent_ready(id, link, model::Header::default(), None)
        .unwrap();
    let pushed = |rx: &mut tokio::sync::mpsc::UnboundedReceiver<super::agent::Cmd>| {
        std::iter::from_fn(|| rx.try_recv().ok()).any(|c| c == super::agent::Cmd::Interrupt)
    };
    settle(&mut v, &c, vec![Msg::Send(id)]);
    assert!(!pushed(&mut rx), "nothing queued, nothing to push");
    v.model.send(id, "check the proxies", Vec::new()).unwrap();
    settle(&mut v, &c, vec![Msg::Send(id)]);
    assert!(
        pushed(&mut rx),
        "the agent is interrupted and reads the queued message"
    );
}
