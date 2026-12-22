use super::*;
use crate::views::memory::model::{Msg as MemMsg, PassRow};
use crate::views::session::model::{Effect as SessionEffect, Header};
use crate::views::session::transcript;
use iced::Size;
use mono_agents::harness::SessionEvent;
use mono_agents::harness::claude::parse_line;
use mono_core::memory::Kind;

const OUT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/ui-audit");
const SIZE: Size = Size::new(1280.0, 860.0);
const COMPARE: Size = Size::new(1206.0, 900.0);
const SESSION: &str = include_str!("../../../../../tests/fixtures/claude/session.jsonl");
const QUESTION: &str = include_str!("../../../../../tests/fixtures/claude/ask-user-question.jsonl");

fn black(app: &mut App) {
    use mono_core::settings::{GeneralSettings, Settings, Theme};
    let settings = Settings::new(mono_core::store::Store::open_in_memory().unwrap());
    let g = GeneralSettings {
        glass_opacity: 70,
        theme: Theme::Black,
        ..GeneralSettings::load(&settings).unwrap()
    };
    let _ = app.update(Message::Settings(views::settings::Msg::General(g)));
}

fn shot(app: &App, name: &str) {
    shot_at(app, name, SIZE);
}

fn shot_at(app: &App, name: &str, size: Size) {
    let path = std::path::PathBuf::from(OUT).join(format!("app-{name}.png"));
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_file_name(format!("app-{name}-wgpu.png")));
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, app.view());
    ui.snapshot(&app.look.iced_theme())
        .unwrap()
        .matches_image(&path)
        .unwrap();
}

fn pass() -> PassRow {
    PassRow {
        share: Vec::new(),
        id: 3,
        when: String::new(),
        added: vec![(
            Kind::Convention,
            "Run cargo test -p the crate before a commit.".into(),
        )],
        replaced: vec![(
            Kind::Decision,
            "Limits reader takes resetsAt.".into(),
            "Limits reader accepts both resets_at and resetsAt.".into(),
        )],
        removed: vec![(Kind::Gotcha, "CLI sends thinking empty.".into())],
    }
}

fn usage(id: &str, rq: &str, read: u64, write: u64, out: Option<u64>) -> SessionEvent {
    SessionEvent::Usage(Box::new(mono_agents::harness::Usage {
        message_id: id.into(),
        request_id: Some(rq.into()),
        model: None,
        input: 2,
        cache_read: read,
        cache_write: write,
        output: out,
        at: None,
    }))
}

fn on_session(app: &mut App, id: RepoId, events: Vec<SessionEvent>) -> session::model::TabId {
    on_turns(app, id, vec![("Describe the project", events)], SIZE, true)
}

fn on_turns(
    app: &mut App,
    id: RepoId,
    turns: Vec<(&str, Vec<SessionEvent>)>,
    size: Size,
    learn: bool,
) -> session::model::TabId {
    on_turns_as(app, id, turns, (size, learn), (None, None))
}

fn on_turns_as(
    app: &mut App,
    id: RepoId,
    turns: Vec<(&str, Vec<SessionEvent>)>,
    (size, learn): (Size, bool),
    (profile, warn): (Option<&str>, Option<String>),
) -> session::model::TabId {
    let look = app.look;
    let v = project(app, id);
    v.model = crate::views::repo::model::fixtures::loaded();
    v.model.tabs.open(Tab::Session);
    let _ = v.apply(repo_model::Msg::FocusTab(Tab::Session));
    let header = Header {
        workstream: Some("main".into()),
        started: Some(std::time::Instant::now()),
        ..Header::default()
    };
    let tab = v.session_page.seat_agent(header, profile, Vec::new());
    let m = &mut v.session_page.model;
    let mut fx = Vec::new();
    if let Some(w) = warn {
        fx.extend(m.warn(tab, w));
    }
    let at = std::time::Instant::now();
    let mut seq = 0;
    for (text, events) in turns {
        fx.extend(m.send(tab, text, Vec::new()).unwrap_or_default());
        for e in events {
            seq += 1;
            fx.extend(m.agent_out(tab, 1, seq, at, session::agent::Out::Event(e)));
        }
    }
    if learn {
        fx.extend(m.learned(tab, Some(pass())));
    }
    let width = list_width(app, size);
    let v = project(app, id);
    let cols = session::view::columns(look, width);
    fx.extend(v.session_page.model.cols(tab, cols));
    let fit = transcript::prose::Fit::of(look);
    while let Some(e) = fx.pop() {
        if let SessionEffect::Layout(j) = e {
            let laid = transcript::layout_fit(&j.entries, &j.open, j.cols, Some(fit));
            fx.extend(v.session_page.model.laid(tab, j.rev, Arc::new(laid)));
        }
    }
    tab
}

fn list_width(app: &App, size: Size) -> f32 {
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, app.view());
    ui.find(app.selected().unwrap().session_page.transcript_id())
        .unwrap()
        .bounds()
        .width
}

fn call(id: &str, name: &str, input: serde_json::Value) -> SessionEvent {
    SessionEvent::ToolCall {
        id: id.into(),
        name: name.into(),
        input,
    }
}

fn result(id: &str, content: &str, is_error: bool) -> SessionEvent {
    SessionEvent::ToolResult {
        id: id.into(),
        content: content.into(),
        is_error,
    }
}

fn thought(text: &str) -> SessionEvent {
    SessionEvent::Thinking { text: text.into() }
}

fn said(text: &str) -> SessionEvent {
    SessionEvent::Text { text: text.into() }
}

fn done() -> SessionEvent {
    SessionEvent::Done {
        success: true,
        text: String::new(),
    }
}

pub(super) fn limits_turns() -> Vec<(&'static str, Vec<SessionEvent>)> {
    use serde_json::json;
    let file = "crates/agents/src/limits.rs";
    vec![
        (
            "Why does the limits_window test fail after the CLI update?",
            vec![
                thought(
                    "I'll check what limits.rs reads and run the test.\nLooks like the CLI renamed a field.",
                ),
                call("r1", "Read", json!({ "file_path": file })),
                result("r1", "pub fn window(v: &Value) -> Option<Window> {", false),
                call(
                    "b1",
                    "Bash",
                    json!({ "command": "cargo test -p mono-agents limits_window" }),
                ),
                result("b1", "test limits_window ... FAILED", true),
                said(
                    "CLI 2.1.312 renamed `resetsAt` to `resets_at`; `limits.rs` reads only the old name, so the window becomes `None`.",
                ),
                done(),
            ],
        ),
        (
            "Fix it and run the tests.",
            vec![
                thought("I'll read both names, the new one first."),
                call(
                    "e1",
                    "Edit",
                    json!({ "file_path": file, "old_string": "\"resetsAt\"", "new_string": "\"resets_at\"" }),
                ),
                result("e1", "ok", false),
                call(
                    "b2",
                    "Bash",
                    json!({ "command": "cargo test -p mono-agents limits" }),
                ),
                result("b2", "test result: ok. 14 passed", false),
                said(
                    "Done: `limits.rs` takes `resets_at`, else `resetsAt`. 14 `limits` tests are green.",
                ),
                done(),
            ],
        ),
        (
            "Commit it.",
            vec![
                call(
                    "b3",
                    "Bash",
                    json!({ "command": "git commit -m \"Limits read resets_at\"" }),
                ),
                result("b3", "[main 9c41e2a] Limits read resets_at", false),
                said("Committed `9c41e2a` on `main`. The push is yours."),
                done(),
            ],
        ),
    ]
}

fn transcript_events() -> Vec<SessionEvent> {
    let mut e: Vec<SessionEvent> = SESSION.lines().filter_map(parse_line).collect();
    e.push(usage("m1", "req_1", 15021, 4127, None));
    e.push(usage("m2", "req_2", 19148, 263, Some(146)));
    e.push(SessionEvent::ToolCall {
        id: "note1".into(),
        name: mono_agents::ops::NOTE_WRITE_CALL.into(),
        input: serde_json::json!({
            "kind": "decision",
            "text": "Limits reader accepts both resets_at and resetsAt; the new name wins.",
            "paths": ["crates/agents/src/limits.rs"],
        }),
    });
    e.push(SessionEvent::ToolResult {
        id: "note1".into(),
        content: "ok".into(),
        is_error: false,
    });
    e
}

#[test]
#[ignore = "renders the audit frames; run by hand"]
fn audit_frames() {
    std::fs::create_dir_all(OUT).unwrap();
    let (mut app, _rt, ids) = with_projects(&["ansible", "monochrome", "teleport-resources"]);
    black(&mut app);
    let _ = on_session(&mut app, ids[0], transcript_events());
    shot(&app, "session");

    let (mut app, _rt, ids) = with_projects(&["monochrome"]);
    black(&mut app);
    let _ = on_turns(&mut app, ids[0], limits_turns(), COMPARE, false);
    app.look.motion = false;
    shot_at(&app, "limits", COMPARE);

    let (mut app, _rt, ids) = with_projects(&["ansible"]);
    black(&mut app);
    let _ = on_session(
        &mut app,
        ids[0],
        vec![
            SessionEvent::Thinking {
                text: "I will append to `notes.txt` and check `limits.rs` after.".into(),
            },
            SessionEvent::Text {
                text: "I appended \"hello\" after \"notes\" in `notes.txt`.".into(),
            },
        ],
    );
    shot(&app, "inline-code");

    let (mut app, _rt, ids) = with_projects(&["ansible"]);
    black(&mut app);
    let _ = on_session(
        &mut app,
        ids[0],
        vec![SessionEvent::Thinking {
            text: "I will append to `notes.txt` and check `limits.rs` after.".into(),
        }],
    );
    shot(&app, "inline-code-thinking");

    let (mut app, _rt, ids) = with_projects(&["ansible", "monochrome"]);
    black(&mut app);
    let ask = QUESTION
        .lines()
        .filter_map(parse_line)
        .find(|e| matches!(e, SessionEvent::PermissionAsked(_)))
        .unwrap();
    let tab = on_session(&mut app, ids[0], vec![ask]);
    project(&mut app, ids[0])
        .session_page
        .model
        .age_asks(tab, std::time::Duration::from_secs(5));
    shot(&app, "question");

    let (mut app, _rt, ids) = with_projects(&["ansible", "monochrome", "teleport-resources"]);
    black(&mut app);
    open_menu(&mut app, ids[0]);
    shot(&app, "project-menu");

    let (mut app, _rt, ids) = with_projects(&["ansible", "monochrome"]);
    black(&mut app);
    let v = project(&mut app, ids[0]);
    v.model = crate::views::repo::model::fixtures::loaded();
    v.model.workspace = repo_model::WorkspaceTab::Changes;
    shot(&app, "changes");

    let (mut app, _rt, ids) = with_projects(&["ansible", "monochrome"]);
    black(&mut app);
    settings_with(&mut app, ids[0], "Lint");
    shot(&app, "settings-general");
    let _ = app.update(Message::Settings(views::settings::Msg::Model(
        views::settings::model::Msg::Query("Repositories".into()),
    )));
    shot(&app, "settings-repositories");

    let (mut app, _rt, ids) = with_projects(&["ansible", "monochrome"]);
    black(&mut app);
    let _ = app.update(Message::Run(Action::OpenPage(crate::pages::Page::Memory)));
    let doc = crate::views::memory::model::MemoryDoc {
        repo: ids[0],
        query: String::new(),
        rows: Vec::new(),
        passes: vec![PassRow {
            share: Vec::new(),
            when: "11-14 14:02".into(),
            ..pass()
        }],
    };
    let _ = app.pages.memory.apply(MemMsg::Loaded {
        generation: 1,
        repo: ids[0],
        result: Ok(Arc::new(doc)),
    });
    shot(&app, "memory");
}

fn settings_with(app: &mut App, id: RepoId, query: &str) {
    use mono_core::domain::{Repo, RepoMeta};
    use mono_core::settings::Settings;
    use mono_core::store::{Store, repos};
    let _ = app.update(Message::Run(Action::OpenSettings));
    let store = Store::open_in_memory().unwrap();
    for (rid, name) in [(id, "ansible"), (RepoId::new(), "monochrome")] {
        let repo = Repo {
            id: rid,
            path: format!("/srv/{name}").into(),
            name: name.into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: RepoMeta::default(),
        };
        repos::insert(store.conn(), &repo).unwrap();
    }
    let settings = Settings::new(store);
    let overview = settings.overview().unwrap();
    let _ = app.update(Message::Settings(views::settings::Msg::Fetched {
        job: 1,
        result: Ok((views::settings::SettingsRef(Arc::new(settings)), overview)),
    }));
    let facts = views::settings::model::Facts {
        installed: mono_core::diagnostics::Tool::ALL.to_vec(),
        repos: vec![(
            id,
            views::settings::model::RepoFacts {
                branch: Some("main".into()),
                mr: true,
            },
        )],
    };
    let _ = app.update(Message::Settings(views::settings::Msg::Model(
        views::settings::model::Msg::Facts { seq: 1, facts },
    )));
    let _ = app.update(Message::Settings(views::settings::Msg::Model(
        views::settings::model::Msg::Query(query.into()),
    )));
}

fn at(id: &str, ms: i64, result: bool) -> SessionEvent {
    SessionEvent::At {
        id: id.into(),
        at: transcript::draw::unix_ms() - 1_500 + ms,
        result,
    }
}

fn timed(
    id: &str,
    name: &str,
    input: serde_json::Value,
    out: Option<(&str, bool)>,
    ms: (i64, i64),
) -> Vec<SessionEvent> {
    let mut v = vec![call(id, name, input), at(id, ms.0, false)];
    if let Some((content, failed)) = out {
        v.push(result(id, content, failed));
        v.push(at(id, ms.1, true));
    }
    v
}

fn ds_turns(live: bool) -> Vec<(&'static str, Vec<SessionEvent>)> {
    use serde_json::json;
    let file = "crates/agents/src/limits.rs";
    let mut one = vec![thought(
        "I'll check what limits.rs reads and run the test.\nLooks like the CLI renamed a field.",
    )];
    one.push(usage("m1", "req_1", 15021, 4127, None));
    one.extend(timed(
        "r1",
        "Read",
        json!({ "file_path": file }),
        Some(("pub fn window", false)),
        (0, 300),
    ));
    one.push(usage("m2", "req_2", 16021, 4127, None));
    one.extend(timed(
        "b1",
        "Bash",
        json!({ "command": "cargo test -p mono-agents limits_window" }),
        Some(("FAILED", true)),
        (400, 1800),
    ));
    one.push(usage("m3", "req_3", 16569, 18556, Some(485)));
    one.push(said("CLI 2.1.312 renamed `resetsAt` to `resets_at`; `limits.rs` reads only the old name, so the window becomes `None`."));
    one.push(done());
    let mut two = vec![thought("I'll read both names, the new one first.")];
    two.push(usage("m4", "req_4", 16569, 18556, None));
    two.extend(timed(
        "e1",
        "Edit",
        json!({ "file_path": file, "old_string": "a", "new_string": "b" }),
        Some(("ok", false)),
        (0, 200),
    ));
    if live {
        two.extend(timed(
            "b2",
            "Bash",
            json!({ "command": "cargo test -p mono-agents limits" }),
            None,
            (300, 0),
        ));
        return vec![
            (
                "Why does the limits_window test fail after the CLI update?",
                one,
            ),
            ("Fix it and run the tests.", two),
        ];
    }
    two.extend(timed(
        "b2",
        "Bash",
        json!({ "command": "cargo test -p mono-agents limits" }),
        Some(("14 passed", false)),
        (300, 1400),
    ));
    two.push(call(
        "n1",
        mono_agents::ops::NOTE_WRITE_CALL,
        json!({
            "kind": "decision",
            "text": "Limits reader accepts both resets_at and resetsAt; the new name wins.",
            "paths": [file],
        }),
    ));
    two.push(result("n1", "ok", false));
    two.push(usage("m5", "req_5", 17569, 18556, Some(300)));
    two.push(said(
        "Done: `limits.rs` takes `resets_at`, else `resetsAt`. 14 `limits` tests are green.",
    ));
    two.push(done());
    let mut three = timed(
        "b3",
        "Bash",
        json!({ "command": "git commit -m \"Limits read resets_at\"" }),
        Some(("[main 9c41e2a]", false)),
        (0, 400),
    );
    three.push(usage("m6", "req_6", 35000, 600, Some(120)));
    three.push(said("Committed `9c41e2a` on `main`. The push is yours."));
    three.push(done());
    vec![
        (
            "Why does the limits_window test fail after the CLI update?",
            one,
        ),
        ("Fix it and run the tests.", two),
        ("Commit it.", three),
    ]
}

fn ds_session(live: bool) -> (App, RepoId) {
    let (mut app, rt, ids) = with_projects(&["monochrome", "ansible", "teleport-resources"]);
    std::mem::forget(rt);
    black(&mut app);
    let tab = on_turns(&mut app, ids[0], ds_turns(live), SIZE, false);
    project(&mut app, ids[0])
        .session_page
        .model
        .retitle(tab, "Fix limits window".into());
    let _ = project(&mut app, ids[0]).update(repo::Msg::Initials(Some("Acme Dev".into())));
    app.look.motion = false;
    (app, ids[0])
}

#[test]
#[ignore = "renders the design-system frames; run by hand"]
fn ds_frames() {
    std::fs::create_dir_all(OUT).unwrap();
    shot(&ds_session(true).0, "ds-e1");
    let (mut e2, id) = ds_session(false);
    shot(&e2, "ds-e2");
    let _ = project(&mut e2, id).update(repo::Msg::ToggleContext);
    shot(&e2, "ds-context");
    let (mut app, _rt, ids) = with_projects(&["ansible", "monochrome", "teleport-resources"]);
    black(&mut app);
    settings_with(&mut app, ids[0], "Repositories");
    shot(&app, "ds-e3");
    shot(&memory_page(), "ds-e4");
}

fn memory_page() -> App {
    let (mut app, rt, ids) = with_projects(&["monochrome", "ansible", "teleport-resources"]);
    std::mem::forget(rt);
    black(&mut app);
    let _ = app.update(Message::Run(Action::OpenPage(crate::pages::Page::Memory)));
    let doc = crate::views::memory::model::MemoryDoc {
        repo: ids[0],
        query: String::new(),
        rows: Vec::new(),
        passes: vec![PassRow {
            share: Vec::new(),
            when: "11-14 14:02".into(),
            ..pass()
        }],
    };
    let _ = app.pages.memory.apply(MemMsg::Loaded {
        generation: 1,
        repo: ids[0],
        result: Ok(Arc::new(doc)),
    });
    app
}

fn mem_profiles(menu: bool) -> (App, RepoId) {
    use mono_agents::harness::profiles::Profile;
    let (mut app, rt, ids) = with_projects(&["monochrome", "ansible", "teleport-resources"]);
    std::mem::forget(rt);
    black(&mut app);
    let id = ids[0];
    let named = |name: &str, dir: &str| Profile {
        name: name.into(),
        config_dir: dir.into(),
        git: None,
    };
    let (work, personal) = (
        named("Work", "/home/u/.claude-work"),
        named("Personal", "/home/u/.claude"),
    );
    let launch = session::Launch {
        profile: Some(work.clone()),
        profiles: vec![work, personal],
        ..session::Launch::default()
    };
    project(&mut app, id).session_page.choose(launch);
    let warn = session::crowded_line("Personal", ".monochrome-worktrees/7c1e4a2b");
    let tab = on_turns_as(
        &mut app,
        id,
        ds_turns(false),
        (SIZE, false),
        (Some("Work"), Some(warn)),
    );
    let ask = QUESTION
        .lines()
        .filter_map(parse_line)
        .find(|e| matches!(e, SessionEvent::PermissionAsked(_)))
        .unwrap();
    let v = project(&mut app, id);
    let other = v
        .session_page
        .seat_agent(Header::default(), Some("Personal"), vec![ask]);
    v.session_page
        .model
        .retitle(other, "Docs pass for settings".into());
    v.session_page
        .model
        .retitle(tab, "Fix limits window".into());
    v.session_page.model.active = Some(tab);
    let _ = v.update(repo::Msg::Initials(Some("Acme Dev".into())));
    let _ = app.update(Message::Rail(projects::Msg::PickProfile("Work".into())));
    if menu {
        let _ = app.update(Message::Rail(projects::Msg::ProfileMenu));
    }
    app.look.motion = false;
    (app, id)
}

fn mem_cache(expired: bool) -> (App, RepoId) {
    use mono_agents::audit::{CacheState, Ttl};
    let (mut app, id) = ds_session(false);
    let now = time::OffsetDateTime::now_utc();
    let last = if expired {
        now - time::Duration::minutes(125)
    } else {
        now - time::Duration::seconds(79)
    };
    let ttl = Ttl::FiveMinutes;
    let state = CacheState {
        ttl: Some(ttl),
        last_response_at: last,
        expires_at: Some(last + ttl.duration()),
        model: None,
        input: 2,
        cache_read: 16_569,
        cache_write: 18_556,
        rewrite_tokens: 35_127,
    };
    let v = project(&mut app, id);
    let tab = v.session_page.model.active.unwrap();
    let _ = v.update(repo::Msg::Session(session::Msg::Cached(
        tab,
        Some(Box::new(state)),
    )));
    if expired {
        v.session_page
            .put_prompt(tab, "Continue from where you stopped.");
        let _ = v.update(repo::Msg::Session(session::Msg::Send(tab)));
    } else {
        let _ = v.update(repo::Msg::ToggleContext);
    }
    (app, id)
}

fn share_loaded(
    item: mono_sync::share::Item,
    (body, secret): (&str, Option<(&str, &str)>),
    (team, pre, reason): (bool, mono_sync::share::Choice, &str),
) -> Arc<crate::views::share::Loaded> {
    use mono_sync::share::{Masked, Preview, TeamDenied};
    let mut bytes = format!("monochrome-share/v1\nkind: record\n---\n{body}\n");
    let mut masked = Vec::new();
    if let Some((value, rule)) = secret {
        let start = bytes.find(value).unwrap();
        masked.push(Masked {
            start,
            len: value.len(),
            rule: rule.into(),
        });
        bytes = bytes.replacen(value, &"*".repeat(value.len()), 1);
    }
    Arc::new(crate::views::share::Loaded {
        preview: Preview {
            item,
            bytes,
            masked,
            denied: None,
            team_allowed: team,
            team: team.then(|| "team:monochrome".to_owned()),
            team_denied: (!team).then_some(TeamDenied::NoteMine),
            preselected: pre,
            reason: reason.into(),
        },
        joined: true,
    })
}

fn mem_row(
    clock: u64,
    kind: Kind,
    text: &str,
    (badge, origin): (Option<crate::views::share::Badge>, Option<&str>),
) -> crate::views::memory::model::MemoryRow {
    crate::views::memory::model::MemoryRow {
        audience: None,
        id: mono_core::memory::RecordId {
            actor: "0a1b".into(),
            clock,
        },
        kind,
        text: text.into(),
        paths: vec!["crates/agents/src/limits.rs".into()],
        stale: false,
        pinned: false,
        source: mono_core::memory::Source::Agent,
        created: "11-14".into(),
        mark: crate::views::share::Mark {
            badge,
            origin: origin.map(str::to_owned),
            shares: Vec::new(),
        },
    }
}

fn mem_share() -> App {
    use crate::views::memory::model::{MemoryDoc, Op};
    use crate::views::share::Badge;
    use mono_sync::share::{Choice, Item};
    let (mut app, rt, ids) = with_projects(&["monochrome", "ansible", "teleport-resources"]);
    std::mem::forget(rt);
    black(&mut app);
    let _ = app.update(Message::Run(Action::OpenPage(crate::pages::Page::Memory)));
    let first = mem_row(
        1,
        Kind::Decision,
        "Limits reader accepts both resets_at and resetsAt; the new name wins.",
        (None, None),
    );
    let rows = vec![
        first.clone(),
        mem_row(
            2,
            Kind::Convention,
            "Run cargo test -p <crate> before a commit.",
            (Some(Badge::Team), None),
        ),
        mem_row(
            3,
            Kind::Gotcha,
            "Worktree branches stay inside the project in .monochrome-worktrees.",
            (Some(Badge::Team), Some("alex · desktop-19c2")),
        ),
        mem_row(
            4,
            Kind::Note,
            "Release checklist lives in docs/release.md.",
            (Some(Badge::MyDevices), None),
        ),
    ];
    let doc = MemoryDoc {
        repo: ids[0],
        query: String::new(),
        rows,
        passes: Vec::new(),
    };
    let _ = app.pages.memory.apply(MemMsg::Loaded {
        generation: 1,
        repo: ids[0],
        result: Ok(Arc::new(doc)),
    });
    let _ = app.pages.memory.apply(MemMsg::Select(first.id.clone()));
    let _ = app.pages.memory.apply(MemMsg::Act {
        generation: 1,
        id: first.id.clone(),
        op: Op::ShareTo,
    });
    let loaded = share_loaded(
        Item::Record(first.id.clone()),
        (
            "- [decision] Limits reader accepts both resets_at and resetsAt; the new name wins.\n  evidence: crates/agents/src/limits.rs",
            None,
        ),
        (
            true,
            Choice::Team,
            "its session committed limits.rs in 9c41e2a",
        ),
    );
    let _ = app
        .pages
        .memory
        .apply(MemMsg::SyncPreviewed(first.id, Ok(loaded)));
    app
}

fn mem_share_note() -> App {
    use crate::views::notes::model::{Msg as N, NoteRow, NotesDoc, Op, Query};
    use mono_sync::share::{Choice, Item};
    let (mut app, rt, ids) = with_projects(&["monochrome", "ansible", "teleport-resources"]);
    std::mem::forget(rt);
    black(&mut app);
    let _ = app.update(Message::Run(Action::OpenPage(crate::pages::Page::Notes)));
    let note = NoteRow {
        id: 1,
        title: "Deploy env".into(),
        body: "Deploy reads DATABASE_URL from .env.local.".into(),
        kind: "data".into(),
        source: mono_core::store::notes::Source::Engineer,
        session: None,
        pinned: false,
        updated: "11-14 10:00".into(),
        mark: crate::views::share::Mark::default(),
    };
    let doc = NotesDoc {
        repo: ids[0],
        query: Query::default(),
        rows: vec![note],
        kinds: vec!["data".into()],
    };
    let _ = app.pages.notes.apply(N::Loaded {
        generation: 1,
        repo: ids[0],
        result: Ok(Arc::new(doc)),
    });
    let _ = app.pages.notes.apply(N::Select(1));
    let _ = app.pages.notes.apply(N::Act {
        generation: 1,
        id: 1,
        op: Op::Share,
    });
    let loaded = share_loaded(
        Item::Note(1),
        (
            "Deploy reads DATABASE_URL=postgres://app:hunter2hunter2@db:5432/app\nfrom .env.local.",
            Some(("hunter2hunter2", "url-password")),
        ),
        (
            false,
            Choice::MyDevices,
            "a note goes to your own devices only",
        ),
    );
    let _ = app.pages.notes.apply(N::Previewed(1, Ok(loaded)));
    app
}

fn mem_pass_share() -> App {
    use crate::views::memory::model::{MemoryDoc, PassShare};
    use crate::views::share::Badge;
    let (mut app, rt, ids) = with_projects(&["monochrome", "ansible", "teleport-resources"]);
    std::mem::forget(rt);
    black(&mut app);
    let _ = app.update(Message::Run(Action::OpenPage(crate::pages::Page::Memory)));
    let rid = |clock| mono_core::memory::RecordId {
        actor: "0a1b".into(),
        clock,
    };
    let p = PassRow::with_ids(
        3,
        "11-14 14:02".into(),
        vec![
            (
                Some(PassShare {
                    id: rid(1),
                    badge: Some(Badge::Team),
                }),
                (
                    Kind::Convention,
                    "Run cargo test -p <crate> before a commit.".into(),
                    None,
                ),
            ),
            (
                Some(PassShare {
                    id: rid(2),
                    badge: None,
                }),
                (
                    Kind::Decision,
                    "Limits reader accepts both resets_at and resetsAt; the new name wins.".into(),
                    Some("old".into()),
                ),
            ),
        ],
        vec![
            (
                "old".into(),
                Kind::Decision,
                "Limits reader takes resetsAt.".into(),
            ),
            (
                "gone".into(),
                Kind::Gotcha,
                "CLI 2.1.309 sends thinking empty without --thinking-display.".into(),
            ),
        ],
    );
    let doc = MemoryDoc {
        repo: ids[0],
        query: String::new(),
        rows: Vec::new(),
        passes: vec![p],
    };
    let _ = app.pages.memory.apply(MemMsg::Loaded {
        generation: 1,
        repo: ids[0],
        result: Ok(Arc::new(doc)),
    });
    app
}

fn sync_status(lost: bool, running: bool) -> mono_sync::queue::Status {
    mono_sync::queue::Status {
        running,
        pid: Some(41822),
        heartbeat_at: None,
        queued: 0,
        last_push_at: Some("2026-11-14T14:02:11Z".into()),
        last_error: None,
        log: Some(if lost {
            "locked: id_ecdsa: a randomised signature never repeats".into()
        } else {
            "ready".into()
        }),
        leases: vec![mono_sync::queue::Live {
            tenant: "personal:dev".into(),
            session: "7c1e4a2b-0000-4000-8000-000000000001".into(),
            owner_pid: 1,
            fencing: Some(2),
            expires_at: Some("2026-11-14T14:05:00Z".into()),
            ended: false,
            problem: lost.then(|| "the session is live on device desktop-19c2 until 15:00".into()),
        }],
    }
}

fn sync_keys() -> mono_sync::control::Keys {
    use mono_sync::control::{KeyView, Keys};
    let key = |name: &str, algorithm: &str, agent: bool, refused: Option<&str>| KeyView {
        name: name.into(),
        fingerprint: "SHA256:3f9aQ1x7Rk2vLm0ZpYw8Tn4Hc21e".into(),
        algorithm: algorithm.into(),
        agent,
        passphrase: false,
        unlocked: false,
        refused: refused.map(str::to_owned),
    };
    Keys {
        keys: vec![
            key("dev@laptop-7f3a", "ssh-ed25519", true, None),
            key(
                "~/.ssh/id_ecdsa",
                "ecdsa-sha2-nistp256",
                false,
                Some("an ECDSA signature is randomised, so it never repeats"),
            ),
            key(
                "sk-ssh-ed25519 (agent)",
                "sk-ssh-ed25519@openssh.com",
                true,
                Some("a hardware (sk-) key signs with a counter, so its signature never repeats"),
            ),
        ],
        log: Some("ready".into()),
    }
}

fn sync_snap(app: &mut App, status: mono_sync::queue::Status) {
    use crate::views::settings::sync::{Msg as S, Snap};
    use mono_sync::proto::{Member, MemberDevice};
    let snap = Snap {
        dir: "/tmp/sync".into(),
        enrolled: true,
        addr: Some("https://sync.local:8443".into()),
        device: Some("laptop-7f3a".into()),
        user: Some("dev".into()),
        tenants: vec!["personal:dev".into(), "team:monochrome".into()],
        status: Some(status),
        keys: Some(Ok(sync_keys())),
        ca: None,
    };
    app.settings.sync.snap = Some(Ok(Arc::new(snap)));
    app.settings.sync.profile = Some("Work".into());
    let dev = |id: &str| MemberDevice {
        id: id.into(),
        actor: "a".into(),
        revoked: false,
        banned: false,
    };
    let members = |tenant: &str, people: Vec<Member>| mono_sync::proto::Members {
        tenant: tenant.into(),
        kind: "team".into(),
        members: people,
    };
    let me = Member {
        user: "dev".into(),
        admin: true,
        devices: vec![dev("laptop-7f3a"), dev("desktop-19c2")],
    };
    let alex = Member {
        user: "alex".into(),
        admin: false,
        devices: vec![dev("mac-02")],
    };
    for (t, m) in [
        ("personal:dev", members("personal:dev", vec![me.clone()])),
        (
            "team:monochrome",
            members("team:monochrome", vec![me, alex]),
        ),
    ] {
        let _ = app.settings.sync.update(S::Members(t.into(), Ok(m)));
    }
}

fn mem_sync_ca(good: bool) -> App {
    use crate::views::settings::sync::Snap;
    let (mut app, rt, ids) = with_projects(&["monochrome", "ansible", "teleport-resources"]);
    std::mem::forget(rt);
    black(&mut app);
    settings_with(&mut app, ids[0], "Sync");
    let now = time::OffsetDateTime::now_utc();
    let ca = crate::testing::ca::Ca::generate_for(
        "mono-sync CA",
        &["sync.local".into(), "10.0.0.5".into()],
        now,
    );
    let pem = if good {
        ca.pem().to_owned()
    } else {
        ca.server_pem(&["sync.local".into()], now)
    };
    let sync = &mut app.settings.sync;
    sync.snap = Some(Ok(Arc::new(Snap::default())));
    sync.profile = Some("Work".into());
    sync.server = "https://sync.local:8443".into();
    sync.ca = "/home/u/.local/share/monochrome/sync/work/server-ca.pem".into();
    sync.ca_info = Some(mono_sync::cert::inspect(&pem, now));
    app
}

fn mem_embed() -> App {
    use crate::views::settings::embed::Msg as E;
    let (mut app, rt, ids) = with_projects(&["monochrome", "ansible", "teleport-resources"]);
    std::mem::forget(rt);
    black(&mut app);
    settings_with(&mut app, ids[0], "Embeddings");
    let saved = mono_core::store::vectors::Embedding {
        host: None,
        model: Some("bge-m3".into()),
    };
    let asked = app.settings.embed.asked;
    let models = Ok(vec!["bge-m3".into(), "embeddinggemma".into()]);
    let _ = app
        .settings
        .embed
        .update(E::Loaded(asked, saved, models), None);
    app
}

fn mem_sync_pass() -> App {
    use crate::views::settings::sync::Msg as S;
    let mut app = mem_sync();
    let Some(Ok(snap)) = app.settings.sync.snap.clone() else {
        panic!("a read snap");
    };
    let mut snap = (*snap).clone();
    let why = "locked: ~/.ssh/id_ed25519 needs its passphrase";
    if let Some(st) = snap.status.as_mut() {
        st.log = Some(why.into());
    }
    let mut keys = sync_keys();
    keys.keys[0] = mono_sync::control::KeyView {
        name: "~/.ssh/id_ed25519".into(),
        agent: false,
        passphrase: true,
        ..keys.keys[0].clone()
    };
    keys.log = Some(why.into());
    snap.keys = Some(Ok(keys));
    app.settings.sync.snap = Some(Ok(Arc::new(snap)));
    let _ = app
        .settings
        .sync
        .update(S::Phrase(mono_core::redact::Masked::new("hunter2")));
    app
}

fn mem_sync() -> App {
    let (mut app, rt, ids) = with_projects(&["monochrome", "ansible", "teleport-resources"]);
    std::mem::forget(rt);
    black(&mut app);
    settings_with(&mut app, ids[0], "Sync");
    sync_snap(&mut app, sync_status(false, true));
    let _ = app.spread_leases();
    let _ = app
        .settings
        .sync
        .update(crate::views::settings::sync::Msg::InviteOpen(
            "team:monochrome".into(),
        ));
    let _ = app
        .settings
        .sync
        .update(crate::views::settings::sync::Msg::InviteUser("alex".into()));
    let _ = app
        .settings
        .sync
        .update(crate::views::settings::sync::Msg::Invited(Ok((
            "MONO-7Q4K-2XRD".into(),
            "2026-11-15T14:02:00Z".into(),
        ))));
    app
}

fn mem_remote() -> App {
    use mono_core::store::shares::RemoteSession;
    let (mut app, id) = ds_session(false);
    let v = project(&mut app, id);
    v.model.workspace = crate::views::repo::model::WorkspaceTab::Sessions;
    v.model.sessions = crate::views::repo::sessions::tests::fake();
    let remote = |s: &str, state: &str| RemoteSession {
        tenant: "personal:dev".into(),
        session: s.into(),
        origin: Some("dev · desktop-19c2".into()),
        state: state.into(),
        at: "2026-11-14T14:02:00Z".into(),
    };
    let loaded = crate::views::repo::start::Loaded {
        remote: vec![
            remote("9b2d0c11-0000-4000-8000-000000000001", "ended"),
            remote("4f7e3a90-0000-4000-8000-000000000002", "live"),
        ],
        ..(*v.start.loaded).clone()
    };
    let place = |title: &str, branch: &str| mono_sync::control::RemotePlace {
        project: Some("github.com/acme/monochrome".into()),
        title: Some(title.into()),
        branch: Some(branch.into()),
    };
    let loaded = crate::views::repo::start::Loaded {
        places: crate::views::repo::remote::Placed::Here {
            places: [
                (
                    "9b2d0c11-0000-4000-8000-000000000001".to_owned(),
                    place("Release notes draft", "main"),
                ),
                (
                    "4f7e3a90-0000-4000-8000-000000000002".to_owned(),
                    place("CI flake in forge refresh", "mc/ci-flake"),
                ),
            ]
            .into(),
            mine: vec!["github.com/acme/monochrome".into()],
        },
        ..loaded
    };
    v.start.loaded = Arc::new(loaded);
    v.start.remote.pick = Some("9b2d0c11-0000-4000-8000-000000000001".into());
    app
}

fn mem_lease() -> App {
    let (mut app, id) = ds_session(false);
    let session =
        mono_core::domain::SessionId("7c1e4a2b-0000-4000-8000-000000000001".parse().unwrap());
    let v = project(&mut app, id);
    let tab = v.session_page.model.active.unwrap();
    v.session_page.model.set_session(tab, session);
    sync_snap(&mut app, sync_status(true, true));
    let lost = app.settings.sync.lost();
    let _ = project(&mut app, id).update(repo::Msg::Session(
        crate::views::session::Msg::LeasesLost(lost),
    ));
    app
}

#[test]
fn the_profile_menu_floats_under_the_switcher_and_moves_nothing() {
    use crate::views::projects::profile_bar::SETTINGS_LINE;
    let (mut app, _) = mem_profiles(false);
    let search = {
        let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), SIZE, app.view());
        assert!(ui.find(SETTINGS_LINE).is_err(), "shut");
        ui.find("Search").unwrap().bounds()
    };
    let _ = app.update(Message::Rail(projects::Msg::ProfileMenu));
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), SIZE, app.view());
    assert_eq!(ui.find("Search").unwrap().bounds(), search, "AM1: no push");
    let line = ui.find(SETTINGS_LINE).unwrap().bounds();
    let switch = ui.find("Work").unwrap().bounds();
    assert!(line.y > switch.y + switch.height, "{line:?} {switch:?}");
    assert!(line.y + line.height > search.y, "over the search row");
    let (at, w) = projects::profile_menu_place(
        app.look,
        iced::Point::new(
            kit::block::GAP,
            titlebar::height(app.look) + kit::block::GAP,
        ),
        app.sides.rail_splitter.width(),
    );
    assert!(at.y > switch.y + switch.height && at.y < line.y, "{at:?}");
    assert!(
        at.x < switch.x && at.x + w > line.x + line.width,
        "{at:?} {w}"
    );
    let msgs: Vec<Message> = {
        ui.click(SETTINGS_LINE).unwrap();
        ui.into_messages().collect()
    };
    assert!(
        matches!(
            msgs.as_slice(),
            [Message::Rail(projects::Msg::ProfileSettings)]
        ),
        "{msgs:?}"
    );
}

#[test]
#[ignore = "renders the memory-round UI frames; run by hand"]
fn mem_frames() {
    std::fs::create_dir_all(OUT).unwrap();
    shot(&mem_profiles(true).0, "mem-profiles");
    shot(&mem_cache(false).0, "mem-cache");
    shot(&mem_cache(true).0, "mem-cache-expired");
    let tall = Size::new(1280.0, 1240.0);
    shot_at(&mem_share(), "mem-share", tall);
    shot_at(&mem_share_note(), "mem-share-note", tall);
    shot(&mem_pass_share(), "mem-pass-share");
    shot_at(&mem_sync(), "mem-sync", tall);
    shot_at(&mem_sync_pass(), "mem-sync-pass", tall);
    let mut unlink = mem_sync();
    let ask = crate::views::settings::sync::Msg::UnlinkAsk(true);
    let _ = unlink.settings.sync.update(ask);
    shot_at(&unlink, "mem-sync-unlink", tall);
    shot(&mem_embed(), "mem-embed");
    shot_at(&mem_sync_ca(true), "mem-sync-ca", tall);
    shot_at(&mem_sync_ca(false), "mem-sync-ca-bad", tall);
    shot(&mem_lease(), "mem-lease");
    shot(&mem_remote(), "mem-remote");
    let mut locked = memory_page();
    sync_snap(&mut locked, sync_status(true, true));
    let _ = locked.spread_leases();
    shot(&locked, "mem-log-locked");
}

#[test]
fn a_stale_lease_makes_the_tab_read_only_with_the_az1_line_first() {
    let (mut app, id) = ds_session(false);
    let session =
        mono_core::domain::SessionId("7c1e4a2b-0000-4000-8000-000000000001".parse().unwrap());
    let tab = {
        let v = project(&mut app, id);
        let tab = v.session_page.model.active.unwrap();
        v.session_page.model.set_session(tab, session);
        tab
    };
    let stale = "the lease is stale: another device took the session or it expired";
    let mut status = sync_status(false, true);
    status.leases[0].fencing = None;
    status.leases[0].problem = Some(stale.into());
    sync_snap(&mut app, status);
    for m in crate::testing::drain(app.spread_leases()) {
        let _ = app.update(m);
    }
    let a = project(&mut app, id).session_page.model.agent(tab).unwrap();
    assert!(!a.sendable(), "read-only until Continue here");
    let head = format!(
        "{} {}",
        crate::views::session::view::LOST_MARK,
        crate::views::session::model::refused_line(stale)
    );
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), SIZE, app.view());
    let first = ui.find(head.as_str()).unwrap().bounds();
    let asked = ui
        .find("Why does the limits_window test fail after the CLI update?")
        .unwrap()
        .bounds();
    assert!(first.y + first.height <= asked.y, "AZ1 first");
    assert!(ui.find(crate::views::session::model::LEASE_LOST).is_ok());
}

#[test]
fn a_lost_lease_reaches_the_tab_and_the_status_bar_and_a_locked_log_reaches_memory() {
    let mut app = mem_lease();
    let _ = app.spread_leases();
    assert!(app.pages.memory.log_locked, "AK1");
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), SIZE, app.view());
    assert!(ui.find("lease lost: Fix limits window").is_ok(), "AY1");
    assert!(
        ui.find(crate::views::session::model::LEASE_LOST).is_ok(),
        "AZ1"
    );
    let why = app.settings.sync.lost()[0].1.clone();
    let head = format!(
        "{} {}",
        crate::views::session::view::LOST_MARK,
        crate::views::session::model::refused_line(&why)
    );
    let first = ui.find(head.as_str()).unwrap().bounds();
    let asked = ui
        .find("Why does the limits_window test fail after the CLI update?")
        .unwrap()
        .bounds();
    assert!(
        first.y + first.height <= asked.y,
        "AZ1: the first transcript line"
    );
    let mut healthy = memory_page();
    sync_snap(&mut healthy, sync_status(false, true));
    let _ = healthy.spread_leases();
    assert!(!healthy.pages.memory.log_locked);
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), SIZE, healthy.view());
    assert!(
        ui.find("sync service not running").is_err(),
        "healthy says nothing"
    );
}
