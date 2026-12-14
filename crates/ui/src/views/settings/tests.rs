use super::controls::{
    ALERT_DENIED, ALERT_OPEN, ALERT_UNSUPPORTED, Guard, NOT_SET, choice_pills, placeholder,
    suggested_control, suggestions,
};
use super::model::{Field, Masked, Target};
use super::profiles::{
    PROFILE_GIT_HINT, PROFILE_UNSAVED, ProfileRow, profiles_rows, remove_question,
};
use super::repos::LINTERS_HEAD;
use super::rows::{line, meta};
use super::watch::{changes, lint_changes, scoped};
use super::*;
use crate::icons::ui::Ui;
use crate::kit;
use crate::kit::avatar;
use crate::testing::geometry::{disjoint, uncut_ui};
use crate::testing::ph;
use crate::theme;
use iced::futures::executor::block_on;
use mono_core::diagnostics::Tool;
use mono_core::domain::{Repo, RepoId};
use mono_core::settings::{Kind, Section, Setting};
use mono_core::store::{Store, repos};

fn pool() -> (Pool, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    (Pool::new(rt.handle().clone()), rt)
}

fn repo(path: &str) -> Repo {
    Repo {
        id: RepoId::new(),
        path: path.into(),
        name: path.rsplit('/').next().unwrap().into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: mono_core::domain::RepoMeta::default(),
    }
}

fn open_with(rs: &[Repo]) -> (SettingsRef, Overview) {
    let store = Store::open_in_memory().unwrap();
    for r in rs {
        repos::insert(store.conn(), r).unwrap();
    }
    let s = Settings::new(store);
    let overview = s.overview().unwrap();
    (SettingsRef(Arc::new(s)), overview)
}

fn from_disk(open: &SettingsRef) -> (SettingsView, tokio::runtime::Runtime) {
    let (pool, rt) = pool();
    let mut v = SettingsView::new(pool, crate::testing::wiring());
    let _ = v.open();
    let result = Ok((open.clone(), open.0.overview().unwrap()));
    let _ = v.update(Msg::Fetched { job: 1, result });
    assert!(v.model.is_loaded(), "the load was taken");
    (v, rt)
}

fn own_row(open: &SettingsRef, s: Setting) -> Option<String> {
    let o = open.0.overview().unwrap();
    let rows = &o.repos[0].overrides;
    rows.iter().find(|(k, _)| *k == s).map(|(_, t)| t.clone())
}

fn ready(rs: &[Repo]) -> (SettingsView, tokio::runtime::Runtime) {
    let (pool, rt) = pool();
    let mut v = SettingsView::new(pool, crate::testing::wiring());
    let _ = v.open();
    let _ = v.update(Msg::Fetched {
        job: 1,
        result: Ok(open_with(rs)),
    });
    (v, rt)
}

fn with_facts(v: &mut SettingsView, tools: &[Tool], repos: &[(RepoId, &str, bool)]) {
    let seq = v.model.next_facts();
    let facts = model::Facts {
        installed: tools.to_vec(),
        repos: repos
            .iter()
            .map(|(id, branch, mr)| {
                let branch = Some((*branch).to_owned());
                (*id, model::RepoFacts { branch, mr: *mr })
            })
            .collect(),
    };
    let _ = v.update(Msg::Model(model::Msg::Facts { seq, facts }));
}

fn messages(v: &SettingsView, act: impl FnOnce(&mut iced_test::Simulator<'_, Msg>)) -> Vec<String> {
    let size = iced::Size::new(1024.0, 900.0);
    let el = v.view(Look::DEFAULT);
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
    act(&mut ui);
    ui.into_messages().map(|m| format!("{m:?}")).collect()
}

#[test]
fn boot_reads_the_general_section_and_look_changes_read_it_again() {
    use crate::testing::drain;
    let dir = tempfile::tempdir().unwrap();
    let (pool, _rt) = pool();
    let mut v = SettingsView::new(pool, crate::testing::wiring());
    let booted = drain(v.boot(Some(dir.path().join("m.db"))));
    assert!(
        matches!(booted.as_slice(), [Msg::Booted(1, Ok(_))]),
        "{booted:?}"
    );
    let _ = v.update(booted.into_iter().next().unwrap());
    assert!(format!("{:?}", v.settings.clone().unwrap()).starts_with("Settings"));
    let again = drain(v.update(Msg::LookChanged));
    assert!(
        matches!(again.as_slice(), [Msg::GeneralRead(2, _)]),
        "{again:?}"
    );
    let g = general_of(&again);
    let passed = drain(v.update(Msg::GeneralRead(3, g.clone())));
    assert!(matches!(passed.as_slice(), [Msg::General(_)]), "{passed:?}");
    assert!(drain(v.update(Msg::GeneralRead(2, g.clone()))).is_empty());
    assert!(drain(v.update(Msg::General(g))).is_empty());
    let (pool, _rt2) = self::pool();
    let mut none = SettingsView::new(pool, crate::testing::wiring());
    let failed = drain(none.boot(None));
    assert!(matches!(failed.as_slice(), [Msg::Booted(_, Err(_))]));
    assert!(drain(none.update(failed.into_iter().next().unwrap())).is_empty());
    assert!(drain(none.update(Msg::LookChanged)).is_empty());
}

#[test]
fn store_wrap_writes_the_setting_and_without_a_database_says_so() {
    use crate::testing::drain;
    let (mut v, _rt) = ready(&[]);
    let done = drain(v.update(Msg::StoreWrap(false)));
    assert!(
        matches!(done.as_slice(), [Msg::WrapStored(Ok(()))]),
        "{done:?}"
    );
    let s = v.settings.clone().unwrap();
    assert!(!GeneralSettings::load(&s.0).unwrap().diff_wrap);
    assert!(drain(v.update(Msg::WrapStored(Ok(())))).is_empty());
    assert!(drain(v.update(Msg::WrapStored(Err("disk".into())))).is_empty());
    let (pool, _rt2) = self::pool();
    let mut none = SettingsView::new(pool, crate::testing::wiring());
    let failed = drain(none.update(Msg::StoreWrap(true)));
    assert!(
        matches!(failed.as_slice(), [Msg::WrapStored(Err(e))] if e == NOT_OPEN),
        "{failed:?}"
    );
}

#[test]
fn the_wrap_setting_has_no_row_on_the_page() {
    let (v, _rt) = ready(&[]);
    let rows = v.model.sections();
    assert!(
        rows.iter().all(|s| !s.settings.contains(&Setting::DiffWrap)
            && !s.advanced.contains(&Setting::DiffWrap))
    );
}

fn general_of(msgs: &[Msg]) -> mono_core::settings::GeneralSettings {
    match &msgs[0] {
        Msg::General(g) | Msg::GeneralRead(_, g) => g.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn jobs_that_stop_are_reported_as_failed() {
    let (pool, rt) = pool();
    rt.shutdown_background();
    let load = block_on(run_effect(pool, None, || None, Effect::Load { job: 1 }));
    assert!(format!("{load:?}").contains("the settings job stopped"));
}

#[test]
fn token_and_team_jobs_that_stop_are_reported_as_failed() {
    let (pool, rt) = pool();
    rt.shutdown_background();
    let (open, _) = open_with(&[]);
    let run = |effect| {
        block_on(run_effect(
            pool.clone(),
            Some(open.clone()),
            || None,
            effect,
        ))
    };
    let set = Effect::SetToken {
        job: 1,
        value: Masked::new("lin_api_secret"),
    };
    let done = format!("{:?}", run(set));
    assert!(done.contains("the token job stopped"), "{done}");
    assert!(!done.contains("lin_api_secret"));
    let done = format!("{:?}", run(Effect::ClearToken { job: 2 }));
    assert!(done.contains("the token job stopped"), "{done}");
    let done = format!("{:?}", run(Effect::LoadTeams { seq: 3 }));
    assert!(done.contains("the teams job stopped"), "{done}");
}

#[test]
fn typing_in_the_token_box_sends_a_masked_edit() {
    let (mut v, _rt) = ready(&[]);
    let _ = v.update(Msg::Model(model::Msg::Query("Linear".into())));
    let sent = messages(&v, |ui| {
        ui.click("paste the token").unwrap();
        ui.typewrite("k");
    });
    assert!(
        sent.iter().any(|m| m.starts_with("Model(TokenEdit(")),
        "{sent:?}"
    );
    assert!(sent.iter().all(|m| !m.contains("\"k\"")), "{sent:?}");
}

#[test]
fn before_the_first_read_the_overlay_says_so() {
    let (pool, _rt) = pool();
    let v = SettingsView::new(pool, crate::testing::wiring());
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("Settings are not loaded.").is_ok());
    assert!(!v.settled());
    let (mut v, _rt) = ready(&[]);
    let _ = v.open();
    let ui_text = |v: &SettingsView| {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        ui.find("reading…").is_ok()
    };
    assert!(ui_text(&v), "a reload shows its status");
    assert!(!v.settled());
}

#[test]
fn the_three_sections_and_their_labels_are_shown() {
    let r = repo("/src/acme");
    let (mut v, _rt) = ready(std::slice::from_ref(&r));
    with_facts(&mut v, &[], &[(r.id, "trunk", true)]);
    assert!(v.settled());
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    for text in [
        "Settings",
        "General",
        "Repositories",
        "Git",
        "External editor command",
        "Theme",
        "Editor colours",
        "UI font size",
        "Mono font size",
        "Git binary path",
        "Branch name pattern",
        "acme",
        "/src/acme",
        "trunk",
        "MR",
        "graphite",
        "muted",
    ] {
        assert!(ui.find(text).is_ok(), "{text} is not on screen");
    }
    for gone in [
        "Default branch",
        "Commits and pushes to main",
        "Project group",
        "protected",
    ] {
        assert!(ui.find(gone).is_err(), "{gone} is still on screen");
    }
    assert!(ui.snapshot(&theme::Look::DEFAULT.iced_theme()).is_ok());
}

#[test]
fn no_registered_repository_is_said_plainly() {
    let (v, _rt) = ready(&[]);
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("No repositories registered.").is_ok());
    assert!(ui.find("Default branch").is_err());
}

#[test]
fn the_trailing_newline_policy_is_a_general_choice() {
    let (v, _rt) = ready(&[]);
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("Trailing newline").is_ok());
    let msgs = messages(&v, |ui| ui.click("ensure").map(|_| ()).unwrap());
    assert!(
        msgs[0].contains("TrailingNewline") && msgs[0].contains("\"ensure\""),
        "{msgs:?}"
    );
}

#[test]
fn pressing_a_choice_sends_an_edit() {
    let (v, _rt) = ready(&[]);
    let msgs = messages(&v, |ui| ui.click("black").map(|_| ()).unwrap());
    assert_eq!(msgs.len(), 1);
    assert!(
        msgs[0].contains("Set(") && msgs[0].contains("Theme") && msgs[0].contains("\"black\""),
        "{msgs:?}"
    );
}

#[test]
fn typing_in_a_field_sends_the_whole_text() {
    let (v, _rt) = ready(&[]);
    let msgs = messages(&v, |ui| {
        ui.click("13").unwrap();
        ui.typewrite("5");
    });
    let last = msgs.last().unwrap();
    assert!(
        last.contains("UiFontSize") && last.contains("\"135\""),
        "{msgs:?}"
    );
}

#[test]
fn enter_in_a_text_field_commits_it() {
    let (v, _rt) = ready(&[]);
    let msgs = messages(&v, |ui| {
        ui.click("13").unwrap();
        ui.tap_key(iced::keyboard::key::Named::Enter);
    });
    let last = msgs.last().unwrap();
    assert!(
        last.contains("Commit") && last.contains("UiFontSize"),
        "{msgs:?}"
    );
}

#[test]
fn the_search_box_sends_the_query() {
    let (v, _rt) = ready(&[]);
    let msgs = messages(&v, |ui| {
        ui.click("Search sections and labels").unwrap();
        ui.typewrite("git");
    });
    assert!(msgs.last().unwrap().contains("Query(\"git\")"), "{msgs:?}");
}

#[test]
fn the_bypass_switch_shows_its_value_and_sends_the_projects_edit() {
    let acme = repo("/src/acme");
    let (mut v, _rt) = ready(std::slice::from_ref(&acme));
    let _ = v.update(Msg::Model(model::Msg::Query("Agents".into())));
    let size = iced::Size::new(1024.0, 1600.0);
    let mut ui =
        iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(Look::DEFAULT));
    assert!(ui.find("Allow Bypass permissions").is_ok());
    ui.click("refused").unwrap();
    let msgs: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    let id = format!("{:?}", acme.id);
    assert!(
        msgs.iter()
            .any(|m| m.contains("AgentBypass") && m.contains(&id) && m.contains("\"true\"")),
        "{msgs:?}"
    );
}

#[test]
fn the_agents_section_has_an_avatar_row_with_auto_and_the_eight_animals() {
    let acme = repo("/src/acme");
    let (mut v, _rt) = ready(std::slice::from_ref(&acme));
    let _ = v.update(Msg::Model(model::Msg::Query("Agents".into())));
    let size = iced::Size::new(1024.0, 1600.0);
    let mut ui =
        iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(Look::DEFAULT));
    assert!(ui.find("Avatar").is_ok());
    for id in std::iter::once("avatar-auto".to_owned())
        .chain(avatar::NAMES.map(|n| format!("avatar-{n}")))
    {
        assert!(ui.find(iced::widget::Id::from(id.clone())).is_ok(), "{id}");
    }
    let auto = avatar::auto_pick("acme").name();
    assert!(
        ui.find(format!(
            "its tab, rows and header; auto is the {auto} (from the name)"
        ))
        .is_ok()
    );
    ui.click(iced::widget::Id::from("avatar-fox")).unwrap();
    ui.click(iced::widget::Id::from("avatar-auto")).unwrap();
    let msgs: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    let id = format!("{:?}", acme.id);
    assert!(
        msgs.iter()
            .any(|m| m.contains("SetAvatar") && m.contains(&id) && m.contains("Some(\"fox\")")),
        "{msgs:?}"
    );
    assert!(
        msgs.iter()
            .any(|m| m.contains("SetAvatar") && m.ends_with("None)")),
        "{msgs:?}"
    );
}

#[test]
fn an_avatar_is_stored_in_the_pool_then_the_overlay_reads_again_and_the_rail_is_told() {
    use crate::testing::drain;
    let acme = repo("/src/acme");
    let (mut v, _rt) = ready(std::slice::from_ref(&acme));
    let done = drain(v.update(Msg::SetAvatar(acme.id, Some("owl"))));
    assert!(
        matches!(done.as_slice(), [Msg::AvatarStored(Ok(()))]),
        "{done:?}"
    );
    let s = v.settings.clone().unwrap();
    assert_eq!(
        mono_core::settings::RepositorySettings::list(&s.0).unwrap()[0]
            .meta
            .glyph
            .as_deref(),
        Some("owl")
    );
    let after = drain(v.update(Msg::AvatarStored(Ok(()))));
    assert!(
        after.iter().any(|m| matches!(m, Msg::GroupsChanged)),
        "the rail reads the registry again: {after:?}"
    );
    assert!(drain(v.update(Msg::AvatarStored(Err("disk".into())))).is_empty());
    let (pool, _rt2) = self::pool();
    let mut none = SettingsView::new(pool, crate::testing::wiring());
    let failed = drain(none.update(Msg::SetAvatar(acme.id, None)));
    assert!(
        matches!(failed.as_slice(), [Msg::AvatarStored(Err(e))] if e == NOT_OPEN),
        "{failed:?}"
    );
}

#[test]
fn the_agents_section_has_the_projects_three_knobs_and_the_fixed_modes() {
    let acme = repo("/src/acme");
    let (mut v, _rt) = ready(std::slice::from_ref(&acme));
    let _ = v.update(Msg::Model(model::Msg::Query("Agents".into())));
    let size = iced::Size::new(1024.0, 1600.0);
    let mut ui =
        iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(Look::DEFAULT));
    for text in [
        "Project acme: what its sessions start with",
        "Agent model",
        "Agent permission mode",
        "Agent effort",
    ] {
        assert!(ui.find(text).is_ok(), "{text} is not on screen");
    }
    let Kind::Choice(modes) = Setting::AgentMode.kind() else {
        panic!("a fixed list");
    };
    for m in modes {
        assert!(ui.find(*m).is_ok(), "{m} is not a pill");
    }
    for gone in ["default", "harness default", "inherit"] {
        assert!(ui.find(gone).is_err(), "{gone} is offered");
    }
    let why = crate::views::session::choice::BYPASS_OFF;
    assert!(ui.find(why).is_ok());
    ui.click("bypassPermissions").unwrap();
    ui.click("auto").unwrap();
    let msgs: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    let id = format!("{:?}", acme.id);
    let set = |word: &str| {
        msgs.iter().any(|m| {
            m.contains("Set(") && m.contains("AgentMode") && m.contains(&id) && m.contains(word)
        })
    };
    assert!(!set("\"bypassPermissions\""), "{msgs:?}");
    assert!(set("\"auto\""), "{msgs:?}");
}

#[test]
fn an_allowed_project_offers_bypass_among_its_modes() {
    let acme = repo("/src/acme");
    let (mut v, _rt) = ready(std::slice::from_ref(&acme));
    let allow = Target::repo(acme.id, Setting::AgentBypass);
    let _ = v.update(Msg::Model(model::Msg::Edit(allow, "true".into())));
    let _ = v.update(Msg::Model(model::Msg::Query("Agents".into())));
    let size = iced::Size::new(1024.0, 1600.0);
    let el = v.view(Look::DEFAULT);
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
    ui.click("bypassPermissions").unwrap();
    let msgs: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(
        msgs.iter()
            .any(|m| m.contains("AgentMode") && m.contains("\"bypassPermissions\"")),
        "{msgs:?}"
    );
}

#[test]
fn suggestions_are_what_the_harness_reported_and_a_pill_sets_the_field() {
    let help = include_str!("../../../../../tests/fixtures/claude/help.txt");
    let h = mono_agents::harness::models::parse_help(help).unwrap();
    let seen = ["claude-haiku-5-5".to_owned(), "opus".to_owned()];
    assert_eq!(
        suggestions(Setting::AgentModel, Some(&h), &seen),
        ["fable", "opus", "sonnet", "claude-haiku-5-5"]
    );
    assert_eq!(
        suggestions(Setting::AgentEffort, Some(&h), &seen),
        ["low", "medium", "high", "xhigh", "max"]
    );
    assert_eq!(
        suggestions(Setting::AgentModel, None, &seen),
        seen,
        "without --help, only what init lines said"
    );
    assert!(suggestions(Setting::AgentEffort, None, &seen).is_empty());
    let t = Target::repo(RepoId::new(), Setting::AgentEffort);
    let field = Field {
        text: "high".into(),
        inherited: None,
        error: None,
        pending: false,
    };
    let el = suggested_control(Look::DEFAULT, &t, &field, h.efforts);
    let mut ui = crate::testing::simulator(el);
    ui.click("max").unwrap();
    let msgs: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(
        msgs.iter()
            .any(|m| m.contains("Set(") && m.contains("\"max\"")),
        "{msgs:?}"
    );
    let bare = suggested_control(Look::DEFAULT, &t, &field, Vec::new());
    assert!(crate::testing::simulator(bare).find("max").is_err());
}

#[test]
fn a_nav_row_shows_its_section_alone_and_again_shows_them_all() {
    let (mut v, _rt) = ready(&[]);
    let row = crate::testing::simulator(v.view(Look::DEFAULT))
        .find("Agents")
        .unwrap()
        .bounds();
    let msgs = messages(&v, |ui| ui.click("Agents").map(|_| ()).unwrap());
    assert_eq!(msgs, ["Model(Query(\"Agents\"))"]);
    let _ = v.update(Msg::Model(model::Msg::Query("Agents".into())));
    assert!(
        v.model
            .sections()
            .iter()
            .all(|s| s.section == Section::Agents)
    );
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    let label = ui.find("Claude profiles").unwrap().bounds();
    assert!(row.x + row.width < label.x, "{row:?} {label:?}");
    drop(ui);
    let msgs = messages(&v, |ui| {
        ui.point_at(row.center());
        let _ = ui.simulate(iced_test::simulator::click());
    });
    assert_eq!(msgs, ["Model(Query(\"\"))"], "the selected row lets go");
}

#[test]
fn a_search_narrows_the_sections_on_screen() {
    let (mut v, _rt) = ready(&[]);
    let _ = v.update(Msg::Model(model::Msg::Query("theme".into())));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("Theme").is_ok());
    assert!(ui.find("Branch name pattern").is_err());
    assert!(v.model.sections().iter().all(|s| s.section != Section::Git));
    let (git, theme_label) = (
        ui.find("Git").unwrap().bounds(),
        ui.find("Theme").unwrap().bounds(),
    );
    assert!(git.x + git.width < theme_label.x, "{git:?} in the nav");
    drop(ui);
    let _ = v.update(Msg::Model(model::Msg::Query("zzz".into())));
    assert!(
        crate::testing::simulator(v.view(Look::DEFAULT))
            .find("No section or label matches.")
            .is_ok()
    );
}

#[test]
fn the_agents_section_reads_and_edits_session_variables_in_the_pool() {
    use crate::testing::drain;
    let (a, b) = (repo("/src/acme"), repo("/src/beta"));
    let (pool, _rt) = pool();
    let mut v = SettingsView::new(pool, crate::testing::wiring());
    let _ = v.open();
    let _ = v.update(Msg::Fetched {
        job: 1,
        result: Ok(open_with(&[a, b.clone()])),
    });
    let first = v.env.repo();
    let picked = v.update(Msg::Model(model::Msg::SelectRepo(b.id)));
    assert_eq!(v.env.repo(), Some(b.id), "a new project is read: {first:?}");
    for m in drain(picked) {
        let _ = v.update(m);
    }
    let _ = v.update(Msg::Env(env::Msg::Name("RUST_LOG".into())));
    let _ = v.update(Msg::Env(env::Msg::Source(false)));
    let _ = v.update(Msg::Env(env::Msg::Value(Masked::new("hunter22"))));
    let _ = v.update(Msg::Env(env::Msg::Where(env::Where::Any)));
    let added = v.update(Msg::Env(env::Msg::Add));
    for m in drain(added) {
        let _ = v.update(m);
    }
    assert_eq!(v.env.rows()[0].1.name, "RUST_LOG");
    let _ = v.update(Msg::Model(model::Msg::Query("Agents".into())));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("Environment").is_ok() && ui.find("any branch").is_ok());
    assert!(ui.find("hunter22").is_ok(), "a public value is shown");
    drop(ui);
    let scrolled = Port {
        offset: 0.0,
        height: 10.0,
        width: 10.0,
        content: 10.0,
    };
    assert!(drain(v.update(Msg::Env(env::Msg::Scrolled(scrolled)))).is_empty());
}

#[test]
fn a_repo_row_selects_and_its_fields_follow() {
    let (a, b) = (repo("/src/acme"), repo("/src/beta"));
    let (mut v, _rt) = ready(&[a, b.clone()]);
    let _ = v.update(Msg::Model(model::Msg::Query("Repositories".into())));
    let msgs = messages(&v, |ui| ui.click("beta").map(|_| ()).unwrap());
    assert!(msgs[0].contains("SelectRepo"), "{msgs:?}");
    let _ = v.update(Msg::Model(model::Msg::SelectRepo(b.id)));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(
        ui.find("Project beta: git").is_ok(),
        "the picked project's own block"
    );
    assert!(ui.find("Project acme: git").is_err());
}

#[test]
fn the_linter_table_edits_one_cell_of_one_project() {
    let (a, b) = (repo("/src/acme"), repo("/src/beta"));
    let (mut v, _rt) = ready(&[a.clone(), b]);
    let _ = v.update(Msg::Model(model::Msg::Query("Repositories".into())));
    {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find(LINTERS_HEAD).is_err(), "nothing before the read");
    }
    with_facts(&mut v, &[Tool::Tflint], &[(a.id, "main", false)]);
    let msgs = messages(&v, |ui| {
        assert!(ui.find("Commits and pushes to main").is_err());
        assert!(ui.find("Project acme: linters").is_err());
        assert!(ui.find(LINTERS_HEAD).is_ok());
        assert!(ui.find("tflint").is_ok());
        assert!(ui.find("ansible-lint").is_err(), "not installed");
        ui.click(iced::widget::Id::from(format!("lint-{}-tflint", a.id.0)))
            .unwrap();
    });
    let want = format!("Repo({:?})", a.id);
    assert!(
        msgs[0].contains("LintTflint") && msgs[0].contains(&want) && msgs[0].contains("\"false\""),
        "{msgs:?}"
    );
}

#[test]
fn a_repository_has_no_editable_branch_mode_or_group_only_the_read_values() {
    let r = repo("/src/acme");
    let (mut v, _rt) = ready(std::slice::from_ref(&r));
    let _ = v.update(Msg::Model(model::Msg::Query("Repositories".into())));
    with_facts(&mut v, &[], &[(r.id, "trunk", true)]);
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("trunk").is_ok() && ui.find("MR").is_ok());
    for gone in ["Default branch", "Allow direct commits", "Project group"] {
        assert!(ui.find(gone).is_err(), "{gone}");
    }
}

#[test]
fn a_card_is_shown_and_dismissed() {
    let (mut v, _rt) = ready(&[]);
    let _ = v.update(Msg::Model(model::Msg::TokenEdit(Masked::new("tok"))));
    let _ = v.update(Msg::Model(model::Msg::TokenSet));
    let _ = v.update(Msg::Model(model::Msg::TokenDone {
        job: 2,
        result: Err("disk full".into()),
    }));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("Could not save the token").is_ok());
    assert!(
        ui.snapshot(&crate::theme::Look::DEFAULT.iced_theme())
            .is_ok()
    );
    ui.click("Dismiss").unwrap();
    let msgs: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(msgs[0].contains("DismissCard"));
    let _ = v.update(Msg::Model(model::Msg::DismissCard));
    assert!(
        crate::testing::simulator(v.view(Look::DEFAULT))
            .find("Dismiss")
            .is_err()
    );
}

#[test]
fn an_invalid_value_shows_its_reason_instead_of_the_hint() {
    let (mut v, _rt) = ready(&[]);
    let t = model::Target::global(Setting::UiFontSize);
    let _ = v.update(Msg::Model(model::Msg::Edit(t, "99".into())));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("between 8 and 32").is_ok());
}

#[test]
fn a_failed_fetch_leaves_the_card() {
    let (pool, _rt) = pool();
    let mut v = SettingsView::new(pool, crate::testing::wiring());
    let _ = v.open();
    let _ = v.update(Msg::Fetched {
        job: 1,
        result: Err("no data directory".into()),
    });
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("Cannot read settings").is_ok());
    assert!(ui.find("no data directory").is_ok());
    assert!(!v.settled());
}

#[test]
fn a_load_opens_the_database_and_later_jobs_reuse_it() {
    let (pool, _rt) = pool();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("x/mono.db");
    let path = db.clone();
    let msg = block_on(run_effect(
        pool.clone(),
        None,
        move || Some(path),
        Effect::Load { job: 4 },
    ));
    let Msg::Fetched {
        job: 4,
        result: Ok((open, _)),
    } = msg
    else {
        panic!("{msg:?}")
    };
    assert!(db.exists());
    let msg = block_on(run_effect(
        pool,
        Some(open),
        || None,
        Effect::Save {
            job: 5,
            writes: vec![],
        },
    ));
    assert!(
        matches!(msg, Msg::Model(model::Msg::Saved { job: 5, .. })),
        "{msg:?}"
    );
}

#[test]
fn jobs_without_an_open_database_report_it() {
    let (pool, _rt) = pool();
    let t = model::Target::global(Setting::Theme);
    let write = model::Planned {
        write: model::Write::Set(Setting::Theme.parse("black").unwrap()),
        target: t,
        sent: "black".into(),
    };
    let run = |effect| block_on(run_effect(pool.clone(), None, || None, effect));
    let Msg::Model(model::Msg::Saved { results, .. }) = run(Effect::Save {
        job: 1,
        writes: vec![write],
    }) else {
        panic!("not a save result")
    };
    assert_eq!(results, vec![Err(NOT_OPEN.to_string())]);
    let Msg::Fetched { result, .. } = run(Effect::Load { job: 4 }) else {
        panic!("not a fetch result")
    };
    assert!(result.unwrap_err().contains("no data directory"));
}

#[test]
fn an_edit_shows_at_once_and_is_pending() {
    let (mut v, _rt) = ready(&[]);
    let t = model::Target::global(Setting::Theme);
    let _ = v.update(Msg::Model(model::Msg::Edit(t.clone(), "black".into())));
    assert_eq!(v.model.field(&t).text, "black");
    assert!(v.model.field(&t).pending);
}

#[test]
fn writing_a_repo_policy_becomes_a_message_and_the_stream_ends_with_the_settings() {
    use iced::futures::StreamExt;
    use mono_core::settings::RepositorySettings;
    let r = repo("/src/acme");
    let (open, _) = open_with(std::slice::from_ref(&r));
    let mut stream = Box::pin(changes(
        open.0.watch_setting(Setting::DefaultBranch),
        Msg::PolicyChanged,
    ));
    RepositorySettings::set_default_branch(&open.0, r.id, "trunk").unwrap();
    assert!(matches!(block_on(stream.next()), Some(Msg::PolicyChanged)));
    let mut refresh = Box::pin(changes(
        open.0.watch_setting(Setting::ForgeRefreshSecs),
        Msg::RefreshChanged,
    ));
    let secs = Setting::ForgeRefreshSecs.parse("30").unwrap();
    open.0
        .write(
            &mono_core::settings::Scope::Global,
            Setting::ForgeRefreshSecs,
            &secs,
        )
        .unwrap();
    assert!(matches!(
        block_on(refresh.next()),
        Some(Msg::RefreshChanged)
    ));
    assert!(super::watch::REFRESH_SETTINGS.contains(&Setting::GitBinary));
    drop(open);
    assert!(block_on(stream.next()).is_none());
}

#[test]
fn a_lint_write_streams_its_scope_for_each_tool() {
    use iced::futures::StreamExt;
    use iced::futures::executor::block_on;
    let r = repo("/src/acme");
    let (open, _) = open_with(std::slice::from_ref(&r));
    for tool in Tool::ALL {
        let mut stream = Box::pin(lint_changes(open.0.watch_setting(tool.setting())));
        let off = tool.setting().parse("false").unwrap();
        let repo_scope = Scope::Repo(r.id);
        open.0.write(&repo_scope, tool.setting(), &off).unwrap();
        let Some(Msg::LintChanged(scope)) = block_on(stream.next()) else {
            panic!("{tool:?}: no message");
        };
        assert_eq!(scope, repo_scope);
        open.0.clear(&repo_scope, tool.setting()).unwrap();
        let Some(Msg::LintChanged(scope)) = block_on(stream.next()) else {
            panic!("{tool:?}: no message after clear");
        };
        assert_eq!(scope, Scope::Repo(r.id), "inherit is a change too");
        let on = tool.setting().parse("true").unwrap();
        open.0.write(&Scope::Global, tool.setting(), &on).unwrap();
        let Some(Msg::LintChanged(scope)) = block_on(stream.next()) else {
            panic!("{tool:?}: no global message");
        };
        assert_eq!(scope, Scope::Global);
    }
}

#[test]
fn an_agent_knob_write_streams_its_project_scope() {
    use iced::futures::StreamExt;
    use iced::futures::executor::block_on;
    use mono_core::settings::AgentSettings;
    let r = repo("/src/acme");
    let (open, _) = open_with(std::slice::from_ref(&r));
    let knobs = [
        Setting::AgentModel,
        Setting::AgentMode,
        Setting::AgentEffort,
    ];
    let mut streams = knobs.map(|s| Box::pin(scoped(open.0.watch_setting(s), Msg::AgentsChanged)));
    AgentSettings::choose_model(&open.0, r.id, Some("opus")).unwrap();
    AgentSettings::choose_mode(&open.0, r.id, Some("plan")).unwrap();
    AgentSettings::choose_effort(&open.0, r.id, Some("high")).unwrap();
    for (s, stream) in knobs.iter().zip(&mut streams) {
        let Some(Msg::AgentsChanged(scope)) = block_on(stream.next()) else {
            panic!("{s:?}: no message");
        };
        assert_eq!(scope, Scope::Repo(r.id), "{s:?}");
    }
    drop(open);
    assert!(
        block_on(streams[0].next()).is_none(),
        "ends with the settings"
    );
}

#[test]
fn general_holds_no_linters_and_the_table_shows_only_the_found_ones() {
    let (mut v, _rt) = ready(&[repo("/src/acme")]);
    with_facts(&mut v, &[Tool::Tflint, Tool::AnsibleLint], &[]);
    let _ = v.update(Msg::Model(model::Msg::Query("General".into())));
    {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find(LINTERS_HEAD).is_err());
        for tool in Tool::ALL {
            let label = tool.setting().label();
            assert!(ui.find(label).is_err(), "{label}");
        }
    }
    let _ = v.update(Msg::Model(model::Msg::Query("Repositories".into())));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    for tool in [Tool::Tflint, Tool::AnsibleLint] {
        assert!(ui.find(tool.binary()).is_ok(), "{tool:?}");
    }
    for tool in [Tool::GolangciLint, Tool::Govulncheck] {
        assert!(ui.find(tool.binary()).is_err(), "{tool:?} has no binary");
    }
    assert!(ui.find("inherit").is_err());
    drop(ui);
    assert!(v.settled(), "the overlay leaves the routing to the app");
}

#[test]
fn the_first_fetch_starts_watching_and_a_policy_message_is_inert_here() {
    let (pool, _rt) = pool();
    let mut v = SettingsView::new(pool, crate::testing::wiring());
    let _ = v.open();
    let _ = v.update(Msg::Fetched {
        job: 1,
        result: Ok(open_with(&[])),
    });
    let _ = v.update(Msg::PolicyChanged);
    let _ = v.update(Msg::GroupsChanged);
    let _ = v.update(Msg::RefreshChanged);
    assert!(v.settled());
}

#[test]
fn the_notifications_section_shows_the_defaults_and_the_selected_projects_overrides() {
    let r = repo("/src/acme");
    let (mut v, _rt) = ready(std::slice::from_ref(&r));
    let _ = v.update(Msg::Model(model::Msg::ShowNotifications(r.id)));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    for text in [
        "Notifications",
        "Agent finished",
        "Agent needs input",
        "CI failed",
        "Project acme",
    ] {
        assert!(ui.find(text).is_ok(), "{text}");
    }
    assert!(ui.find("Default branch").is_err(), "only that section");
    assert!(
        ui.find("on").is_ok() && ui.find("inherit").is_err(),
        "U1: the project's own value, no inherit"
    );
    assert!(ui.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
}

#[test]
fn a_project_flag_shows_the_projects_value_and_sets_it() {
    let r = repo("/src/acme");
    let (mut v, _rt) = ready(std::slice::from_ref(&r));
    let _ = v.update(Msg::Model(model::Msg::ShowNotifications(r.id)));
    let target = Target::repo(r.id, Setting::NotifyAgentDone);
    let _ = v.update(Msg::Model(model::Msg::Set(target, "false".into())));
    let sent = messages(&v, |ui| {
        ui.click("off").unwrap();
    });
    assert!(
        sent.iter().any(|m| m.contains("Set(")
            && m.contains("NotifyAgentDone")
            && m.contains("Repo(")
            && m.contains("\"true\"")),
        "{sent:?}"
    );
}

#[test]
fn on_linux_the_glass_row_says_it_is_unstable() {
    let (mut v, _rt) = ready(&[]);
    let _ = v.update(Msg::Model(model::Msg::Query("Glass".into())));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    let shown = |ui: &mut iced_test::Simulator<'_, Msg>, t: &str| ui.find(t).is_ok();
    if !crate::glass::PLATFORM {
        return;
    }
    assert!(shown(&mut ui, "Glass"));
    let linux = cfg!(target_os = "linux");
    assert_eq!(shown(&mut ui, crate::glass::UNSTABLE_TAG), linux);
    assert_eq!(shown(&mut ui, crate::glass::UNSTABLE_HINT), linux);
    assert_eq!(
        shown(&mut ui, Setting::Glass.hint()),
        !linux,
        "one hint line, the warning replaces it on Linux"
    );
}

#[test]
fn on_macos_and_linux_the_glass_row_says_it_applies_at_next_start() {
    let (mut v, _rt) = ready(&[]);
    let _ = v.update(Msg::Model(model::Msg::Query("Glass".into())));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    if !crate::glass::PLATFORM {
        return;
    }
    let note = if crate::glass::UNSTABLE {
        crate::glass::UNSTABLE_HINT
    } else {
        Setting::Glass.hint()
    };
    assert!(ui.find(note).is_ok(), "{note}");
    assert!(
        note.to_lowercase().starts_with("applies at next start"),
        "{note}"
    );
}

#[test]
fn without_registered_projects_the_notifications_section_says_so() {
    let (mut v, _rt) = ready(&[]);
    let _ = v.update(Msg::Model(model::Msg::Query("Notifications".into())));
    assert!(
        crate::testing::simulator(v.view(Look::DEFAULT))
            .find("No repositories registered.")
            .is_ok()
    );
}

#[test]
fn a_profile_with_sessions_asks_before_it_goes() {
    let target = Target::global(Setting::AgentProfiles);
    let field = Field {
        text: "Work = /srv/w\nSpare = /srv/s".into(),
        inherited: None,
        error: None,
        pending: false,
    };
    let count = |n: &str| if n == "Work" { 27 } else { 0 };
    let press = |armed: Option<&str>| {
        let guard = Guard {
            armed,
            count: &count,
        };
        let el = profiles_rows(Look::DEFAULT, &target, &field, &|_| None, Some(&guard));
        crate::testing::simulator(el)
    };
    let trash = crate::testing::ph(Ui::Trash);
    let mut ui = press(None);
    ui.click(trash.as_str()).unwrap();
    let msgs: Vec<Msg> = ui.into_messages().collect();
    assert!(
        matches!(msgs.as_slice(), [Msg::Model(model::Msg::ArmRemove(Some(n)))] if n == "Work"),
        "{msgs:?}"
    );
    let ask = remove_question("Work", 27);
    assert_eq!(
        ask,
        "Delete Work? Its 27 sessions stay in history, read-only."
    );
    let mut ui = press(Some("Work"));
    assert!(ui.find(ask.as_str()).is_ok());
    ui.click("Delete").unwrap();
    let msgs: Vec<Msg> = ui.into_messages().collect();
    assert!(
        matches!(msgs.as_slice(), [Msg::Model(model::Msg::Set(_, rest))] if rest == "Spare = /srv/s"),
        "{msgs:?}"
    );
}

#[test]
fn system_notifications_say_when_macos_refuses_them() {
    use crate::notify::Permission;
    let (mut v, _rt) = ready(&[]);
    let target = Target::global(Setting::Banners);
    let field = |text: &str| Field {
        text: text.into(),
        inherited: None,
        error: None,
        pending: false,
    };
    let shown = |v: &SettingsView, text: &str| {
        let mut ui =
            crate::testing::simulator(v.banners_control(Look::DEFAULT, &target, &field(text)));
        ui.find(ALERT_DENIED).is_ok()
    };
    assert!(!shown(&v, "true"), "not asked yet");
    v.set_alert_permission(Permission::Denied);
    assert!(!shown(&v, "false"), "off: nothing to ask for");
    assert!(shown(&v, "true"));
    let mut ui =
        crate::testing::simulator(v.banners_control(Look::DEFAULT, &target, &field("true")));
    ui.click(ALERT_OPEN).unwrap();
    assert!(
        ui.into_messages()
            .any(|m| matches!(m, Msg::OpenAlertSettings)),
        "the button opens System Settings"
    );
    v.set_alert_permission(Permission::Granted);
    assert!(!shown(&v, "true"));
    v.set_alert_permission(Permission::Unsupported);
    let mut ui =
        crate::testing::simulator(v.banners_control(Look::DEFAULT, &target, &field("true")));
    assert!(ui.find(ALERT_UNSUPPORTED).is_ok());
}

#[test]
fn a_profiles_commit_identity_is_typed_under_its_folder() {
    let target = Target::global(Setting::AgentProfiles);
    let field = Field {
        text: "Work = /srv/w".into(),
        inherited: None,
        error: None,
        pending: false,
    };
    let el = profiles_rows(Look::DEFAULT, &target, &field, &|_| None, None);
    let mut ui = crate::testing::simulator(el);
    ui.click(PROFILE_GIT_HINT).unwrap();
    let _ = ui.typewrite("A <a@x.io>");
    let last = ui.into_messages().filter_map(|m| match m {
        Msg::Model(model::Msg::Edit(_, text)) => Some(text),
        _ => None,
    });
    assert_eq!(last.last().as_deref(), Some("Work = /srv/w | A <a@x.io>"));
}

#[test]
fn a_profile_row_typed_but_not_stored_says_so() {
    let (mut v, _rt) = ready(&[]);
    let target = Target::global(Setting::AgentProfiles);
    let _ = v.update(Msg::Model(model::Msg::Query("Claude profiles".into())));
    let text = "work = /srv/acme/cfg";
    let _ = v.update(Msg::Model(model::Msg::Edit(target, text.into())));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find(PROFILE_UNSAVED).is_ok());
}

#[test]
fn claude_profiles_have_a_name_and_a_path_field_and_remove() {
    let row = |n: &str, d: &str, g: &str| ProfileRow {
        name: n.into(),
        dir: d.into(),
        git: g.into(),
    };
    assert_eq!(row("work", " /cfg ", "").line(), "work = /cfg");
    assert_eq!(row("bare", "", "").line(), "bare");
    assert_eq!(
        row("me", "/cfg", " Me <me@x.io> ").line(),
        "me = /cfg | Me <me@x.io>"
    );
    assert_eq!(ProfileRow::parse("work = /cfg"), row("work", "/cfg", ""));
    assert_eq!(ProfileRow::parse("bare"), row("bare", "", ""));
    assert_eq!(
        ProfileRow::parse("me = /cfg | Me <me@x.io>"),
        row("me", "/cfg", "Me <me@x.io>")
    );
    let (mut v, _rt) = ready(&[]);
    let target = Target::global(Setting::AgentProfiles);
    let text = "work = /srv/acme/cfg\nbare";
    let _ = v.update(Msg::Model(model::Msg::Edit(target, text.into())));
    let _ = v.update(Msg::Model(model::Msg::Query("Claude profiles".into())));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    for label in [
        "Claude profiles",
        "work",
        "/srv/acme/cfg",
        "bare",
        "add a profile",
    ] {
        assert!(ui.find(label).is_ok(), "{label}");
    }
    ui.click("/srv/acme/cfg").unwrap();
    ui.tap_key(iced::keyboard::key::Named::End);
    ui.typewrite("2");
    let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(
        sent.iter()
            .any(|m| m.contains("work = /srv/acme/") && m.contains('2') && m.contains("\\nbare")),
        "{sent:?}"
    );
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    ui.click("add a profile").unwrap();
    ui.typewrite("n");
    let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(
        sent.iter().any(|m| m.contains("\\nn")),
        "a new name is a new line: {sent:?}"
    );
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    ui.click(Ui::Trash.glyph().to_string().as_str()).unwrap();
    let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(
        sent.iter()
            .any(|m| m.contains("Set(") && m.contains("\"bare\"")),
        "{sent:?}"
    );
}

#[test]
fn the_more_editors_setting_is_a_list_with_a_row_per_command_and_one_to_add() {
    let (mut v, _rt) = ready(&[]);
    let target = Target::global(Setting::MoreEditors);
    let _ = v.update(Msg::Model(model::Msg::Edit(target, "zed\nkate -b".into())));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("zed").is_ok() && ui.find("kate -b").is_ok());
    assert!(ui.find("add a command").is_ok(), "the empty row to add one");
    ui.click("zed").unwrap();
    ui.typewrite("2");
    let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(
        sent.iter().any(|m| m.contains("Edit(")
            && m.contains("MoreEditors")
            && m.contains("zed2\\nkate -b")),
        "{sent:?}"
    );
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    ui.click("add a command").unwrap();
    ui.typewrite("x");
    ui.tap_key(iced::keyboard::key::Named::Enter);
    let sent: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    assert!(
        sent.iter().any(|m| m.contains("zed\\nkate -b\\nx")),
        "{sent:?}"
    );
    assert!(sent.iter().any(|m| m.contains("Commit(")), "{sent:?}");
}

fn sees(v: &SettingsView, texts: &[&str]) {
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    for t in texts {
        assert!(ui.find(*t).is_ok(), "missing {t}");
    }
}

fn lacks(v: &SettingsView, texts: &[&str]) {
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    for t in texts {
        assert!(ui.find(*t).is_err(), "unexpected {t}");
    }
}

#[test]
fn linear_shows_one_token_row_and_a_collapsed_advanced_group() {
    let (mut v, _rt) = ready(&[]);
    let _ = v.update(Msg::Model(model::Msg::Query("Linear".into())));
    let (closed, open) = (ph(Ui::CaretRight), ph(Ui::CaretDown));
    sees(
        &v,
        &["Linear API token", "Set", "Clear", "Advanced", &closed],
    );
    lacks(&v, &[&open]);
    lacks(
        &v,
        &[
            "Linear endpoint",
            "Linear key file",
            "Linear team key",
            "Week target (hours)",
            "Default labels for new issues",
        ],
    );
    let sent = messages(&v, |ui| {
        ui.click("Advanced").unwrap();
    });
    assert_eq!(sent, ["Model(ToggleAdvanced)"]);
    let _ = v.update(Msg::Model(model::Msg::ToggleAdvanced));
    sees(
        &v,
        &["Advanced", &open, "Linear endpoint", "Linear key file"],
    );
    lacks(&v, &[&closed]);
}

#[test]
fn the_token_box_is_masked_and_set_waits_for_text() {
    let (mut v, _rt) = ready(&[]);
    let _ = v.update(Msg::Model(model::Msg::Query("Linear".into())));
    let sent = messages(&v, |ui| {
        let _ = ui.click("Set");
    });
    assert!(sent.is_empty(), "nothing typed, nothing to set: {sent:?}");
    let _ = v.update(Msg::Model(model::Msg::TokenEdit(Masked::new(
        "lin_api_secret",
    ))));
    let sent = messages(&v, |ui| {
        ui.click("Set").unwrap();
    });
    assert_eq!(sent, ["Model(TokenSet)"]);
    assert!(
        sent.iter().all(|m| !m.contains("lin_api_secret")),
        "the message does not print the token"
    );
    lacks(&v, &["lin_api_secret"]);
}

#[test]
fn clear_needs_a_stored_token() {
    let (mut v, _rt) = ready(&[]);
    let _ = v.update(Msg::Model(model::Msg::Query("Linear".into())));
    let sent = messages(&v, |ui| {
        let _ = ui.click("Clear");
    });
    assert!(sent.is_empty(), "{sent:?}");
    let s = Settings::new(Store::open_in_memory().unwrap());
    s.set_secret(Setting::LinearToken, "tok").unwrap();
    let o = s.overview().unwrap();
    let (pool, _rt) = pool();
    let mut v = SettingsView::new(pool, crate::testing::wiring());
    let _ = v.open();
    let _ = v.update(Msg::Fetched {
        job: 1,
        result: Ok((SettingsRef(Arc::new(s)), o)),
    });
    let _ = v.update(Msg::Model(model::Msg::Query("Linear".into())));
    let sent = messages(&v, |ui| {
        ui.click("Clear").unwrap();
    });
    assert_eq!(sent, ["Model(TokenClear)"]);
    lacks(&v, &["tok"]);
}

#[test]
fn the_team_choice_shows_with_several_teams_and_picks_by_key() {
    let (mut v, _rt) = ready(&[]);
    let _ = v.update(Msg::Model(model::Msg::Query("Linear".into())));
    let seq = 1;
    assert!(
        v.model.update(model::Msg::RefreshTeams).is_empty(),
        "the open already asked"
    );
    lacks(&v, &["Linear team key"]);
    let teams = ["ENG", "OPS"]
        .into_iter()
        .map(|k| model::TeamChoice {
            key: k.into(),
            name: k.into(),
        })
        .collect();
    let _ = v.update(Msg::Model(model::Msg::Teams {
        seq,
        result: Ok(teams),
    }));
    sees(&v, &["Linear team key", "first", "ENG", "OPS"]);
    let sent = messages(&v, |ui| {
        ui.click("OPS").unwrap();
    });
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].contains("Set(") && sent[0].contains("OPS"),
        "{sent:?}"
    );
}

#[test]
fn the_teams_effect_over_an_open_store_without_a_key_answers_with_an_error() {
    let (pool, _rt) = pool();
    let (open, _) = open_with(&[]);
    let done = block_on(run_effect(
        pool,
        Some(open),
        || None,
        Effect::LoadTeams { seq: 5 },
    ));
    assert!(matches!(
        done,
        Msg::Model(model::Msg::Teams {
            seq: 5,
            result: Err(_)
        })
    ));
}

#[test]
fn the_token_effects_run_in_the_pool_and_answer_with_the_model_message() {
    let (pool, _rt) = pool();
    let (open, _) = open_with(&[]);
    let done = block_on(run_effect(
        pool.clone(),
        Some(open.clone()),
        || None,
        Effect::SetToken {
            job: 4,
            value: Masked::new("lin_api_secret"),
        },
    ));
    assert!(matches!(
        done,
        Msg::Model(model::Msg::TokenDone {
            job: 4,
            result: Ok(true)
        })
    ));
    assert_eq!(
        open.0.secret(Setting::LinearToken).unwrap().as_deref(),
        Some("lin_api_secret")
    );
    let done = block_on(run_effect(
        pool.clone(),
        Some(open),
        || None,
        Effect::ClearToken { job: 5 },
    ));
    assert!(matches!(
        done,
        Msg::Model(model::Msg::TokenDone {
            job: 5,
            result: Ok(false)
        })
    ));
    let done = block_on(run_effect(
        pool,
        None,
        || None,
        Effect::LoadTeams { seq: 3 },
    ));
    assert!(matches!(
        done,
        Msg::Model(model::Msg::Teams {
            seq: 3,
            result: Err(_)
        })
    ));
}

#[test]
fn not_set_empties_the_projects_mode_and_its_chip_falls_back() {
    use crate::views::session::choice::{self, Choice, Knob, Source};
    use iced_test::selector::{Candidate, Target as Hit};
    use mono_core::settings::AgentSettings;
    let acme = repo("/src/acme");
    let (open, _) = open_with(std::slice::from_ref(&acme));
    AgentSettings::choose_mode(&open.0, acme.id, Some("plan")).unwrap();
    let overview = open.0.overview().unwrap();
    let (pool, _rt) = pool();
    let mut v = SettingsView::new(pool, crate::testing::wiring());
    let _ = v.open();
    let result = Ok((open.clone(), overview));
    let _ = v.update(Msg::Fetched { job: 1, result });
    let _ = v.update(Msg::Model(model::Msg::Query("Agents".into())));
    let size = iced::Size::new(1024.0, 1600.0);
    let mut ui =
        iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(Look::DEFAULT));
    assert!(ui.find("default").is_err(), "never that word");
    let pill = |c: Candidate<'_>| match c {
        Candidate::Text { content, .. } if content == NOT_SET => Some(Hit::from(c)),
        _ => None,
    };
    ui.click(pill).unwrap();
    let sent: Vec<Msg> = ui.into_messages().collect();
    let said = format!("{sent:?}");
    assert!(
        said.contains("AgentMode") && said.contains("\"\""),
        "{said}"
    );
    for m in sent {
        for done in crate::testing::drain(v.update(m)) {
            let _ = v.update(done);
        }
    }
    let chosen = AgentSettings::chosen(&open.0, acme.id).unwrap();
    assert_eq!(chosen.mode, None, "nothing saved");
    let project = Choice {
        mode: chosen.mode.clone(),
        ..Choice::default()
    };
    let none = Choice::default();
    let chip = choice::shown(Knob::Mode, &none, &none, &project);
    assert_eq!(
        (chip.text.as_str(), chip.source),
        ("Auto", Source::Fallback),
        "the launch's fallback"
    );
    assert!(chosen.is_unset(Setting::AgentMode), "the fill refuses it");
    let (disk, _rt2) = from_disk(&open);
    assert_eq!(own_row(&open, Setting::AgentMode), Some(String::new()));
    let mode = Target::repo(acme.id, Setting::AgentMode);
    assert_eq!(disk.model.field(&mode).text, "");
    let on: Vec<String> = choice_pills(&mode, &disk.model.field(&mode), &[])
        .into_iter()
        .filter_map(|(label, on, _)| on.then_some(label))
        .collect();
    assert_eq!(on, [NOT_SET], "reads back not set");
}

#[test]
fn an_emptied_model_field_is_not_set_and_shows_so() {
    use mono_core::settings::AgentSettings;
    let acme = repo("/src/acme");
    let (open, _) = open_with(std::slice::from_ref(&acme));
    let name = Target::repo(acme.id, Setting::AgentModel);
    let effort = Target::repo(acme.id, Setting::AgentEffort);
    AgentSettings::choose_model(&open.0, acme.id, Some("opus")).unwrap();
    let (pool, _rt) = pool();
    let mut v = SettingsView::new(pool, crate::testing::wiring());
    let _ = v.open();
    let result = Ok((open.clone(), open.0.overview().unwrap()));
    let _ = v.update(Msg::Fetched { job: 1, result });
    assert_eq!(placeholder(&effort, &v.model.field(&effort)), NOT_SET);
    assert_eq!(placeholder(&name, &v.model.field(&name)), NOT_SET);
    let _ = v.update(Msg::Model(model::Msg::Edit(name.clone(), String::new())));
    for done in crate::testing::drain(v.update(Msg::Model(model::Msg::Commit(name.clone())))) {
        let _ = v.update(done);
    }
    let chosen = AgentSettings::chosen(&open.0, acme.id).unwrap();
    assert_eq!(chosen.model, None, "emptied");
    assert!(chosen.is_unset(Setting::AgentModel), "the engineer's act");
    assert!(!chosen.is_unset(Setting::AgentEffort), "never saved");
    let (disk, _rt2) = from_disk(&open);
    assert_eq!(own_row(&open, Setting::AgentModel), Some(String::new()));
    assert_eq!(own_row(&open, Setting::AgentEffort), None, "no row");
    let field = disk.model.field(&name);
    assert_eq!((field.text.as_str(), field.inherited), ("", None));
    assert_eq!(placeholder(&name, &disk.model.field(&name)), NOT_SET);
    let inherit = Target::repo(acme.id, Setting::BranchPattern);
    let push = v.model.field(&inherit);
    assert!(placeholder(&inherit, &push).starts_with("inherits: "));
    let theme = Target::global(Setting::Theme);
    assert_eq!(placeholder(&theme, &v.model.field(&theme)), "");
}

fn agents_at(v: &SettingsView, width: f32) -> iced_test::Simulator<'_, Msg> {
    let size = iced::Size::new(width, 1600.0);
    iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(Look::DEFAULT))
}

fn found(ui: &mut iced_test::Simulator<'_, Msg>, t: &str) -> iced::Rectangle {
    ui.find(t)
        .unwrap_or_else(|_| panic!("{t} is drawn"))
        .bounds()
}

#[test]
fn a_rows_note_never_overlaps_its_control_at_any_width() {
    let acme = repo("/src/acme");
    let (mut v, _rt) = ready(std::slice::from_ref(&acme));
    let _ = v.update(Msg::Model(model::Msg::Query("Agents".into())));
    let why = crate::views::session::choice::BYPASS_OFF;
    let bypass = Setting::AgentBypass.hint();
    for width in [640.0, 1024.0] {
        let mut ui = agents_at(&v, width);
        let note = found(&mut ui, why);
        for pill in ["not set", "acceptEdits", "auto", "bypassPermissions"] {
            let p = found(&mut ui, pill);
            assert!(disjoint(p, note), "{width}: {pill} {p:?} under {note:?}");
            assert!(
                uncut_ui(Look::DEFAULT, pill, p),
                "{width}: {pill} squeezed to {p:?}"
            );
        }
        let note = found(&mut ui, bypass);
        let check = found(&mut ui, "refused");
        assert!(disjoint(check, note), "{width}: {check:?} {note:?}");
        assert!(note.x <= check.x + 0.5, "{width}: {note:?} floats");
    }
}

#[test]
fn a_line_puts_its_note_under_a_control_wider_than_the_room() {
    let words: Vec<(String, bool, Option<Msg>)> = (0..12)
        .map(|i| (format!("choice{i}"), false, Some(Msg::LookChanged)))
        .collect();
    let pills = kit::tabs::pill_wrap(Look::DEFAULT, words);
    let el = line(
        Look::DEFAULT,
        "Label",
        pills,
        meta(Look::DEFAULT, "the note", 0),
    );
    let size = iced::Size::new(480.0, 400.0);
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
    let note = found(&mut ui, "the note");
    for i in 0..12 {
        let p = found(&mut ui, &format!("choice{i}"));
        assert!(disjoint(p, note), "choice{i} {p:?} {note:?}");
        assert!(
            uncut_ui(Look::DEFAULT, &format!("choice{i}"), p),
            "choice{i} squeezed"
        );
        assert!(p.x + p.width <= size.width + 0.5, "choice{i} off the edge");
    }
}

const ELSEWHERE: [(Setting, &str); 14] = [
    (Setting::LinearPlanner, "Calendar → Plan with agent"),
    (Setting::LintTflint, "the linter table of Repositories"),
    (Setting::LintAnsibleLint, "the linter table of Repositories"),
    (
        Setting::LintGolangciLint,
        "the linter table of Repositories",
    ),
    (Setting::LintGovulncheck, "the linter table of Repositories"),
    (
        Setting::DefaultBranch,
        "the repository row's branch, read from git",
    ),
    (
        Setting::AllowDirectCommits,
        "the repository row's MR or direct, from the server",
    ),
    (Setting::DiffWrap, "the diff toolbar's Wrap"),
    (
        Setting::LinearTeam,
        "team pills once the key sees two teams",
    ),
    (
        Setting::LinearWeekTargetHours,
        "the Calendar page's week target",
    ),
    (Setting::AgentProfile, "the Start control's profile chip"),
    (Setting::AgentCheckout, "the Start control's checkout chip"),
    (Setting::SessionEnv, "the session variables block of Agents"),
    (Setting::AuditRules, "the Audit page's rules editor"),
];

#[test]
fn about_shows_this_builds_commit_and_its_nav_row_opens_it() {
    let acme = repo("/src/acme");
    let (mut v, _rt) = ready(std::slice::from_ref(&acme));
    let size = iced::Size::new(1024.0, 4000.0);
    let mut ui =
        iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(Look::DEFAULT));
    let _ = ui.click(about::TITLE);
    let asked: Vec<Msg> = ui.into_messages().collect();
    assert!(
        asked
            .iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::Query(q)) if q == about::TITLE)),
        "{asked:?}"
    );
    let _ = v.update(Msg::Model(model::Msg::Query("commit".into())));
    let mut ui =
        iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(Look::DEFAULT));
    assert!(ui.find(env!("MONO_COMMIT")).is_ok(), "the commit is shown");
    assert!(ui.find(about::COPY).is_ok());
    assert!(about::text().contains(env!("MONO_COMMIT")));
    drop(ui);
    let _ = v.update(Msg::Model(model::Msg::Query("General".into())));
    let mut ui =
        iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(Look::DEFAULT));
    assert!(
        ui.find(env!("MONO_COMMIT")).is_err(),
        "another search hides it"
    );
}

#[test]
fn every_setting_has_a_row_or_a_named_place() {
    let acme = repo("/src/acme");
    let mut missing = Vec::new();
    for section in mono_core::settings::Section::ALL {
        let (mut v, _rt) = ready(std::slice::from_ref(&acme));
        let _ = v.update(Msg::Model(model::Msg::Query(section.title().into())));
        let _ = v.update(Msg::Model(model::Msg::ToggleAdvanced));
        with_facts(&mut v, &Tool::ALL, &[]);
        let size = iced::Size::new(1024.0, 4000.0);
        let el = v.view(Look::DEFAULT);
        let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
        for s in Setting::ALL.into_iter().filter(|s| s.section() == section) {
            if ELSEWHERE.iter().any(|(e, _)| *e == s)
                || (s == Setting::Glass && !crate::glass::PLATFORM)
            {
                continue;
            }
            if ui.find(s.label()).is_err() {
                missing.push(s);
            }
        }
    }
    assert!(missing.is_empty(), "no row and no named place: {missing:?}");
}
