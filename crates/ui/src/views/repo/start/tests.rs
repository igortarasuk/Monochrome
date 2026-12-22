use std::collections::VecDeque;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use iced::{Rectangle, Size};
use iced_test::selector::{Candidate, Target};
use mono_agents::harness::fake::FakeHarness;
use mono_agents::harness::{SessionEvent, SpawnSpec};
use mono_agents::policy::Gatekeeper;
use mono_core::domain::{Repo, RepoMeta, Stage, Task as Work, TaskId, TaskSource, Workstream};
use mono_core::domain::{SessionId, WorkstreamId};
use mono_core::events::Bus;
use mono_core::settings::{AgentSettings, Chosen, Settings, parse_profile};
use mono_core::store::{repos, tasks, workstreams};
use time::macros::datetime;

use super::*;
use crate::pool::Pool;
use crate::tabs::Tab;
use crate::testing::geometry::{inside, row_order};
use crate::testing::{drain, put};
use crate::views::repo::model::WorkspaceTab;
use crate::views::repo::{Msg as RepoMsg, RepoView};
use crate::views::session::choice::Knob;
use crate::views::session::model::{Kind, RunState};
use crate::views::session::{self, SessionEnv};

const HELP: &str = include_str!("../../../../../../tests/fixtures/claude/help.txt");
const FIXTURE: &str = include_str!("../../../../../../tests/fixtures/claude/session.jsonl");
const AUTO: &str =
    include_str!("../../../../../../tests/fixtures/claude/permission-auto-launch.jsonl");

fn exec(p: &Path, body: &str) {
    put(p, format!("#!/bin/sh\n{body}\n"));
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn gate() -> Arc<Gatekeeper> {
    Arc::new(Gatekeeper::new(None))
}

fn live(tab: TabId, session: Option<SessionId>, working: bool) -> Live {
    Live {
        tab,
        session,
        title: format!("tab {tab}"),
        model: Some("alias-a".into()),
        branch: Some("main".into()),
        about: None,
        profile: Some("work".into()),
        state: if working {
            RunState::Running
        } else {
            RunState::Stopped
        },
        working,
        hidden: false,
        question: false,
        avatar: if working {
            avatar::State::Working
        } else {
            avatar::State::Idle
        },
        face: Face {
            animal: avatar::Animal::Cat,
            plate: None,
        },
        knobs: Vec::new(),
    }
}

fn listed(id: SessionId, ended: bool) -> sessions::Listed {
    sessions::Listed {
        id,
        model: "alias-b".into(),
        title: Some("Fix the login".into()),
        branch: Some("ENG-1-login".into()),
        profile: None,
        started_at: datetime!(2026-01-02 03:04:05 UTC),
        ended_at: ended.then_some(datetime!(2026-01-02 04:00:00 UTC)),
        worktree: None,
        removed_worktree: None,
        synced_tip: None,
        synced_head: None,
        interrupted: false,
        name: None,
        archived: false,
    }
}

#[test]
fn the_sandbox_carries_the_home_resolved_at_boot() {
    let exe = Some(Path::new("/opt/acme/monochrome"));
    let home = mono_agents::harness::profiles::Home::from_env(Some("/home/acme".into()));
    let w = AgentWiring::new(Some(gate()), None, None).with_home(home.clone());
    assert_eq!(sandbox(&w, exe).unwrap().home, home);
}

#[test]
fn the_sandbox_names_what_is_missing() {
    let exe = Some(Path::new("/opt/acme/monochrome"));
    let none = crate::testing::wiring();
    assert!(sandbox(&none, exe).unwrap_err().contains("gatekeeper"));
    let w = AgentWiring::new(Some(gate()), None, Some("/run/acme.sock".into()));
    assert!(sandbox(&w, None).unwrap_err().contains("monochrome binary"));
    let sb = sandbox(&w, exe).unwrap();
    assert_eq!(sb.monochrome, Path::new("/opt/acme/monochrome"));
    assert_eq!(sb.socket.as_deref(), Some(Path::new("/run/acme.sock")));
    assert!(sb.gate.is_some());
    let h = harness(&none, exe);
    let spec = SpawnSpec {
        resume: None,
        fork: false,
        throwaway: false,
        mode: None,
        effort: None,
        cwd: Path::new("/"),
        project: Path::new("/"),
        model: None,
        profile: None,
        mcp_config: PathBuf::new(),
        path_env: std::ffi::OsStr::new(""),
        recorder: None,
        branch: None,
        allow: Vec::new(),
        system: None,
        plugins: Vec::new(),
    };
    let err = h.spawn(spec).unwrap_err().to_string();
    assert_eq!(
        err,
        "cannot start claude: the policy gatekeeper is not running"
    );
    assert_eq!(h.name(), "claude");
}

#[test]
fn rows_join_stored_and_live_newest_first() {
    let (a, b) = (SessionId::new(), SessionId::new());
    let mut later = listed(b, false);
    later.started_at = datetime!(2026-01-03 00:00:00 UTC);
    later.model = String::new();
    let loaded = Loaded {
        stored: vec![
            Stored {
                listed: later,
                about: RowAbout::default(),
                age: "1 h ago".into(),
                audited: None,
                worktree: None,
                kept: None,
            },
            Stored {
                listed: listed(a, true),
                about: RowAbout::default(),
                age: "2 d ago".into(),
                audited: Some(4),
                worktree: None,
                kept: None,
            },
        ],
        ..Loaded::default()
    };
    let tabs = [live(3, Some(b), true), live(5, None, false)];
    let rows = rows("acme", &tabs, &loaded);
    assert_eq!(rows.len(), 3);
    let states: Vec<&str> = rows.iter().map(|r| r.state.as_str()).collect();
    assert_eq!(
        states,
        ["working…", "ended", "stopped"],
        "the tab's word, else ended"
    );
    let profiles: Vec<Option<&str>> = rows.iter().map(|r| r.profile.as_deref()).collect();
    assert_eq!(
        profiles,
        [Some("work"), None, Some("work")],
        "stored, else the tab's"
    );
    assert_eq!(rows[0].key, RowKey::Tab(3), "a stored row with a tab");
    assert!(rows[0].working && rows[0].audited.is_none());
    assert_eq!(rows[0].model, "alias-a", "the tab's spawn model");
    assert_eq!(rows[1].key, RowKey::Stored(a));
    assert_eq!(
        (rows[1].audited, rows[1].age.as_str()),
        (Some(4), "2 d ago")
    );
    assert_eq!(rows[1].model, "alias-b");
    assert_eq!(rows[2].key, RowKey::Tab(5));
    let order = super::super::sessions::filter(&rows, "", &Filter::default());
    assert_eq!(order, [2, 0, 1], "an unstored tab is newest");
    assert_eq!(title(Some("main")), "Session on main");
    assert_eq!(title(None), "Session on a detached HEAD");
}

#[test]
fn a_row_without_a_model_says_model_dash_never_default() {
    let (a, b) = (SessionId::new(), SessionId::new());
    let mut bare = listed(a, true);
    bare.model = String::new();
    let loaded = Loaded {
        stored: vec![Stored {
            listed: bare,
            about: RowAbout::default(),
            age: "1 h ago".into(),
            audited: None,
            worktree: None,
            kept: None,
        }],
        ..Loaded::default()
    };
    let mut fresh = live(7, Some(b), true);
    fresh.model = None;
    let rows = rows("acme", &[fresh], &loaded);
    let models: Vec<&str> = rows.iter().map(|r| r.model.as_str()).collect();
    assert_eq!(models, ["model —", "model —"], "stored and live alike");
    let mut start = Start::default();
    assert_eq!(start.model_label(), "model —", "the chip says the same");
    let _ = start.set_knob(Knob::Model, Some("opus".into()));
    assert_eq!(start.model_label(), "opus");
}

#[test]
fn the_chips_wrap_whole_and_only_a_chip_wider_than_the_row_is_cut() {
    let l = Look::DEFAULT;
    let w = |t: &str| ui_width(t, l.meta()) + kit::chip::chip_extra(l, false, true);
    let chips = [
        (Chip::Model, "model-with-a-long-name".to_owned()),
        (Chip::Checkout, "Own worktree".to_owned()),
    ];
    let all = w(&chips[0].1) + w(&chips[1].1) + CHIP_GAP;
    let one = chip_rows(l, all + 1.0, &chips);
    assert_eq!(one.len(), 1, "everything fits one row");
    assert_eq!(one[0], chips.to_vec(), "whole, in order");
    let two = chip_rows(l, all - 1.0, &chips);
    assert_eq!(two.len(), 2, "the last chip wraps");
    assert_eq!(two[1], [chips[1].clone()]);
    let narrow = w("model-wi…");
    let cut = chip_rows(l, narrow, &chips);
    assert_eq!(cut.len(), 2, "one chip a row");
    assert!(cut[0][0].1.ends_with('…'), "{:?}", cut[0]);
    assert!(w(&cut[0][0].1) <= narrow + 0.5);
}

#[test]
fn picks_change_the_launch_and_say_what_to_store() {
    let mut s = Start::default();
    let work = Profile {
        name: "work".into(),
        config_dir: "/srv/acme/cfg".into(),
        git: None,
    };
    s.loaded = Arc::new(Loaded {
        profiles: vec![work.clone()],
        ..Loaded::default()
    });
    let listed = Launch {
        profile: Some(work.clone()),
        profiles: vec![work.clone()],
        ..Launch::default()
    };
    assert_eq!(s.launch(), listed, "nothing chosen takes the first profile");
    assert_eq!(s.model_label(), "model —");
    s.toggle(Chip::Model, (1.0, 2.0));
    assert_eq!(s.open.as_ref().unwrap().chip, Chip::Model);
    s.toggle(Chip::Checkout, (3.0, 4.0));
    assert_eq!(s.open.as_ref().unwrap().at, (3.0, 4.0));
    s.toggle(Chip::Checkout, (3.0, 4.0));
    assert!(s.open.is_none());
    let m = Pick::Model(Some("alias-a".into()));
    assert_eq!(s.pick(&m), Some(Save::Model(Some("alias-a".into()))));
    assert_eq!(
        s.launch(),
        Launch {
            model: Some("alias-a".into()),
            profile: Some(work.clone()),
            checkout: Checkout::Worktree,
            mode: None,
            effort: None,
            profiles: vec![work],
            bypass: false,
        }
    );
    let effort = s.set_knob(Knob::Effort, Some("high".into()));
    assert_eq!(effort, Save::Effort(Some("high".into())));
    let mode = s.set_knob(Knob::Mode, Some("plan".into()));
    assert_eq!(mode, Save::Mode(Some("plan".into())));
    assert_eq!(
        s.set_knob(Knob::Model, None),
        Save::Model(None),
        "the composer's model is the chip's"
    );
    let l = s.launch();
    assert_eq!(
        (l.model, l.mode.as_deref(), l.effort.as_deref()),
        (None, Some("plan"), Some("high"))
    );
    assert_eq!(s.pick(&Pick::Refresh), None);
    assert_eq!(s.pick(&Pick::Nothing), None);
}

#[test]
fn model_rows_come_from_help() {
    let mut s = Start::default();
    s.toggle(Chip::Model, (0.0, 0.0));
    let labels = |s: &Start| -> Vec<String> {
        s.items(&[])
            .unwrap()
            .iter()
            .filter_map(|i| match i {
                Item::Act { label, .. } => Some(label.clone()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(labels(&s), ["Reading models…", "Refresh models"]);
    let choices = mono_agents::harness::models::parse_help(HELP).unwrap();
    assert!(s.models_read(0, Ok(choices.clone())) || s.next_models() > 0);
    let seq = s.next_models();
    assert!(
        !s.models_read(seq + 1, Ok(choices.clone())),
        "an older read"
    );
    assert!(s.models_read(seq, Ok(choices.clone())));
    let mut want = choices.aliases;
    want.push("Refresh models".into());
    assert_eq!(labels(&s), want);
    Arc::make_mut(&mut s.loaded).chosen.model = Some("hand-typed".into());
    assert!(labels(&s).contains(&"hand-typed".to_owned()));
    let seq = s.next_models();
    s.models_read(seq, Err("claude not found on PATH".into()));
    assert!(labels(&s).contains(&"Models unavailable".to_owned()));
    assert!(s.loaded(0, Arc::default()) || s.next_load() > 0);
    let seq = s.next_load();
    assert!(!s.loaded(seq - 1, Arc::default()));
}

#[test]
fn a_start_without_any_profile_is_refused_before_spawn() {
    let rt = runtime();
    let (_dir, mut v, fake) = opened_under(&rt, AUTO, &[]);
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    assert!(fake.spawned.lock().unwrap().is_empty(), "nothing ran");
    let id = v.session_page.model.active.unwrap();
    let state = v.session_page.model.agent(id).unwrap().state.clone();
    let RunState::Failed(why) = state else {
        panic!("{state:?}")
    };
    assert_eq!(why, mono_agents::harness::profiles::NO_PROFILE);
}

fn bind(db: &Path, root: &Path) -> RepoId {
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
    let ws = Workstream {
        id: WorkstreamId::new(),
        task: task.id,
        repo: row.id,
        branch: "main".into(),
        merge_request: None,
        stage: Stage::Doing,
    };
    workstreams::insert(store.conn(), &ws).unwrap();
    row.id
}

fn stored_session(db: &Path, repo: RepoId, ended: bool) -> SessionId {
    let store = Store::open(db).unwrap();
    let rec = mono_agents::harness::Recorder::begin(
        &store,
        db.parent().unwrap(),
        None,
        "claude",
        "alias-a",
        datetime!(2026-01-02 03:04:05 UTC),
    )
    .unwrap();
    for line in FIXTURE.lines() {
        rec.append(line).unwrap();
    }
    let origin = sessions::Origin {
        repo,
        branch: Some("main".into()),
        title: "Fix the login".into(),
        profile: None,
    };
    sessions::set_origin(store.conn(), rec.id(), &origin).unwrap();
    if ended {
        rec.finish(&store, None, datetime!(2026-01-02 04:00:00 UTC))
            .unwrap();
    }
    rec.id()
}

#[test]
fn a_load_reads_profiles_choices_rows_and_audit_counts() {
    let dir = crate::testing::temp_repo();
    let db = dir.path().join("mono.db");
    let repo = bind(&db, &dir.path().join("repo"));
    let settings = Settings::open_at(&db).unwrap();
    let lines = vec![
        parse_profile("me = ~/.claude-me").unwrap(),
        parse_profile("work = /srv/acme/cfg").unwrap(),
    ];
    AgentSettings::set_profiles(&settings, &lines).unwrap();
    AgentSettings::choose_model(&settings, repo, Some("alias-a")).unwrap();
    AgentSettings::choose_profile(&settings, repo, Some("work")).unwrap();
    save(&db, repo, &Save::Mode(Some("plan".into()))).unwrap();
    save(&db, repo, &Save::Effort(Some("high".into()))).unwrap();
    let chosen = AgentSettings::chosen(&settings, repo).unwrap();
    assert_eq!(
        (chosen.mode.as_deref(), chosen.effort.as_deref()),
        (Some("plan"), Some("high"))
    );
    let (running, ended) = (
        stored_session(&db, repo, false),
        stored_session(&db, repo, true),
    );
    let audit = Arc::new(AuditStore::open(&dir.path().join("audit.db"), None).unwrap());
    for (kind, source) in [
        (
            mono_agents::audit::Kind::ToolCall,
            mono_agents::audit::Source::PreHook,
        ),
        (
            mono_agents::audit::Kind::Command,
            mono_agents::audit::Source::Shim,
        ),
        (
            mono_agents::audit::Kind::ToolCall,
            mono_agents::audit::Source::PostHook,
        ),
    ] {
        let mut e =
            mono_agents::audit::Entry::new(kind, "agent", "x", "allowed").with_source(source);
        e.session = Some(ended.0.to_string());
        audit.append(e).unwrap();
    }
    audit.flush().unwrap();
    let spec = LoadSpec {
        db: Some(db),
        repo: Some(repo),
        session: None,
        audit: Some(audit),
        gate: None,
        now: datetime!(2026-01-02 06:04:05 UTC).unix_timestamp(),
        known: std::collections::HashMap::new(),
        sync: None,
        home: mono_agents::harness::profiles::Home::default(),
    };
    let l = load(&spec);
    assert_eq!(l.error, None);
    let names: Vec<&str> = l.profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["me", "work"]);
    assert_eq!(l.chosen.model.as_deref(), Some("alias-a"));
    assert_eq!(l.chosen.profile.as_deref(), Some("work"));
    let by = |id: SessionId| l.stored.iter().find(|s| s.listed.id == id).unwrap();
    assert_eq!(by(ended).audited, Some(2));
    assert_eq!(by(running).audited, None, "counted once it ended");
    assert_eq!(by(ended).age, "3 h ago");
    let none = load(&LoadSpec {
        db: Some(dir.path().join("repo")),
        repo: Some(repo),
        session: None,
        audit: None,
        gate: None,
        now: 0,
        known: std::collections::HashMap::new(),
        sync: None,
        home: mono_agents::harness::profiles::Home::default(),
    });
    assert!(none.error.is_some_and(|e| e.contains("sessions")));
    assert!(save(&dir.path().join("repo"), repo, &Save::Model(None)).is_err());
}

#[test]
fn a_stored_transcript_replays_from_the_sessions_folder() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("mono.db");
    let store = Store::open(&db).unwrap();
    let r = Repo {
        id: RepoId::new(),
        path: dir.path().to_owned(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &r).unwrap();
    drop(store);
    let id = stored_session(&db, r.id, true);
    let store = Store::open(&db).unwrap();
    let got = replay(&store, dir.path(), id).unwrap();
    let started = |r: &Replayed| matches!(r, Replayed::Event(SessionEvent::Started { .. }));
    assert!(got.iter().any(started), "{got:?}");
    let err = replay(&store, dir.path(), SessionId::new()).unwrap_err();
    assert!(err.contains("gone"));
    let elsewhere = tempfile::tempdir().unwrap();
    assert!(
        replay(&store, elsewhere.path(), id)
            .unwrap_err()
            .contains("transcript")
    );
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

fn opened(rt: &tokio::runtime::Runtime) -> (tempfile::TempDir, RepoView, FakeHarness) {
    opened_with(rt, FIXTURE)
}

fn opened_with(
    rt: &tokio::runtime::Runtime,
    capture: &str,
) -> (tempfile::TempDir, RepoView, FakeHarness) {
    opened_under(rt, capture, &["Work = /srv/acme/cfg"])
}

fn opened_under(
    rt: &tokio::runtime::Runtime,
    capture: &str,
    profiles: &[&str],
) -> (tempfile::TempDir, RepoView, FakeHarness) {
    let (dir, mut v, fake, started) = opening(rt, capture, profiles);
    settle(&mut v, vec![started]);
    (dir, v, fake)
}

fn opening(
    rt: &tokio::runtime::Runtime,
    capture: &str,
    profiles: &[&str],
) -> (tempfile::TempDir, RepoView, FakeHarness, RepoMsg) {
    let dir = crate::testing::temp_repo();
    let root = dir.path().join("repo");
    let db = dir.path().join("mono.db");
    let id = bind(&db, &root);
    let lines: Vec<_> = profiles.iter().map(|l| parse_profile(l).unwrap()).collect();
    AgentSettings::set_profiles(&Settings::open_at(&db).unwrap(), &lines).unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    put(bin.join("help.txt"), HELP);
    exec(
        &bin.join("claude"),
        &format!("cat '{}'", bin.join("help.txt").display()),
    );
    let fake = FakeHarness::replay(capture.lines().map(str::to_owned).collect());
    let env = SessionEnv {
        path: Some(format!("{}:/usr/bin:/bin", bin.display()).into()),
        ..SessionEnv::default()
    };
    let pool = Pool::new(rt.handle().clone());
    let v = RepoView::new(
        id,
        "acme".into(),
        root.clone(),
        Some(db.clone()),
        pool,
        Bus::new(),
        crate::testing::wiring(),
    );
    let v = v.with_sessions(Arc::new(fake.clone()), env);
    let git = crate::testing::isolated_git(&dir.path().join("home"));
    let store = Store::open(&db).unwrap();
    let started = jobs::start(&root, Bus::new(), Some(store), None, git, Some(id));
    (dir, v, fake, RepoMsg::Started(started))
}

#[test]
fn a_handoff_sent_before_the_repository_opens_starts_once_it_opens() {
    let rt = runtime();
    let (_dir, mut v, fake, started) = opening(&rt, FIXTURE, &["Work = /srv/acme/cfg"]);
    let sent = drain(v.send_to_agent(
        "DEV7-1 Verify".into(),
        "Linear DEV7-1 context".into(),
        mono_core::settings::Checkout::Current,
    ));
    settle(&mut v, sent);
    settle(&mut v, vec![started]);
    let page = &v.session_page;
    let id = page.model.active.expect("a session tab");
    assert_eq!(page.model.tab(id).unwrap().title, "DEV7-1 Verify");
    let state = &page.model.agent(id).unwrap().state;
    assert!(!matches!(state, RunState::Failed(_)), "{state:?}");
    assert_eq!(page.composer_text(id).unwrap(), "Linear DEV7-1 context");
    assert_eq!(fake.spawned.lock().unwrap().len(), 1, "spawned once");
}

fn settle(v: &mut RepoView, msgs: Vec<RepoMsg>) {
    let mut queue: VecDeque<RepoMsg> = msgs.into();
    let mut n = 0;
    while let Some(m) = queue.pop_front() {
        n += 1;
        assert!(n < 20_000, "never quiet");
        queue.extend(drain(v.update(m)));
    }
}

#[test]
fn start_opens_a_session_tab_whose_composer_holds_the_opening() {
    let rt = runtime();
    let (_dir, mut v, fake) = opened(&rt);
    assert!(
        v.start.models.as_ref().is_some_and(Result::is_ok),
        "read from --help"
    );
    let pick = Pick::Model(Some(
        v.start.models.clone().unwrap().unwrap().aliases[0].clone(),
    ));
    settle(
        &mut v,
        vec![RepoMsg::Start(Msg::Menu(menu::Msg::Act(pick.clone())))],
    );
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    assert_eq!(v.start.notice, None);
    assert_eq!(v.model.tabs.active(), Some(&Tab::Session));
    let page = &v.session_page;
    let id = page.model.active.unwrap();
    assert_eq!(page.model.tab(id).unwrap().title, "ENG-1 Fix the widget");
    let composer = page.composer_text(id).unwrap();
    assert!(composer.trim().is_empty(), "no context in it: {composer}");
    assert!(fake.sent.lock().unwrap().is_empty(), "nothing is sent");
    let spawned = fake.spawned.lock().unwrap().clone();
    let told = spawned[0].system.clone().unwrap_or_default();
    assert!(
        told.contains("## Task") && told.contains("Fix the widget"),
        "{told}"
    );
    let Pick::Model(want) = pick else {
        unreachable!()
    };
    assert_eq!(spawned[0].model, want, "the chosen model reached the spawn");
    let row = v
        .model
        .sessions
        .iter()
        .find(|r| r.title == "ENG-1 Fix the widget");
    assert!(row.is_some(), "{:?}", v.model.sessions);
    let stored = v.start.loaded.stored.len();
    assert_eq!(stored, 1, "the row was stored and read back");
}

fn init_of(fixture: &str) -> (String, String) {
    fixture
        .lines()
        .find_map(|l| match mono_agents::harness::claude::parse_line(l)? {
            SessionEvent::Started { model, mode, .. } => Some((model, mode)),
            _ => None,
        })
        .unwrap()
}

fn init_msg(capture: &str, id: TabId, run: u64) -> RepoMsg {
    let e = capture
        .lines()
        .filter_map(mono_agents::harness::claude::parse_line)
        .find(|e| matches!(e, SessionEvent::Started { .. }))
        .unwrap();
    let out = session::agent::Out::Event(e);
    let at = std::time::Instant::now();
    RepoMsg::Session(session::Msg::Agent(id, run, 1 << 20, at, out))
}

fn save_for_project(knob: Knob, value: Option<&str>) -> RepoMsg {
    let pick = session::choice::Pick::Project(knob, value.map(str::to_owned));
    RepoMsg::Session(session::Msg::Menu(menu::Msg::Act(pick)))
}

#[test]
fn the_first_init_line_fills_an_empty_project_and_the_pool_keeps_a_saved_value() {
    let rt = runtime();
    let (dir, mut v, fake) = opened_with(&rt, AUTO);
    let db = dir.path().join("mono.db");
    let repo = repos::list(Store::open(&db).unwrap().conn()).unwrap()[0].id;
    let saved = || AgentSettings::chosen(&Settings::open_at(&db).unwrap(), repo).unwrap();
    assert_eq!(saved(), Chosen::default(), "nothing saved yet");
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    assert_eq!(
        fake.spawned.lock().unwrap()[0].mode.as_deref(),
        None,
        "nothing saved: the harness's argv falls back to auto"
    );
    let (model, mode) = init_of(AUTO);
    assert_eq!(mode, "auto", "the captured auto launch reports auto");
    let got = saved();
    assert_eq!(
        (got.model.as_deref(), got.mode.as_deref(), got.effort),
        (Some(model.as_str()), Some("auto"), None),
        "one write each; effort is not reported"
    );
    assert_eq!(v.start.launch().mode.as_deref(), Some("auto"));
    settle(
        &mut v,
        vec![
            save_for_project(Knob::Model, None),
            save_for_project(Knob::Mode, None),
        ],
    );
    assert_eq!(saved(), Chosen::default(), "emptied");
    let settings = Settings::open_at(&db).unwrap();
    AgentSettings::choose_mode(&settings, repo, Some("plan")).unwrap();
    AgentSettings::choose_model(&settings, repo, Some("opus")).unwrap();
    let id = v.session_page.model.active.unwrap();
    let run = v.session_page.model.agent(id).unwrap().wire.run_no();
    settle(&mut v, vec![init_msg(AUTO, id, run)]);
    assert_eq!(
        v.start.launch().mode.as_deref(),
        Some("plan"),
        "memory reads back what the pool kept"
    );
    let got = saved();
    assert_eq!(
        (got.model.as_deref(), got.mode.as_deref()),
        (Some("opus"), Some("plan")),
        "the pool re-read keeps a value saved meanwhile"
    );
}

#[test]
fn not_set_stays_empty_while_a_never_saved_knob_fills_once() {
    use mono_core::settings::{Scope, Setting};
    let rt = runtime();
    let (dir, mut v, _fake) = opened_with(&rt, AUTO);
    let db = dir.path().join("mono.db");
    let repo = repos::list(Store::open(&db).unwrap().conn()).unwrap()[0].id;
    let saved = || AgentSettings::chosen(&Settings::open_at(&db).unwrap(), repo).unwrap();
    let settings = Settings::open_at(&db).unwrap();
    let empty = Setting::AgentMode.parse("").unwrap();
    settings
        .write(&Scope::Repo(repo), Setting::AgentMode, &empty)
        .unwrap();
    assert_eq!(v.start.launch().mode, None, "memory has not read it");
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    let (model, _) = init_of(AUTO);
    let got = saved();
    assert_eq!(
        (got.model.as_deref(), got.mode.as_deref()),
        (Some(model.as_str()), None),
        "the pool fills the never saved model and refuses the mode"
    );
    assert!(got.is_unset(Setting::AgentMode), "still the explicit unset");
    assert_eq!(
        v.start.fill(vec![(Knob::Mode, "auto".into())]),
        None,
        "memory read it"
    );
    assert_eq!(v.start.launch().mode, None, "the chip falls back to auto");
    save(&db, repo, &Save::Fill(vec![(Knob::Mode, "auto".into())])).unwrap();
    assert_eq!(saved().mode, None, "the pool guard alone refuses");
    assert_eq!(v.start.set_knob(Knob::Mode, None), Save::Mode(None));
    assert!(
        v.start.fill(vec![(Knob::Mode, "auto".into())]).is_some(),
        "row removed"
    );
}

#[test]
fn a_confirmed_fill_then_not_set_is_not_refilled_by_the_next_turn() {
    use mono_core::settings::{Scope, Setting};
    let rt = runtime();
    let (dir, mut v, _fake) = opened_with(&rt, AUTO);
    let db = dir.path().join("mono.db");
    let repo = repos::list(Store::open(&db).unwrap().conn()).unwrap()[0].id;
    let saved = || AgentSettings::chosen(&Settings::open_at(&db).unwrap(), repo).unwrap();
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    assert_eq!(saved().mode.as_deref(), Some("auto"), "the first fill");
    assert_eq!(v.start.launch().mode.as_deref(), Some("auto"));
    let settings = Settings::open_at(&db).unwrap();
    let empty = Setting::AgentMode.parse("").unwrap();
    settings
        .write(&Scope::Repo(repo), Setting::AgentMode, &empty)
        .unwrap();
    let knobs = v.agents_changed();
    settle(&mut v, drain(knobs));
    assert_eq!(v.start.launch().mode, None, "memory read not set");
    let id = v.session_page.model.active.unwrap();
    let run = v.session_page.model.agent(id).unwrap().wire.run_no();
    assert!(
        v.session_page
            .model
            .agent(id)
            .unwrap()
            .knobs
            .unasked(Knob::Mode),
        "this run asked no mode, so the turn proposes a fill"
    );
    settle(&mut v, vec![init_msg(AUTO, id, run)]);
    let got = saved();
    assert_eq!(got.mode, None, "the next turn writes nothing back");
    assert!(got.is_unset(Setting::AgentMode), "the row stays empty");
    assert_eq!(v.start.launch().mode, None, "the chip falls back to auto");
}

fn settle_saves(v: &mut RepoView, msgs: Vec<RepoMsg>) -> Vec<Save> {
    let mut queue: VecDeque<RepoMsg> = msgs.into();
    let mut saves = Vec::new();
    let mut n = 0;
    while let Some(m) = queue.pop_front() {
        n += 1;
        assert!(n < 20_000, "never quiet");
        if let RepoMsg::Start(Msg::Saved(save, _)) = &m {
            saves.push(save.clone());
        }
        queue.extend(drain(v.update(m)));
    }
    saves
}

#[test]
fn one_init_line_fills_both_knobs_in_one_save_and_one_read() {
    let rt = runtime();
    let (dir, mut v, _fake) = opened_with(&rt, AUTO);
    let db = dir.path().join("mono.db");
    let repo = repos::list(Store::open(&db).unwrap().conn()).unwrap()[0].id;
    let saves = settle_saves(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    let (model, mode) = init_of(AUTO);
    let want = Save::Fill(vec![(Knob::Model, model.clone()), (Knob::Mode, mode)]);
    assert_eq!(saves, [want], "one job, so one reload after it");
    let got = AgentSettings::chosen(&Settings::open_at(&db).unwrap(), repo).unwrap();
    assert_eq!(got.model, Some(model));
}

#[test]
fn a_failed_fill_is_tried_again_by_the_next_init_line() {
    let rt = runtime();
    let (dir, mut v, _fake) = opened_with(&rt, AUTO);
    let db = dir.path().join("mono.db");
    let repo = repos::list(Store::open(&db).unwrap().conn()).unwrap()[0].id;
    let saved = || AgentSettings::chosen(&Settings::open_at(&db).unwrap(), repo).unwrap();
    let mode = |m: u32| std::fs::set_permissions(&db, std::fs::Permissions::from_mode(m));
    mode(0o444).unwrap();
    let tried = settle_saves(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    mode(0o644).unwrap();
    assert_eq!(tried.len(), 1, "the fill was tried");
    let notice = v.start.notice.clone().unwrap_or_default();
    assert!(notice.starts_with("not saved:"), "{notice}");
    assert_eq!(saved(), Chosen::default(), "nothing was written");
    let id = v.session_page.model.active.unwrap();
    let run = v.session_page.model.agent(id).unwrap().wire.run_no();
    settle(&mut v, vec![init_msg(AUTO, id, run)]);
    let (model, auto) = init_of(AUTO);
    let got = saved();
    assert_eq!(
        (got.model, got.mode),
        (Some(model), Some(auto)),
        "the next turn fills again"
    );
    assert_eq!(v.start.launch().mode.as_deref(), Some("auto"), "read back");
}

#[test]
fn only_a_never_saved_knob_is_fillable() {
    use mono_core::settings::Setting;
    let c = Chosen {
        model: Some("opus".into()),
        unset: vec![Setting::AgentEffort],
        ..Chosen::default()
    };
    let got = Knob::ALL.map(|k| (k, fillable(&c, k)));
    assert_eq!(
        got,
        [
            (Knob::Model, false),
            (Knob::Mode, true),
            (Knob::Effort, false)
        ]
    );
    assert!(Knob::ALL.iter().all(|k| fillable(&Chosen::default(), *k)));
}

#[test]
fn a_session_pick_or_a_bypass_report_never_becomes_the_project_setting() {
    let rt = runtime();
    let (dir, mut v, _fake) = opened_with(&rt, AUTO);
    let db = dir.path().join("mono.db");
    let repo = repos::list(Store::open(&db).unwrap().conn()).unwrap()[0].id;
    let saved = || AgentSettings::chosen(&Settings::open_at(&db).unwrap(), repo).unwrap();
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    let empty = vec![
        save_for_project(Knob::Model, None),
        save_for_project(Knob::Mode, None),
    ];
    settle(&mut v, empty);
    assert_eq!(saved(), Chosen::default());
    let id = v.session_page.model.active.unwrap();
    for (k, val) in [(Knob::Model, "opus"), (Knob::Mode, "plan")] {
        let pick = session::choice::Pick::Set(k, Some(val.into()));
        let act = session::Msg::Menu(menu::Msg::Act(pick));
        let open = RepoMsg::Session(session::Msg::Knob(id, k, (1.0, 1.0)));
        settle(&mut v, vec![open, RepoMsg::Session(act)]);
    }
    let a = v.session_page.model.agent(id).unwrap();
    assert_eq!(a.knobs.choice.mode.as_deref(), Some("plan"), "picked");
    let run = a.wire.run_no();
    settle(&mut v, vec![init_msg(AUTO, id, run)]);
    assert_eq!(
        saved(),
        Chosen::default(),
        "an init line after a pick fills nothing"
    );
    assert_eq!(
        v.start.launch().choice(),
        session::choice::Choice::default()
    );
    let (dir, mut v, fake) = opened(&rt);
    let db = dir.path().join("mono.db");
    let repo = repos::list(Store::open(&db).unwrap().conn()).unwrap()[0].id;
    let saved = || AgentSettings::chosen(&Settings::open_at(&db).unwrap(), repo).unwrap();
    let (model, mode) = init_of(FIXTURE);
    assert_eq!(mode, "bypassPermissions");
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    assert_eq!(fake.spawned.lock().unwrap()[0].mode, None, "the fallback");
    let got = saved();
    assert_eq!(
        (got.model.as_deref(), got.mode),
        (Some(model.as_str()), None),
        "the model fills; a bypass report never does"
    );
    assert_eq!(v.start.launch().mode, None);
}

#[test]
fn a_stored_bypass_session_reopened_under_auto_shows_auto() {
    let rt = runtime();
    let (dir, mut v, _fake) = opened(&rt);
    let db = dir.path().join("mono.db");
    let repo = repos::list(Store::open(&db).unwrap().conn()).unwrap()[0].id;
    settle(&mut v, vec![save_for_project(Knob::Mode, Some("auto"))]);
    let old = stored_session(&db, repo, true);
    let reload = v.reload_start();
    settle(&mut v, drain(reload));
    settle(&mut v, vec![RepoMsg::Start(Msg::Row(RowKey::Stored(old)))]);
    let id = v.session_page.model.tab_of(old).unwrap();
    let a = v.session_page.model.agent(id).unwrap();
    assert!(a.model_name().is_some(), "the replay still names its model");
    let project = v.start.launch().choice();
    let shown = session::choice::shown(Knob::Mode, &a.knobs.choice, &a.knobs.reported, &project);
    assert_eq!(
        (shown.value.as_deref(), shown.source),
        (Some("auto"), session::choice::Source::Project),
        "not the old run's bypass"
    );
    assert_eq!(
        a.knobs.choice.mode.as_deref(),
        Some("auto"),
        "a continue asks for what the chip said"
    );
}

#[test]
fn a_composer_choice_is_stored_and_reaches_the_next_start_and_continue() {
    let rt = runtime();
    let (dir, mut v, fake) = opened(&rt);
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    let id = v.session_page.model.active.unwrap();
    let level = v.start.models.clone().unwrap().unwrap().efforts[2].clone();
    let open = session::Msg::Knob(id, Knob::Effort, (5.0, 6.0));
    settle(&mut v, vec![RepoMsg::Session(open)]);
    assert!(
        v.session_menu_view(Look::DEFAULT).is_some(),
        "the menu shows"
    );
    let pick = session::choice::Pick::Set(Knob::Effort, Some(level.clone()));
    let act = session::Msg::Menu(menu::Msg::Act(pick));
    settle(&mut v, vec![RepoMsg::Session(act)]);
    assert!(v.session_menu_view(Look::DEFAULT).is_none(), "closed");
    let a = v.session_page.model.agent(id).unwrap();
    assert_eq!(a.knobs.choice.effort.as_deref(), Some(level.as_str()));
    let settings = Settings::open_at(&dir.path().join("mono.db")).unwrap();
    let repo = v.session.as_ref().unwrap().repo_row.as_ref().unwrap().id;
    let chosen = AgentSettings::chosen(&settings, repo).unwrap();
    assert_eq!(
        chosen.effort, None,
        "a session pick leaves the project alone"
    );
    assert_eq!(v.start.launch().effort, None);
    let make = session::choice::Pick::Project(Knob::Effort, Some(level.clone()));
    let act = session::Msg::Menu(menu::Msg::Act(make));
    settle(&mut v, vec![RepoMsg::Session(act)]);
    let chosen = AgentSettings::chosen(&settings, repo).unwrap();
    assert_eq!(chosen.effort.as_deref(), Some(level.as_str()), "stored");
    assert_eq!(v.start.launch().effort.as_deref(), Some(level.as_str()));
    let typed = iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Paste(
        Arc::new("go on".into()),
    ));
    settle(
        &mut v,
        vec![
            RepoMsg::Session(session::Msg::Composer(id, typed)),
            RepoMsg::Session(session::Msg::Send(id)),
        ],
    );
    let spawned = sessions_spawned(&fake);
    assert_eq!(spawned.len(), 2, "{spawned:?}");
    assert_eq!(spawned[0].effort, None);
    assert_eq!(spawned[1].effort.as_deref(), Some(level.as_str()));
    assert!(spawned[1].resume.is_some(), "it continued");
}

#[test]
fn a_conversation_resumes_under_the_profile_it_started_with() {
    let rt = runtime();
    let (dir, mut v, fake) = opened(&rt);
    let work = Profile {
        name: "work".into(),
        config_dir: "/srv/acme/cfg".into(),
        git: None,
    };
    let settings = Settings::open_at(&dir.path().join("mono.db")).unwrap();
    let repo = v.session.as_ref().unwrap().repo_row.as_ref().unwrap().id;
    let lines = vec![parse_profile("work = /srv/acme/cfg").unwrap()];
    AgentSettings::set_profiles(&settings, &lines).unwrap();
    AgentSettings::choose_profile(&settings, repo, Some("work")).unwrap();
    let loading = drain(v.reload_start());
    settle(&mut v, loading);
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    let id = v.session_page.model.active.unwrap();
    let a = v.session_page.model.agent(id).unwrap();
    assert_eq!(a.origin.profile.as_deref(), Some("work"));
    let typed = iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Paste(
        Arc::new("go on".into()),
    ));
    settle(
        &mut v,
        vec![
            RepoMsg::Session(session::Msg::Composer(id, typed)),
            RepoMsg::Session(session::Msg::Send(id)),
        ],
    );
    let spawned = sessions_spawned(&fake);
    assert_eq!(spawned.len(), 2, "{spawned:?}");
    assert_eq!(spawned[0].profile, Some(work.clone()));
    assert!(spawned[1].resume.is_some(), "it continued");
    assert_eq!(spawned[1].profile, Some(work), "under the same config dir");
}

#[test]
fn the_session_page_shown_again_puts_its_transcript_back() {
    let rt = runtime();
    let (_dir, mut v, _fake) = opened(&rt);
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    assert!(v.last_shown.session_was_shown);
    let id = v.session_page.model.active.unwrap();
    let port = crate::widgets::virtual_list::Port {
        offset: 40.0,
        height: 100.0,
        width: 2000.0,
        content: 4000.0,
    };
    let end = crate::widgets::virtual_list::Port {
        offset: 3900.0,
        ..port
    };
    settle(
        &mut v,
        vec![RepoMsg::Session(session::Msg::Scrolled(id, end))],
    );
    settle(
        &mut v,
        vec![RepoMsg::Session(session::Msg::Scrolled(id, port))],
    );
    assert_eq!(v.session_page.transcript_at(), (40.0, false));
    let page = Tab::Page(crate::pages::Page::Audit);
    v.model.tabs.open(page.clone());
    settle(
        &mut v,
        vec![RepoMsg::Model(crate::views::repo::model::Msg::FocusTab(
            page,
        ))],
    );
    assert!(!v.last_shown.session_was_shown, "another page shows");
    settle(
        &mut v,
        vec![RepoMsg::Model(crate::views::repo::model::Msg::FocusTab(
            Tab::Session,
        ))],
    );
    assert!(v.last_shown.session_was_shown);
    assert_eq!(
        v.session_page.transcript_at(),
        (40.0, false),
        "where it was read"
    );
    let _ = v.restore();
    assert_eq!(v.session_page.transcript_at(), (40.0, false));
}

#[test]
fn a_second_press_while_starting_is_refused_with_a_notice() {
    let rt = runtime();
    let (_dir, mut v, _fake) = opened(&rt);
    let _ = v.update(RepoMsg::Start(Msg::Press));
    let agents = |v: &RepoView| {
        let tabs = &v.session_page.model.tabs;
        tabs.iter()
            .filter(|t| matches!(t.kind, Kind::Agent(_)))
            .count()
    };
    assert_eq!(agents(&v), 1);
    let _ = v.update(RepoMsg::Start(Msg::Press));
    assert_eq!(agents(&v), 1, "no second start");
    let notice = v.start.notice.clone().unwrap();
    assert_eq!(notice, crate::views::session::model::START_IN_FLIGHT);
}

#[test]
fn a_row_press_shows_its_tab_and_a_stored_row_replays() {
    let rt = runtime();
    let (dir, mut v, _fake) = opened(&rt);
    let repo = v.session.as_ref().unwrap().repo_row.as_ref().unwrap().id;
    let old = stored_session(&dir.path().join("mono.db"), repo, true);
    let reload = v.reload_start();
    settle(&mut v, drain(reload));
    let key = RowKey::Stored(old);
    assert!(v.model.sessions.iter().any(|r| r.key == key));
    settle(&mut v, vec![RepoMsg::Start(Msg::Row(key))]);
    let id = v.session_page.model.tab_of(old).expect("replayed as a tab");
    assert_eq!(v.session_page.model.active, Some(id));
    assert_eq!(v.model.tabs.active(), Some(&Tab::Session));
    let a = v.session_page.model.agent(id).unwrap();
    assert!(!a.transcript.input().0.is_empty(), "the transcript is read");
    let _ = v.update(RepoMsg::Session(session::Msg::NewShell));
    settle(&mut v, vec![RepoMsg::Start(Msg::Row(key))]);
    assert_eq!(
        v.session_page.model.active,
        Some(id),
        "shown, not read again"
    );
}

fn texts(el: Element<'_, RepoMsg>, size: Size) -> Vec<(String, Rectangle)> {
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

#[test]
fn scene_the_card_and_rows_fit_the_sessions_tab() {
    let rt = runtime();
    let (_dir, mut v, _fake) = opened(&rt);
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    let _ = v.apply(crate::views::repo::model::Msg::Workspace(
        WorkspaceTab::Sessions,
    ));
    settle(&mut v, vec![RepoMsg::Start(Msg::New)]);
    for ui in [13.0, 16.0] {
        let l = Look {
            ui,
            mono: ui + 1.0,
            ..Look::DEFAULT
        };
        v.follow(l);
        let size = Size::new(260.0, 400.0);
        let tab = Rectangle::new(iced::Point::ORIGIN, size);
        let seen = texts(v.sessions(l), size);
        let at = |t: &str| {
            seen.iter()
                .find(|(s, _)| s == t)
                .map_or_else(|| panic!("{ui}: {t} not drawn in {seen:?}"), |(_, r)| *r)
        };
        let start = at("Start");
        let model = at(&v.start.model_label());
        let place = at("Own worktree");
        for r in [start, model, place] {
            assert!(inside(r, tab), "{ui}: {r:?} leaves the tab");
        }
        assert!(row_order(&[model, start]), "{ui}: the chips above Start");
        let same = (model.y - place.y).abs() < 0.5;
        assert!(
            (same && model.x < place.x) || (!same && place.y > model.y),
            "{ui}: model then checkout, wrapped whole"
        );
        let title = at("ENG-1 Fix the widget");
        assert!(row_order(&[start, title]), "{ui}: the rows under the card");
        let foot = seen
            .iter()
            .find(|(s, _)| s.starts_with("acme/"))
            .map_or_else(|| panic!("{ui}: no branch line in {seen:?}"), |(_, r)| *r);
        assert!(
            row_order(&[title, foot]),
            "{ui}: the branch under the title"
        );
        assert!(inside(foot, tab));
    }
}

#[test]
fn the_prompt_follows_the_opening_and_a_failed_start_gives_it_back() {
    let rt = runtime();
    let (_dir, mut v, fake) = opened(&rt);
    settle(&mut v, vec![RepoMsg::Start(Msg::New)]);
    let typed = text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new(
        "Also check the docs".into(),
    )));
    settle(&mut v, vec![RepoMsg::Start(Msg::Prompt(typed))]);
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    assert!(v.start.card.is_none(), "Start closes the card");
    let id = v.session_page.model.active.unwrap();
    let composer = v.session_page.composer_text(id).unwrap();
    assert_eq!(
        composer.trim_end(),
        "Also check the docs",
        "only what was typed"
    );
    assert!(fake.sent.lock().unwrap().is_empty(), "not sent");
    assert_eq!(v.start.pending, None);
    let refusing = Arc::new(Unavailable("XDG_RUNTIME_DIR is not set".into()));
    let mut v = v.with_sessions(refusing, SessionEnv::default());
    settle(&mut v, vec![RepoMsg::Start(Msg::New)]);
    let typed = text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new("kept".into())));
    settle(&mut v, vec![RepoMsg::Start(Msg::Prompt(typed))]);
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    let card = v.start.card.as_ref().expect("reopened");
    assert_eq!(card.prompt.text().trim(), "kept");
}

#[test]
fn shift_insert_pastes_and_ctrl_insert_copies_in_the_prompt() {
    use iced::keyboard::{Key, Modifiers};
    let press = |modifiers: Modifiers| KeyPress {
        key: Key::Named(Named::Insert),
        modified_key: Key::Named(Named::Insert),
        physical_key: iced::keyboard::key::Physical::Unidentified(
            iced::keyboard::key::NativeCode::Unidentified,
        ),
        modifiers,
        text: None,
        status: text_editor::Status::Focused { is_hovered: false },
    };
    assert!(matches!(
        prompt_keys(press(Modifiers::SHIFT)),
        Some(Binding::Paste)
    ));
    assert!(matches!(
        prompt_keys(press(Modifiers::CTRL)),
        Some(Binding::Copy)
    ));
    assert!(!matches!(
        prompt_keys(press(Modifiers::empty())),
        Some(Binding::Paste | Binding::Copy)
    ));
}

#[test]
fn the_prompt_keys_cancel_and_start_and_the_plus_toggles_the_card() {
    use iced::keyboard::{Key, Modifiers};
    let press = |key: Key, modifiers: Modifiers| KeyPress {
        key: key.clone(),
        modified_key: key,
        physical_key: iced::keyboard::key::Physical::Unidentified(
            iced::keyboard::key::NativeCode::Unidentified,
        ),
        modifiers,
        text: None,
        status: text_editor::Status::Focused { is_hovered: false },
    };
    let esc = prompt_keys(press(Key::Named(Named::Escape), Modifiers::empty()));
    assert!(matches!(esc, Some(Binding::Custom(Msg::Cancel))));
    let go = prompt_keys(press(Key::Named(Named::Enter), Modifiers::COMMAND));
    assert!(matches!(go, Some(Binding::Custom(Msg::Press))));
    let line = prompt_keys(press(Key::Named(Named::Enter), Modifiers::empty()));
    assert!(
        matches!(line, Some(Binding::Enter)),
        "a plain Enter is a line"
    );
    let mut s = Start::default();
    assert!(s.toggle_card(), "opens");
    s.toggle(Chip::Model, (0.0, 0.0));
    assert!(s.escape() && s.card.is_some(), "Esc closes the menu first");
    assert!(s.escape() && s.card.is_none(), "then the card");
    assert!(!s.escape());
    assert!(s.toggle_card() && !s.toggle_card(), "a second + closes");
    assert_eq!(s.take_prompt(), "", "no card, no prompt");
}

#[test]
fn the_funnel_menu_lists_each_facet_and_a_pick_narrows_the_rows() {
    use super::super::sessions::{self as rows_of, tests::fake};
    let rows = fake();
    let mut s = Start::default();
    s.toggle(Chip::Filter, (0.0, 0.0));
    let items = s.items(&rows).unwrap();
    let subs: Vec<(String, Vec<String>)> = items
        .iter()
        .filter_map(|i| match i {
            Item::Sub { label, items, .. } => Some((
                label.clone(),
                items
                    .iter()
                    .filter_map(|i| match i {
                        Item::Act { label, .. } => Some(label.clone()),
                        _ => None,
                    })
                    .collect(),
            )),
            _ => None,
        })
        .collect();
    let want = [
        ("State", vec!["Any", "ended", "working…"]),
        ("Model", vec!["Any", "model-a", "model-b"]),
    ];
    let want: Vec<(String, Vec<String>)> = want
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.iter().map(|x| (*x).to_owned()).collect()))
        .collect();
    assert_eq!(subs, want);
    let pick = Pick::Filter(rows_of::Facet::Model, Some("model-b".into()));
    assert_eq!(s.pick(&pick), None, "a filter is not stored");
    assert!(s.open.is_none());
    assert_eq!(rows_of::filter(&rows, "", &s.filter), [1]);
}

#[test]
fn a_stored_row_whose_transcript_is_gone_says_so() {
    let rt = runtime();
    let (dir, mut v, _fake) = opened(&rt);
    let repo = v.session.as_ref().unwrap().repo_row.as_ref().unwrap().id;
    let db = dir.path().join("mono.db");
    let old = stored_session(&db, repo, true);
    let store = Store::open(&db).unwrap();
    let path = sessions::get(store.conn(), old)
        .unwrap()
        .unwrap()
        .transcript_path;
    std::fs::remove_file(path).unwrap();
    let reload = v.reload_start();
    settle(&mut v, drain(reload));
    settle(&mut v, vec![RepoMsg::Start(Msg::Row(RowKey::Stored(old)))]);
    let notice = v.start.notice.clone().unwrap_or_default();
    assert!(notice.starts_with("cannot read the transcript"), "{notice}");
    assert_eq!(v.session_page.model.tab_of(old), None);
}

#[test]
fn a_failed_start_ends_the_flight_and_a_second_press_opens_a_tab() {
    let rt = runtime();
    let (_dir, v, _fake) = opened(&rt);
    let refusing = Arc::new(Unavailable("XDG_RUNTIME_DIR is not set".into()));
    let mut v = v.with_sessions(refusing, SessionEnv::default());
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    let notice = v.start.notice.clone().unwrap_or_default();
    assert!(notice.contains("XDG_RUNTIME_DIR"), "{notice}");
    assert!(!v.start.offer_current, "the checkout would not help");
    assert_eq!(v.session_page.model.fresh_starting(), None);
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    let agents = v.session_page.model.tabs.iter();
    let n = agents.filter(|t| matches!(t.kind, Kind::Agent(_))).count();
    assert_eq!(n, 2, "the second press was not refused");
}

fn worktrees(v: &RepoView) -> PathBuf {
    let root = v
        .session
        .as_ref()
        .unwrap()
        .repo_row
        .as_ref()
        .unwrap()
        .path
        .clone();
    root.join(mono_git::worktree::DIR)
}

fn pick(v: &mut RepoView, p: Pick) {
    settle(v, vec![RepoMsg::Start(Msg::Menu(menu::Msg::Act(p)))]);
}

#[test]
fn the_toggle_starts_in_an_own_worktree_or_the_current_checkout_and_is_stored() {
    let rt = runtime();
    let (dir, mut v, fake) = opened(&rt);
    assert_eq!(v.start.checkout_label(), "Own worktree", "the default");
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    let root = v.session.as_ref().unwrap().root.clone();
    let first = fake.spawned.lock().unwrap()[0].clone();
    assert!(first.cwd.starts_with(worktrees(&v)), "{:?}", first.cwd);
    assert_eq!(first.project, root);
    pick(&mut v, Pick::Checkout(Checkout::Current));
    assert_eq!(v.start.checkout_label(), "Current checkout");
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    assert_eq!(fake.spawned.lock().unwrap()[1].cwd, root, "at the root");
    let repo = v.session.as_ref().unwrap().repo_row.as_ref().unwrap().id;
    let s = Settings::open_at(&dir.path().join("mono.db")).unwrap();
    assert_eq!(
        AgentSettings::checkout(&s, repo).unwrap(),
        Checkout::Current
    );
}

#[test]
fn the_checkout_menu_offers_both_and_checks_the_choice() {
    let mut s = Start::default();
    s.toggle(Chip::Checkout, (0.0, 0.0));
    let items = s.items(&[]).unwrap();
    let rows: Vec<(String, bool)> = items
        .iter()
        .filter_map(|i| match i {
            Item::Act { label, checked, .. } => Some((label.clone(), *checked)),
            _ => None,
        })
        .collect();
    let want = [
        ("Own worktree".to_owned(), true),
        ("Current checkout".to_owned(), false),
    ];
    assert_eq!(rows, want);
    let save = s.pick(&Pick::Checkout(Checkout::Current));
    assert_eq!(save, Some(Save::Checkout(Checkout::Current)));
    assert_eq!(s.launch().checkout, Checkout::Current);
}

#[test]
fn resolve_with_agent_uses_the_current_checkout_whatever_the_toggle() {
    let rt = runtime();
    let (_dir, mut v, fake) = opened(&rt);
    assert_eq!(v.start.loaded.checkout, Checkout::Worktree);
    let snapshot = v.model.snapshot.clone().unwrap();
    let task = v.resolve(snapshot);
    settle(&mut v, drain(task));
    let root = v.session.as_ref().unwrap().root.clone();
    assert_eq!(fake.spawned.lock().unwrap()[0].cwd, root);
    assert!(!worktrees(&v).exists(), "no worktree was made");
}

fn last_tab(v: &RepoView) -> TabId {
    v.session_page.model.active.unwrap()
}

#[test]
fn close_removes_a_clean_worktree_and_a_dirty_one_stays_with_its_reason() {
    let rt = runtime();
    let (_dir, mut v, fake) = opened(&rt);
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    let clean = fake.spawned.lock().unwrap()[0].cwd.clone();
    let id = last_tab(&v);
    settle(&mut v, vec![RepoMsg::Session(session::Msg::Close(id))]);
    assert!(!clean.exists(), "merged and clean: removed");
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    let dirty = fake.spawned.lock().unwrap()[1].cwd.clone();
    assert_ne!(dirty, clean, "a new worktree after the old was removed");
    put(dirty.join("scratch.txt"), "x\n");
    let id = last_tab(&v);
    settle(&mut v, vec![RepoMsg::Session(session::Msg::Close(id))]);
    assert!(dirty.join("scratch.txt").exists(), "kept");
    let row = v
        .model
        .sessions
        .iter()
        .find(|r| r.drop)
        .cloned()
        .unwrap_or_else(|| panic!("no row offers a drop: {:?}", v.model.sessions));
    assert_eq!(
        row.worktree.as_deref(),
        Some("worktree kept: 1 file changed")
    );
    let RowKey::Stored(sid) = row.key else {
        panic!("{row:?}")
    };
    settle(&mut v, vec![RepoMsg::Start(Msg::Drop(sid))]);
    let asked = v.start.notice.clone().unwrap_or_default();
    assert!(
        asked.contains("1 file changed") && asked.contains("again"),
        "{asked}"
    );
    assert!(dirty.exists(), "asked first");
    settle(&mut v, vec![RepoMsg::Start(Msg::Drop(sid))]);
    assert!(!dirty.exists(), "dropped on the second press");
    assert_eq!(v.start.notice, None);
    assert!(
        !v.model.sessions.iter().any(|r| r.drop),
        "nothing left to drop"
    );
}

#[test]
fn a_task_branch_in_the_main_checkout_refuses_and_offers_the_current_checkout() {
    let rt = runtime();
    let (dir, mut v, fake) = opened(&rt);
    let root = v.session.as_ref().unwrap().root.clone();
    let git = crate::testing::isolated_git(&dir.path().join("home"));
    git.raw(
        &root,
        &["switch", "-q", "feat"],
        std::time::Duration::from_secs(30),
    )
    .unwrap();
    let store = Store::open(&dir.path().join("mono.db")).unwrap();
    let repo = v.session.as_ref().unwrap().repo_row.as_ref().unwrap().id;
    let main = workstreams::by_repo_branch(store.conn(), repo, "main")
        .unwrap()
        .unwrap();
    let feat = Workstream {
        id: WorkstreamId::new(),
        branch: "feat".into(),
        ..main
    };
    workstreams::delete(store.conn(), main.id).unwrap();
    workstreams::insert(store.conn(), &feat).unwrap();
    drop(store);
    let mut snap = (*v.model.snapshot.clone().unwrap()).clone();
    snap.head = mono_git::state::HeadState::OnBranch {
        name: "feat".into(),
    };
    v.model.snapshot = Some(Arc::new(snap));
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    let notice = v.start.notice.clone().unwrap_or_default();
    let want = "branch feat is checked out in the main checkout; \
                switch it there or start in the current checkout";
    assert!(notice.contains(want), "{notice}");
    assert!(v.start.offer_current);
    assert!(fake.spawned.lock().unwrap().is_empty());
    pick(&mut v, Pick::Checkout(Checkout::Current));
    assert!(!v.start.offer_current);
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    assert_eq!(fake.spawned.lock().unwrap()[0].cwd, root);
}

#[test]
fn scene_the_chips_fit_a_260_px_card_whole_and_in_order() {
    let rt = runtime();
    let (_dir, mut v, _fake) = opened(&rt);
    let _ = v.apply(crate::views::repo::model::Msg::Workspace(
        WorkspaceTab::Sessions,
    ));
    settle(&mut v, vec![RepoMsg::Start(Msg::New)]);
    for ui in [13.0, 16.0] {
        let l = Look {
            ui,
            mono: ui + 1.0,
            ..Look::DEFAULT
        };
        v.follow(l);
        let size = Size::new(260.0, 400.0);
        let tab = Rectangle::new(iced::Point::ORIGIN, size);
        let seen = texts(v.sessions(l), size);
        let at = |t: &str| {
            seen.iter()
                .find(|(s, _)| s == t)
                .map_or_else(|| panic!("{ui}: {t} not drawn in {seen:?}"), |(_, r)| *r)
        };
        let start = at("Start");
        let chips = [at(&v.start.model_label()), at("Own worktree")];
        for r in chips {
            assert!(inside(r, tab), "{ui}: {r:?} leaves the tab");
            assert!(row_order(&[r, start]), "{ui}: the chips above Start");
        }
        let reading =
            |a: Rectangle, b: Rectangle| a.y < b.y - 0.5 || (a.y - b.y).abs() < 0.5 && a.x < b.x;
        assert!(reading(chips[0], chips[1]), "{ui}: in order");
        assert!(
            !seen.iter().any(|(s, _)| s == "Work"),
            "{ui}: no profile chip on the card"
        );
        let rows = at("no sessions yet");
        assert!(start.y < rows.y, "{ui}: the rows under the card");
    }
}

#[test]
fn a_row_the_startup_sweep_closed_reads_interrupted_not_ended() {
    let (swept, ended) = (SessionId::new(), SessionId::new());
    let mut cut = listed(swept, true);
    cut.interrupted = true;
    let stored = |listed| Stored {
        listed,
        about: RowAbout::default(),
        age: "1 h ago".into(),
        audited: Some(2),
        worktree: None,
        kept: None,
    };
    let loaded = Loaded {
        stored: vec![stored(cut), stored(listed(ended, true))],
        ..Loaded::default()
    };
    let rows = rows("acme", &[], &loaded);
    let row = |id| rows.iter().find(|r| r.key == RowKey::Stored(id)).unwrap();
    assert_eq!(row(swept).state, "interrupted");
    assert_eq!(
        super::super::sessions::state_tag(Look::DEFAULT, row(swept)),
        Some(crate::theme::TEXT_MUTED),
        "drawn as the interrupted tag"
    );
    assert_eq!(row(ended).state, "ended");
    assert_eq!(
        super::super::sessions::state_tag(Look::DEFAULT, row(ended)),
        None
    );
}

#[test]
fn an_interrupted_or_ended_row_with_a_kept_worktree_offers_the_drop() {
    let (running, ended, live_one) = (SessionId::new(), SessionId::new(), SessionId::new());
    let kept = |id, end| Stored {
        listed: listed(id, end),
        about: RowAbout::default(),
        age: "1 h ago".into(),
        audited: None,
        worktree: Some("worktree kept: 1 file changed".into()),
        kept: None,
    };
    let loaded = Loaded {
        stored: vec![
            kept(running, false),
            kept(ended, true),
            kept(live_one, false),
        ],
        ..Loaded::default()
    };
    let rows = rows("acme", &[live(7, Some(live_one), true)], &loaded);
    let drop = |id| {
        rows.iter()
            .find(|r| r.key == RowKey::Stored(id))
            .map(|r| r.drop)
    };
    assert_eq!(drop(running), Some(true), "interrupted: no tab");
    assert_eq!(drop(ended), Some(true));
    assert!(
        rows.iter().any(|r| r.key == RowKey::Tab(7) && !r.drop),
        "a live tab never"
    );
}

fn broken_table(db: &Path, table: &str) {
    let store = Store::open(db).unwrap();
    store
        .conn()
        .execute_batch(&format!("DROP TABLE {table}"))
        .unwrap();
}

#[test]
fn a_save_the_settings_table_refuses_is_said_with_its_words() {
    let dir = crate::testing::temp_repo();
    let db = dir.path().join("mono.db");
    let id = bind(&db, &dir.path().join("repo"));
    assert_eq!(save(&db, id, &Save::Model(Some("a".into()))), Ok(()));
    broken_table(&db, "setting");
    let why = save(&db, id, &Save::Checkout(Checkout::Current)).unwrap_err();
    assert!(why.contains("setting"), "{why}");
}

#[test]
fn a_load_names_every_store_it_could_not_read_and_still_returns_rows() {
    let dir = crate::testing::temp_repo();
    let db = dir.path().join("mono.db");
    let id = bind(&db, &dir.path().join("repo"));
    let store = Store::open(&db).unwrap();
    let bad = "5";
    mono_core::settings::Setting::AgentProfiles
        .plant(store.conn(), bad)
        .unwrap();
    drop(store);
    broken_table(&db, "session");
    let audit_dir = tempfile::tempdir().unwrap();
    let archive = Arc::new(AuditStore::open(&audit_dir.path().join("audit.db"), None).unwrap());
    let other = Store::open_in_memory().unwrap();
    let sql = format!(
        "ATTACH DATABASE '{}' AS a; DROP TABLE a.audit_event",
        audit_dir.path().join("audit.db").display()
    );
    other.conn().execute_batch(&sql).unwrap();
    let spec = LoadSpec {
        db: Some(db),
        repo: Some(id),
        session: None,
        audit: Some(archive),
        gate: None,
        now: 0,
        known: std::collections::HashMap::new(),
        sync: None,
        home: mono_agents::harness::profiles::Home::default(),
    };
    let out = load(&spec);
    let said = out.error.clone().unwrap_or_default();
    assert!(said.contains("profiles:"), "{said}");
    assert!(said.contains("sessions:"), "{said}");
    assert!(out.stored.is_empty());
    let archive = spec.audit.unwrap();
    assert!(archive.tool_events(&[]).is_err(), "the archive is broken");
}

#[test]
fn a_transcript_of_a_store_without_sessions_is_a_read_error() {
    let store = Store::open_in_memory().unwrap();
    store.conn().execute_batch("DROP TABLE session").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let why = replay(&store, dir.path(), SessionId::new()).unwrap_err();
    assert!(why.contains("session"), "{why}");
}

fn recorded(db: &Path, repo: RepoId, branch: Option<&str>, texts: &[&str]) -> SessionId {
    let store = Store::open(db).unwrap();
    let dir = db.parent().unwrap();
    let at = datetime!(2026-01-02 03:04:05 UTC);
    let rec = mono_agents::harness::Recorder::begin(&store, dir, None, "claude", "m", at).unwrap();
    let origin = sessions::Origin {
        repo,
        branch: Some("main".into()),
        title: title(Some("main")),
        profile: None,
    };
    sessions::set_origin(store.conn(), rec.id(), &origin).unwrap();
    if let Some(b) = branch {
        let wt = dir.join("repo/.monochrome-worktrees/0a0b0c0d");
        sessions::set_worktree(store.conn(), rec.id(), &wt, Some(b)).unwrap();
    }
    for t in texts {
        let line = serde_json::json!({
            "type": "user",
            "message": {"role": "user", "content": [{"type": "text", "text": t}]},
        });
        rec.append(&line.to_string()).unwrap();
    }
    rec.id()
}

#[test]
fn a_stored_row_says_what_it_works_on_and_the_branch_it_works_in() {
    let dir = crate::testing::temp_repo();
    let db = dir.path().join("mono.db");
    let repo = bind(&db, &dir.path().join("repo"));
    let opening = "## Checkout\n- worktree: x\n\n[image/png]\nFix   the flaky widget test in the login form, then rerun the whole suite please";
    let own = recorded(&db, repo, Some("mc/0a0b0c0d"), &[opening, "next"]);
    let plain = recorded(&db, repo, None, &[]);
    let mut spec = LoadSpec {
        db: Some(db),
        repo: Some(repo),
        session: None,
        audit: None,
        gate: None,
        now: 0,
        known: std::collections::HashMap::new(),
        sync: None,
        home: mono_agents::harness::profiles::Home::default(),
    };
    let first = load(&spec);
    std::fs::remove_dir_all(dir.path().join("sessions")).unwrap();
    spec.known = first.known();
    let l = load(&spec);
    let rows = rows("acme", &[], &l);
    let row = |id| rows.iter().find(|r| r.key == RowKey::Stored(id)).unwrap();
    let r = row(own);
    let want = "Fix the flaky widget test in the login form, then rerun the…";
    assert_eq!(r.title, want);
    assert_eq!(r.title.chars().count(), 60);
    assert_eq!(r.branch.as_deref(), Some("mc/0a0b0c0d"), "not the base");
    let p = row(plain);
    assert_eq!(p.title, "Session on main", "nothing sent: the stored title");
    assert_eq!(p.branch.as_deref(), Some("main"));
    let r = rows
        .iter()
        .position(|r| r.key == RowKey::Stored(own))
        .unwrap();
    let el = crate::views::repo::sessions::tests::row_view(
        Look::DEFAULT,
        &rows[r],
        600.0,
        false,
        7,
        None,
    );
    let mut ui = crate::testing::simulator(el);
    assert!(ui.find(want).is_ok(), "the title on the row");
    let foot = ui.find(|c: Candidate<'_>| match c {
        Candidate::Text { content, .. } if content.starts_with("acme/mc/0a0b0c0d") => Some(()),
        _ => None,
    });
    assert!(foot.is_ok(), "the work branch on the row");
}

#[test]
fn a_detached_worktree_row_and_a_live_tab_say_their_own_words() {
    let id = SessionId::new();
    let mut row = listed(id, true);
    row.worktree = Some("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d".into());
    let about = sessions::About {
        task: Some("Fix the widget".into()),
        worktree_branch: None,
        transcript_path: "/nonexistent/t.jsonl".into(),
    };
    row.title = Some("ENG-1 Fix the widget".into());
    let got = row_about(&row, Some(&about), (None, None));
    assert_eq!(
        got.text.as_deref(),
        Some("ENG-1 Fix the widget"),
        "the label"
    );
    row.title = None;
    let bare = row_about(&row, Some(&about), (None, None));
    assert_eq!(
        bare.text.as_deref(),
        Some("Fix the widget"),
        "the task's own"
    );
    assert_eq!(got.branch.as_deref(), Some("detached"));
    let mut own = about;
    own.task = None;
    let cached = row_about(&row, Some(&own), (None, Some("Fix the README")));
    assert_eq!(
        cached.text.as_deref(),
        Some("Fix the README"),
        "no transcript read"
    );
    let none = row_about(&row, None, (None, None));
    assert_eq!((none.text, none.branch), (None, row.branch));
    let mut tab = live(3, None, true);
    tab.about = Some("Fix the README".into());
    let rows = rows("acme", &[tab], &Loaded::default());
    assert_eq!(rows[0].title, "Fix the README");
}

#[test]
fn a_branch_title_reads_back_unmasked_in_the_sessions_row() {
    let dir = crate::testing::temp_repo();
    let db = dir.path().join("mono.db");
    let repo = bind(&db, &dir.path().join("repo"));
    let branch = "ENG-1-teleport-lab-rotate";
    let store = Store::open(&db).unwrap();
    let rec = mono_agents::harness::Recorder::begin(
        &store,
        dir.path(),
        None,
        "claude",
        "alias-a",
        datetime!(2026-01-02 03:04:05 UTC),
    )
    .unwrap();
    let origin = sessions::Origin {
        repo,
        branch: Some(branch.into()),
        title: title(Some(branch)),
        profile: None,
    };
    sessions::set_origin(store.conn(), rec.id(), &origin).unwrap();
    drop(store);
    let l = load(&LoadSpec {
        db: Some(db),
        repo: Some(repo),
        session: None,
        audit: None,
        gate: None,
        now: 0,
        known: std::collections::HashMap::new(),
        sync: None,
        home: mono_agents::harness::profiles::Home::default(),
    });
    let rows = rows("acme", &[], &l);
    assert_eq!(rows[0].title, "Session on ENG-1-teleport-lab-rotate");
}

#[test]
fn a_stored_row_without_a_title_is_named_by_its_branch_and_says_where_it_synced() {
    let id = SessionId::new();
    let mut row = listed(id, true);
    row.title = None;
    row.synced_head = Some("26069c9b7d2bff600cc33810c9129bcb97f37acc".into());
    row.worktree = Some("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d".into());
    let loaded = Loaded {
        stored: vec![Stored {
            listed: row,
            about: RowAbout::default(),
            age: "1 h ago".into(),
            audited: Some(0),
            worktree: Some("2 files changed".into()),
            kept: None,
        }],
        ..Loaded::default()
    };
    let rows = rows("acme", &[], &loaded);
    assert_eq!(rows[0].title, "Session on ENG-1-login");
    assert_eq!(rows[0].synced.as_deref(), Some("synced at 26069c9"));
    assert!(rows[0].drop, "no tab runs in a kept worktree");
}

#[test]
fn pressing_a_chip_reports_which_chip_was_pressed() {
    let mut s = Start::default();
    s.toggle_card();
    let card = card_view(Look::DEFAULT, &s, 260.0).expect("open");
    let mut ui = crate::testing::simulator(card);
    ui.click("Own worktree").unwrap();
    let got: Vec<Msg> = ui.into_messages().collect();
    let hit = got
        .iter()
        .any(|m| matches!(m, Msg::Chip(Chip::Checkout, _)));
    assert!(hit, "{got:?}");
}

fn lost_pool() -> Pool {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    drop(rt);
    pool
}

#[test]
fn a_lost_pool_ends_each_sessions_tab_job_with_its_own_words() {
    let rt = runtime();
    let (_dir, mut v, _fake) = opened(&rt);
    v.pool = lost_pool();
    let said = |t: iced::Task<RepoMsg>| format!("{:?}", drain(t));
    assert!(said(v.load_models(true)).contains("the models job was lost"));
    let pick = Pick::Checkout(Checkout::Current);
    let menu = RepoMsg::Start(Msg::Menu(menu::Msg::Act(pick)));
    assert!(said(v.update(menu)).contains("the save job was lost"));
    let id = SessionId::new();
    let mut row = listed(id, true);
    row.worktree = Some(worktrees(&v).join("0a0b0c0d"));
    v.start.loaded = Arc::new(Loaded {
        stored: vec![Stored {
            listed: row,
            about: RowAbout::default(),
            age: String::new(),
            audited: None,
            worktree: None,
            kept: None,
        }],
        ..Loaded::default()
    });
    let got = said(v.update(RepoMsg::Start(Msg::Drop(id))));
    assert!(got.contains("the drop job was lost"), "{got}");
    let got = said(v.open_row(RowKey::Stored(id)));
    assert!(got.contains("the transcript job was lost"), "{got}");
}

#[test]
fn a_session_without_an_open_store_cannot_replay_a_transcript() {
    let rt = runtime();
    let (dir, mut v, _fake) = opened(&rt);
    let root = dir.path().join("repo");
    let git = crate::testing::isolated_git(&dir.path().join("home"));
    let bare = jobs::start(&root, Bus::new(), None, None, git, None)
        .unwrap()
        .0;
    v.session = Some(bare);
    let id = SessionId::new();
    let got = format!("{:?}", drain(v.open_row(RowKey::Stored(id))));
    assert!(got.contains("the store is not open"), "{got}");
}

#[test]
fn models_that_cannot_be_read_without_a_claude_on_the_path_are_an_error() {
    let rt = runtime();
    let (_dir, v, fake) = opened(&rt);
    let env = SessionEnv {
        path: Some("/nonexistent/bin".into()),
        ..SessionEnv::default()
    };
    let mut v = v.with_sessions(Arc::new(fake), env);
    settle(&mut v, vec![]);
    let got = drain(v.load_models(true));
    let failed = got
        .iter()
        .any(|m| matches!(m, RepoMsg::Start(Msg::Models(_, Err(_)))));
    assert!(failed, "{got:?}");
}

#[test]
fn an_open_chip_menu_on_the_sessions_tab_sends_its_picks_to_the_start_control() {
    let rt = runtime();
    let (_dir, mut v, _fake) = opened(&rt);
    v.model.workspace = WorkspaceTab::Sessions;
    assert!(v.start_menu_view(Look::DEFAULT).is_none(), "no menu open");
    v.start.toggle(Chip::Checkout, (10.0, 10.0));
    let el = v.start_menu_view(Look::DEFAULT).expect("the menu");
    let mut ui = crate::testing::simulator(el);
    ui.click("Current checkout").unwrap();
    let got: Vec<RepoMsg> = ui.into_messages().collect();
    let hit = got
        .iter()
        .any(|m| matches!(m, RepoMsg::Start(Msg::Menu(_))));
    assert!(hit, "{got:?}");
}

#[test]
fn a_stored_rows_origin_is_its_kept_worktree_and_its_profile() {
    let (plain, kept) = (SessionId::new(), SessionId::new());
    let work = Profile {
        name: "work".into(),
        config_dir: "/srv/acme/cfg".into(),
        git: None,
    };
    let mut row = listed(kept, true);
    row.worktree = Some("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d".into());
    row.profile = Some("work".into());
    let own = listed(plain, true);
    let stored = |l: sessions::Listed| Stored {
        listed: l,
        about: RowAbout::default(),
        age: String::new(),
        audited: None,
        worktree: None,
        kept: None,
    };
    let s = Start {
        loaded: Arc::new(Loaded {
            profiles: vec![work.clone()],
            stored: vec![stored(own), stored(row.clone())],
            ..Loaded::default()
        }),
        ..Start::default()
    };
    let o = s.origin(kept);
    assert_eq!((o.cwd, o.profile), (row.worktree, Some(work)));
    assert_eq!(o.gone, None, "kept, not removed");
    assert_eq!(s.origin(plain), Origin::default(), "root, no profile");
    assert_eq!(s.origin(SessionId::new()), Origin::default());
}

#[test]
fn a_stored_rows_deleted_profile_keeps_its_name_without_a_dir() {
    let id = SessionId::new();
    let mut row = listed(id, true);
    row.profile = Some("gone".into());
    let s = Start {
        loaded: Arc::new(Loaded {
            profiles: Vec::new(),
            stored: vec![Stored {
                listed: row,
                about: RowAbout::default(),
                age: String::new(),
                audited: None,
                worktree: None,
                kept: None,
            }],
            ..Loaded::default()
        }),
        ..Start::default()
    };
    let named = s.origin(id).profile.unwrap();
    assert_eq!(named.name, "gone");
    assert!(named.check().is_err(), "it never launches");
}

#[test]
fn a_stored_rows_origin_names_its_removed_worktree() {
    let id = SessionId::new();
    let mut row = listed(id, true);
    row.removed_worktree = Some("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d".into());
    let s = Start {
        loaded: Arc::new(Loaded {
            stored: vec![Stored {
                listed: row.clone(),
                about: RowAbout::default(),
                age: String::new(),
                audited: None,
                worktree: None,
                kept: None,
            }],
            ..Loaded::default()
        }),
        ..Start::default()
    };
    let o = s.origin(id);
    assert_eq!((o.cwd, o.gone), (None, row.removed_worktree));
}

#[test]
fn a_fill_shows_only_once_saved_and_an_older_load_never_hides_it() {
    let rt = runtime();
    let (dir, mut v, _fake) = opened_with(&rt, AUTO);
    let db = dir.path().join("mono.db");
    let repo = repos::list(Store::open(&db).unwrap().conn()).unwrap()[0].id;
    let saved = || AgentSettings::chosen(&Settings::open_at(&db).unwrap(), repo).unwrap();
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    let settings = Settings::open_at(&db).unwrap();
    AgentSettings::choose_mode(&settings, repo, None).unwrap();
    AgentSettings::choose_model(&settings, repo, None).unwrap();
    let reload = v.reload_start();
    settle(&mut v, drain(reload));
    let empty = session::choice::Choice::default();
    assert_eq!(v.start.launch().choice(), empty, "emptied");
    let older = v.reload_start();
    let older = drain(older);
    let id = v.session_page.model.active.unwrap();
    let run = v.session_page.model.agent(id).unwrap().wire.run_no();
    let fx = drain(v.update(init_msg(AUTO, id, run)));
    assert_eq!(saved().mode.as_deref(), Some("auto"), "the pool wrote it");
    assert_eq!(
        v.start.launch().mode,
        None,
        "not shown before the pool confirms"
    );
    settle(&mut v, fx);
    settle(&mut v, older);
    assert_eq!(
        v.start.launch().mode.as_deref(),
        Some("auto"),
        "memory is what the disk holds"
    );
}

#[test]
fn a_knob_write_keeps_an_open_drop_confirmation() {
    let rt = runtime();
    let (_dir, mut v, fake) = opened(&rt);
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    let dirty = fake.spawned.lock().unwrap()[0].cwd.clone();
    put(dirty.join("scratch.txt"), "x\n");
    let id = last_tab(&v);
    settle(&mut v, vec![RepoMsg::Session(session::Msg::Close(id))]);
    let row = v.model.sessions.iter().find(|r| r.drop).cloned().unwrap();
    let RowKey::Stored(sid) = row.key else {
        panic!("{row:?}")
    };
    settle(&mut v, vec![RepoMsg::Start(Msg::Drop(sid))]);
    assert!(v.start.confirm_drop.is_some(), "asked");
    let knobs = v.agents_changed();
    settle(&mut v, drain(knobs));
    settle(&mut v, vec![save_for_project(Knob::Mode, Some("plan"))]);
    assert!(
        v.start.confirm_drop.is_some(),
        "a Settings or composer knob write keeps it"
    );
    settle(&mut v, vec![RepoMsg::Start(Msg::Drop(sid))]);
    assert!(!dirty.exists(), "the second press drops it");
}

fn sessions_spawned(fake: &FakeHarness) -> Vec<mono_agents::harness::fake::Spawned> {
    let all = fake.spawned.lock().unwrap().clone();
    all.into_iter().filter(|s| !s.throwaway).collect()
}

fn key_press(
    key: iced::keyboard::Key,
    physical: iced::keyboard::key::Code,
    focused: bool,
) -> iced::widget::text_editor::KeyPress {
    use iced::keyboard::{Modifiers, key::Physical};
    use iced::widget::text_editor::{KeyPress, Status};
    KeyPress {
        key: key.clone(),
        modified_key: key,
        physical_key: Physical::Code(physical),
        modifiers: Modifiers::COMMAND,
        text: None,
        status: if focused {
            Status::Focused { is_hovered: false }
        } else {
            Status::Active
        },
    }
}

#[test]
fn the_prompt_cancels_and_starts_only_while_focused() {
    use iced::keyboard::{Key, key::Code};
    let esc = || Key::Named(Named::Escape);
    let enter = || Key::Named(Named::Enter);
    assert!(prompt_keys(key_press(esc(), Code::Escape, false)).is_none());
    assert!(prompt_keys(key_press(enter(), Code::Enter, false)).is_none());
    assert!(matches!(
        prompt_keys(key_press(enter(), Code::Enter, true)),
        Some(Binding::Custom(Msg::Press))
    ));
}

#[test]
fn a_session_with_no_tab_wears_its_state_word_in_its_avatar() {
    use crate::kit::avatar::State;
    for (word, want) in [
        ("interrupted", State::Stopped),
        ("stopped", State::Stopped),
        ("failed", State::Failed),
        ("done", State::Idle),
        ("ended", State::Ended),
        ("anything else", State::Ended),
    ] {
        assert_eq!(stored_state(word), want, "{word}");
    }
}

#[test]
fn a_live_session_asking_a_question_is_a_question_row_in_its_pink() {
    let mut asking = live(7, None, true);
    asking.question = true;
    let quiet = live(8, None, true);
    let rows = rows("acme", &[asking, quiet], &Loaded::default());
    let word = |tab: TabId| {
        rows.iter()
            .find(|r| r.key == RowKey::Tab(tab))
            .map(|r| {
                (
                    r.state.as_str(),
                    super::super::sessions::state_tag(Look::DEFAULT, r),
                )
            })
            .unwrap()
    };
    assert_eq!(word(7), ("Question", Some(crate::theme::QUESTION)));
    assert_eq!(word(8), ("working…", None), "a working one keeps its word");
}

#[test]
fn a_profiles_enrolled_sync_folder_names_its_own_tenants() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("mono.db");
    let personal = dir.path().join("cfg-personal");
    let lines = [
        parse_profile(&format!("Personal = {}", personal.display())).unwrap(),
        parse_profile(&format!("Work = {}", dir.path().join("cfg-work").display())).unwrap(),
    ];
    AgentSettings::set_profiles(&Settings::open_at(&db).unwrap(), &lines).unwrap();
    let who = personal.to_string_lossy().into_owned();
    let ep = mono_sync::client::Endpoint {
        addr: "127.0.0.1:8443".into(),
        name: "127.0.0.1".into(),
        ca_pem: "ca".into(),
    };
    let id = mono_sync::client::Identity {
        device: "d1".into(),
        user: "dev".into(),
        actor: "a1".into(),
        key_pem: "k".into(),
        cert_pem: "c".into(),
        tenants: vec!["personal:dev".into()],
    };
    let sync = mono_sync::local::dir(dir.path(), Some(&who));
    mono_sync::daemon::save(&sync, &ep, &id, Some(&who)).unwrap();
    let l = load(&LoadSpec {
        db: Some(db),
        repo: None,
        session: None,
        audit: None,
        gate: None,
        now: 0,
        known: std::collections::HashMap::new(),
        sync: None,
        home: mono_agents::harness::profiles::Home::default(),
    });
    assert_eq!(l.tenants, [("personal:dev".to_owned(), who.clone())]);
    assert!(is_mine(&l, Some(&who), "personal:dev"));
    let work = dir.path().join("cfg-work").to_string_lossy().into_owned();
    assert!(
        !is_mine(&l, Some(&work), "personal:dev"),
        "Work never sees it"
    );
}

fn stored_title(v: &RepoView, id: SessionId) -> String {
    let row = v.model.sessions.iter().find(|r| r.session == Some(id));
    let Some(r) = row else {
        panic!("no row for {id:?}: {:?}", v.model.sessions)
    };
    r.title.clone()
}

fn with_old_session(rt: &tokio::runtime::Runtime) -> (tempfile::TempDir, RepoView, SessionId) {
    let (dir, mut v, _fake) = opened(rt);
    let repo = v.session.as_ref().unwrap().repo_row.as_ref().unwrap().id;
    let old = stored_session(&dir.path().join("mono.db"), repo, true);
    let reload = v.reload_start();
    settle(&mut v, drain(reload));
    v.model.workspace = WorkspaceTab::Sessions;
    (dir, v, old)
}

#[test]
fn a_right_press_on_a_session_row_opens_rename_archive_and_delete() {
    let rt = runtime();
    let (_dir, mut v, old) = with_old_session(&rt);
    let title = stored_title(&v, old);
    let size = Size::new(420.0, 900.0);
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        size,
        v.workspace(Look::DEFAULT),
    );
    let at = ui
        .find(title.as_str())
        .unwrap()
        .visible_bounds()
        .unwrap()
        .center();
    ui.point_at(at);
    ui.simulate([iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
        iced::mouse::Button::Right,
    ))]);
    let sent: Vec<RepoMsg> = ui.into_messages().collect();
    assert!(
        sent.iter()
            .any(|m| matches!(m, RepoMsg::Start(Msg::RowMenu(id, _)) if *id == old)),
        "{sent:?}"
    );
    settle(&mut v, sent);
    let menu = v.start_menu_view(Look::DEFAULT).expect("the row menu");
    let mut ui = crate::testing::simulator(menu);
    for label in ["Rename", "Archive", "Delete…"] {
        assert!(ui.find(label).is_ok(), "{label}");
    }
}

#[test]
fn a_rename_and_an_archive_reach_the_store_and_the_rows() {
    let rt = runtime();
    let (dir, mut v, old) = with_old_session(&rt);
    let before = stored_title(&v, old);
    pick(&mut v, Pick::Rename(old));
    assert_eq!(
        v.start.renaming,
        Some((old, before.clone())),
        "the field starts on the title"
    );
    assert!(v.start_escape(), "Esc cancels the rename");
    assert_eq!(stored_title(&v, old), before);
    pick(&mut v, Pick::Rename(old));
    let typed = "zabbix proxy firewall".to_owned();
    settle(
        &mut v,
        vec![
            RepoMsg::Start(Msg::RenameEdit(typed.clone())),
            RepoMsg::Start(Msg::RenameDone(true)),
        ],
    );
    assert_eq!(stored_title(&v, old), typed, "the row shows the new name");
    let store = Store::open(&dir.path().join("mono.db")).unwrap();
    let repo = v.session.as_ref().unwrap().repo_row.as_ref().unwrap().id;
    let listed = sessions::for_repo(store.conn(), repo).unwrap();
    assert_eq!(listed[0].name.as_deref(), Some(typed.as_str()), "stored");
    let shown = |v: &RepoView| {
        let hits = super::super::sessions::filter(&v.model.sessions, "", &v.start.filter);
        hits.iter()
            .any(|ix| v.model.sessions[*ix].session == Some(old))
    };
    assert!(shown(&v));
    pick(&mut v, Pick::Archive(old, true));
    assert!(!shown(&v), "an archived row is hidden");
    pick(&mut v, Pick::Archived);
    assert!(shown(&v), "the Archived filter shows it");
    let row = v
        .model
        .sessions
        .iter()
        .find(|r| r.session == Some(old))
        .unwrap();
    assert!(row.archived);
    pick(&mut v, Pick::Archive(old, false));
    pick(&mut v, Pick::Archived);
    assert!(shown(&v), "unarchived");
}

#[test]
fn delete_asks_with_the_lost_work_then_removes_row_transcript_and_worktree() {
    let rt = runtime();
    let (dir, mut v, fake) = opened(&rt);
    settle(&mut v, vec![RepoMsg::Start(Msg::Press)]);
    let dirty = fake.spawned.lock().unwrap()[0].cwd.clone();
    put(dirty.join("scratch.txt"), "x\n");
    let id = last_tab(&v);
    settle(&mut v, vec![RepoMsg::Session(session::Msg::Close(id))]);
    v.model.workspace = WorkspaceTab::Sessions;
    let row = v.model.sessions.iter().find(|r| r.drop).cloned().unwrap();
    let RowKey::Stored(sid) = row.key else {
        panic!("{row:?}")
    };
    let store = Store::open(&dir.path().join("mono.db")).unwrap();
    let transcript = sessions::get(store.conn(), sid)
        .unwrap()
        .unwrap()
        .transcript_path;
    assert!(transcript.exists());
    pick(&mut v, Pick::Delete(sid));
    let asked = v.start.deleting.clone().expect("asked first");
    assert_eq!(asked.kept, Some(checkout::Kept::Dirty(1)));
    let question = v.start_menu_view(Look::DEFAULT).expect("the question");
    let mut ui = crate::testing::simulator(question);
    assert!(ui.find(DELETE_GONE).is_ok());
    assert!(
        ui.find("The worktree has 1 file changed; it is lost too.")
            .is_ok()
    );
    drop(ui);
    assert!(dirty.exists(), "nothing goes before the answer");
    settle(&mut v, vec![RepoMsg::Start(Msg::DeleteAnswer(true))]);
    assert_eq!(v.start.notice, None);
    assert!(!dirty.exists(), "the worktree is gone");
    assert!(!transcript.exists(), "the transcript is gone");
    assert!(sessions::get(store.conn(), sid).unwrap().is_none());
    assert!(!v.model.sessions.iter().any(|r| r.session == Some(sid)));
}

#[test]
fn an_open_tab_cannot_be_deleted_and_a_working_one_neither_archived() {
    let id = SessionId::new();
    let loaded = Loaded {
        stored: vec![Stored {
            listed: listed(id, true),
            about: RowAbout::default(),
            age: "1 h ago".into(),
            audited: None,
            worktree: None,
            kept: None,
        }],
        ..Loaded::default()
    };
    let state = |working| {
        let rows = rows("acme", &[live(7, Some(id), working)], &loaded);
        row_items(id, &rows)
            .into_iter()
            .filter_map(|i| match i {
                Item::Act {
                    label,
                    enabled,
                    hint,
                    ..
                } => Some((label, enabled, hint)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let open = state(false);
    assert!(open.contains(&("Delete…".into(), false, Some(CLOSE_TAB_FIRST.into()))));
    assert!(
        open.contains(&("Archive".into(), true, None)),
        "archive closes the tab"
    );
    assert!(open.contains(&("Rename".into(), true, None)));
    let working = state(true);
    assert!(working.contains(&("Archive".into(), false, Some(STOP_FIRST.into()))));
    assert!(working.contains(&("Delete…".into(), false, Some(STOP_FIRST.into()))));
}
