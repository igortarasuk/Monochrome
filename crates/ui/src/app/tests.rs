mod audit_shots;
mod flows;
mod frames;
mod monos;
mod quick;
mod scenes;
mod terminal;
mod tray;

use std::fmt::Write as _;

use super::boot::{Config, settings, window_settings};
use super::bus::bus_events;
use super::chords::{changes_key, chord_of, explorer_key, function_key, punct_of};
use super::refreshers::{
    DiagnosticsWatch, PipelineWatch, diagnostics_events, pipeline_events, refresh_period,
};
use super::strip::TabItem;
use super::view::NO_PROJECT;
use super::window::drag_event;
use super::*;
use crate::icons::ui::Ui;
use crate::keymap::{self, GroupAction, Key};
use crate::kit;
use crate::layout::Pane;
use crate::pages::{self, menu_key};
use crate::palette;
use crate::tabs::SplitAct;
use crate::testing::ph;
use crate::theme::{self, color};
use crate::views::board;
use crate::views::calendar::{self, CalendarView};
use crate::views::projects::model::{Loaded, Project, Registry};
use crate::views::repo::model::WorkspaceTab;
use crate::views::repo::model::fixtures::{at, loaded};
use crate::views::search;
use crate::views::secrets::let_go_event;
use crate::views::session;
use crate::widgets::menu;
use iced::Size;
use iced::futures::Stream;
use iced::keyboard::key::Named;
use iced::window;
use mono_core::events::Bus;
use mono_core::layout::splits::Axis;
use mono_core::settings::{Scope, Setting};
use mono_core::zone::LocalZone;
use mono_git::read::DirEntry;
use mono_git::state::HeadState;
use std::time::Instant;

#[test]
fn only_plain_arrows_and_enter_are_menu_keys() {
    use menu::Key as K;
    for (key, want) in [
        (Key::Up, Some(K::Up)),
        (Key::Down, Some(K::Down)),
        (Key::Left, Some(K::Left)),
        (Key::Right, Some(K::Right)),
        (Key::Enter, Some(K::Enter)),
        (Key::Escape, None),
        (Key::Char('a'), None),
    ] {
        let plain = Chord {
            ctrl: false,
            shift: false,
            alt: false,
            key,
        };
        assert_eq!(menu_key(&plain), want, "{key:?}");
        assert_eq!(
            menu_key(&Chord {
                ctrl: true,
                ..plain
            }),
            None
        );
        assert_eq!(
            menu_key(&Chord {
                shift: true,
                ..plain
            }),
            None
        );
        assert_eq!(menu_key(&Chord { alt: true, ..plain }), None);
    }
}

#[test]
fn function_keys_map() {
    assert_eq!(function_key(Named::F12), Some(12));
    assert_eq!(function_key(Named::Escape), None);
}

#[test]
fn punctuation_chords_use_the_physical_key() {
    use keyboard::key::{Code, Physical};
    assert_eq!(punct_of(Physical::Code(Code::Comma)), Some(','));
    assert_eq!(punct_of(Physical::Code(Code::Backquote)), Some('`'));
    assert_eq!(punct_of(Physical::Code(Code::Backslash)), Some('\\'));
    assert_eq!(punct_of(Physical::Code(Code::KeyK)), None);
}

#[test]
fn split_chords_work_on_a_non_latin_layout() {
    use keyboard::key::Code;
    let Some(Message::Chord(chord, iced::event::Status::Ignored)) = pressed("ģ", Code::Backslash)
    else {
        panic!("no chord");
    };
    assert_eq!(chord, Chord::ctrl(Key::Char('\\')));
    let arrow = |named, modifiers| {
        let key = keyboard::Key::Named(named);
        chord_of(
            iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key: key.clone(),
                modified_key: key,
                physical_key: keyboard::key::Physical::Code(Code::ArrowLeft),
                location: keyboard::Location::Standard,
                modifiers,
                text: None,
                repeat: false,
            }),
            iced::event::Status::Ignored,
            window::Id::unique(),
        )
    };
    let m = keyboard::Modifiers::COMMAND | keyboard::Modifiers::ALT;
    let Some(Message::Chord(c, iced::event::Status::Ignored)) = arrow(Named::ArrowLeft, m) else {
        panic!()
    };
    assert_eq!((c.key, c.ctrl, c.alt), (Key::Left, true, true));
    let Some(Message::Chord(c, iced::event::Status::Ignored)) =
        arrow(Named::ArrowRight, keyboard::Modifiers::COMMAND)
    else {
        panic!()
    };
    assert_eq!(c.key, Key::Right);
}

fn pressed(ch: &str, code: keyboard::key::Code) -> Option<Message> {
    let key = keyboard::Key::Character(ch.into());
    let event = iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key: key.clone(),
        modified_key: key,
        physical_key: keyboard::key::Physical::Code(code),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::COMMAND,
        text: None,
        repeat: false,
    });
    chord_of(event, iced::event::Status::Ignored, window::Id::unique())
}

#[test]
fn non_latin_letters_and_digits_give_latin_chords() {
    use keyboard::key::Code;
    for (ch, code, want) in [
        ("π", Code::KeyP, 'p'),
        ("ς", Code::KeyW, 'w'),
        ("ε", Code::KeyE, 'e'),
        ("γ", Code::KeyG, 'g'),
        ("κ", Code::KeyK, 'k'),
        ("1", Code::Digit1, '1'),
        ("β", Code::Comma, ','),
    ] {
        let Some(Message::Chord(chord, iced::event::Status::Ignored)) = pressed(ch, code) else {
            panic!("{ch}: no chord");
        };
        assert_eq!(chord, Chord::ctrl(Key::Char(want)), "{ch}");
    }
}

fn app() -> (App, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (mut app, _) = App::boot(Config {
        paths: vec![],
        db: None,
        bus: Bus::new(),
        agents: crate::testing::wiring(),
        pool: Pool::new(rt.handle().clone()),
        zone: mono_core::zone::LocalZone::utc(),
    });
    let none = || std::ffi::OsString::from("/nonexistent/bin");
    app.rail = std::mem::replace(
        &mut app.rail,
        ProjectsView::new(Pool::new(rt.handle().clone()), None, LocalZone::utc()),
    )
    .with_search_path(none());
    app.pages.calendar = CalendarView::new(
        Pool::new(rt.handle().clone()),
        Some("/nonexistent/store.db".into()),
        mono_core::zone::LocalZone::utc(),
    )
    .with_search_path(none());
    (app, rt)
}

fn with_projects(names: &[&str]) -> (App, tokio::runtime::Runtime, Vec<RepoId>) {
    let (mut app, rt) = app();
    let projects: Vec<Project> = names
        .iter()
        .map(|n| Project {
            id: RepoId::new(),
            name: (*n).into(),
            path: format!("/nonexistent/{n}").into(),
            meta: mono_core::domain::RepoMeta::default(),
        })
        .collect();
    let ids: Vec<RepoId> = projects.iter().map(|p| p.id).collect();
    let _ = app.update(Message::Rail(
        projects::model::Msg::Loaded {
            job: 1,
            result: Ok(Loaded {
                ..Loaded::of(Registry {
                    groups: vec![],
                    ungrouped: projects,
                    ..Registry::default()
                })
            }),
        }
        .into(),
    ));
    let _ = app.update(Message::Rail(projects::model::Msg::Select(ids[0]).into()));
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[0])));
    for v in app.projects.values_mut() {
        let own = std::mem::replace(
            v,
            RepoView::new(
                ids[0],
                String::new(),
                "/".into(),
                None,
                Pool::new(rt.handle().clone()),
                Bus::new(),
                crate::testing::wiring(),
            ),
        );
        let fake = mono_agents::harness::fake::FakeHarness::replay(Vec::new());
        *v = own
            .with_search_path("/nonexistent/bin".into())
            .with_sessions(Arc::new(fake), session::SessionEnv::default());
    }
    (app, rt, ids)
}

fn project(app: &mut App, id: RepoId) -> &mut RepoView {
    app.projects.get_mut(&id).unwrap()
}

fn wide(app: &App) -> iced_test::Simulator<'_, Message> {
    iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(1920.0, 1080.0),
        app.view(),
    )
}

fn clicked(app: &App, label: &str) -> Vec<Message> {
    let mut ui = wide(app);
    if let Err(e) = ui.click(label) {
        panic!("{label}: {e}");
    }
    ui.into_messages()
        .filter(|m| {
            !matches!(
                m,
                Message::Project(_, repo::Msg::Hover(..) | repo::Msg::InExplorer(_))
                    | Message::TabHover(..)
            )
        })
        .collect()
}

fn found(app: &App, label: &str) -> bool {
    wide(app).find(label).is_ok()
}

fn dotted(app: &App) -> bool {
    wide(app).find(strip::dot_id()).is_ok()
}

fn apply(app: &mut App, msgs: Vec<Message>) {
    for m in msgs {
        let _ = app.update(m);
    }
}

#[test]
fn without_projects_the_main_pane_says_how_to_add_one() {
    let (mut app, _rt) = app();
    assert!(found(&app, "reading projects…"));
    let _ = app.update(Message::Rail(
        projects::model::Msg::Loaded {
            job: 1,
            result: Ok(Loaded::default()),
        }
        .into(),
    ));
    assert!(found(&app, NO_PROJECT));
    assert!(!found(&app, "opening…"));
    let mut ui = crate::testing::simulator(app.view());
    assert!(ui.snapshot(&theme::Look::DEFAULT.iced_theme()).is_ok());
}

#[test]
fn selecting_a_project_switches_every_pane_and_keeps_the_other_open() {
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    assert!(found(&app, "acme — Monochrome") && found(&app, "opening…"));
    assert!(found(&app, "opening…"), "the project's status bar");
    let msgs = clicked(&app, "beta");
    assert!(
        matches!(msgs.as_slice(), [Message::Rail(projects::Msg::Model(projects::model::Msg::Select(id)))] if *id == ids[1]),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[1])));
    assert!(found(&app, "beta — Monochrome") && found(&app, "opening…"));
    assert!(found(&app, "opening…"), "the project's status bar");
    assert_eq!(app.projects.len(), 2, "acme stays open for quick switching");
    let msgs = clicked(&app, "acme");
    apply(&mut app, msgs);
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[0])));
    assert_eq!(app.projects.len(), 2);
    assert!(found(&app, "acme — Monochrome") && found(&app, "opening…"));
    assert!(found(&app, "opening…"), "the project's status bar");
    let _ = app.update(Message::Rail(projects::Msg::Open(RepoId::new())));
    assert_eq!(app.projects.len(), 2);
}

#[test]
fn a_result_for_a_hidden_project_lands_in_that_project() {
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    let _ = app.update(Message::Run(Action::SelectProject(ids[1])));
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[1])));
    assert_eq!(app.rail.model.selected(), Some(ids[1]));
    let opened = repo_model::Msg::Opened {
        snapshot: at(1),
        policy: None,
        watch_error: None,
    };
    let _ = app.update(Message::Project(ids[0], opened.into()));
    assert_eq!(project(&mut app, ids[0]).model.latest(), 1);
    assert_eq!(project(&mut app, ids[1]).model.latest(), 0, "the shown one");
    assert!(found(&app, "beta — Monochrome") && found(&app, "opening…"));
    assert!(found(&app, "opening…"), "the project's status bar");
    let _ = app.update(Message::Project(
        RepoId::new(),
        repo_model::Msg::ToggleOrphans.into(),
    ));
    let _ = app.update(Message::Bus(Event::RepoChanged {
        repo: ids[0],
        generation: 5,
    }));
}

#[test]
fn main_tabs_switch_and_ctrl_w_closes_the_active_one() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    let v = project(&mut app, ids[0]);
    v.model = loaded();
    v.model.workspace = WorkspaceTab::Sessions;
    v.model.tabs.open(Tab::File("README.md".into()));
    assert!(found(&app, "README.md"));
    assert!(found(&app, "reading file…"));
    let msgs = clicked(&app, "letters.txt");
    assert!(
        matches!(
            msgs.as_slice(),
            [Message::Project(
                _,
                repo::Msg::Model(repo_model::Msg::Split(SplitAct::Press { group: 0, ix: 0 }))
            )]
        ),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    assert!(matches!(app.active_tab(), Some(Tab::Diff(_))));
    assert!(found(&app, "Stage hunk"), "the diff is shown");
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('w')),
        iced::event::Status::Ignored,
    ));
    assert_eq!(app.active_tab(), Some(&Tab::File("README.md".into())));
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('w')),
        iced::event::Status::Ignored,
    ));
    assert_eq!(app.active_tab(), None);
    assert!(found(&app, crate::views::repo::empty::WORDMARK));
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('w')),
        iced::event::Status::Ignored,
    ));
}

#[test]
fn an_explorer_directory_opens_on_a_click() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    let v = project(&mut app, ids[0]);
    v.model = loaded();
    v.model.workspace = WorkspaceTab::Explorer;
    let entries = vec![
        DirEntry {
            name: "src".into(),
            dir: true,
            ignored: false,
            lossy: false,
        },
        DirEntry {
            name: "README.md".into(),
            dir: false,
            ignored: false,
            lossy: false,
        },
    ];
    let fx = v.model.update(repo_model::Msg::Listed(
        1,
        0,
        String::new(),
        Ok(Some(Arc::new(entries))),
    ));
    let Some(repo_model::Effect::LayoutExplorer(input)) = fx.into_iter().last() else {
        panic!("no layout asked for");
    };
    let doc = repo_model::layout(&input);
    v.model
        .update(repo_model::Msg::ExplorerLaid(1, Arc::new(doc)));
    let msgs = clicked(&app, "src");
    assert!(
        matches!(
            msgs.as_slice(),
            [Message::Project(_, repo::Msg::Model(repo_model::Msg::ExpandDir(d)))] if d == "src"
        ),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    assert!(
        project(&mut app, ids[0])
            .model
            .explorer
            .expanded
            .contains("src")
    );
    let msgs = clicked(&app, "README.md");
    assert!(
        matches!(
            msgs.as_slice(),
            [Message::Project(_, repo::Msg::Model(repo_model::Msg::OpenFile(f)))] if f == "README.md"
        ),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    assert_eq!(app.active_tab(), Some(&Tab::File("README.md".into())));
}

#[test]
fn keys_switch_workspace_tabs_and_open_their_panes() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    let ws = |app: &mut App| project(app, ids[0]).model.workspace;
    for (digit, tab) in ['1', '2', '3'].iter().zip(WorkspaceTab::ALL) {
        let _ = app.update(Message::Chord(
            Chord::ctrl(Key::Char(*digit)),
            iced::event::Status::Ignored,
        ));
        assert_eq!(ws(&mut app), tab);
    }
    assert!(found(&app, "Sessions") && found(&app, "Explorer"));
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('b')),
        iced::event::Status::Ignored,
    ));
    assert!(!app.sides.panes.is_open(Pane::Workspace));
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('e')),
        iced::event::Status::Ignored,
    ));
    assert!(app.sides.panes.is_open(Pane::Workspace));
    assert_eq!(ws(&mut app), WorkspaceTab::Explorer);
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('`')),
        iced::event::Status::Ignored,
    ));
    assert_eq!(
        app.active_tab(),
        Some(&Tab::History),
        "the backtick opens history"
    );
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('w')),
        iced::event::Status::Ignored,
    ));
    assert_ne!(app.active_tab(), Some(&Tab::History));
    let _ = app.update(Message::Chord(
        Chord::ctrl_shift(Key::Char('g')),
        iced::event::Status::Ignored,
    ));
    assert_eq!(app.active_tab(), Some(&Tab::History));
    assert!(
        !app.sides.panes.is_open(Pane::Detail),
        "collapsed until it has facts"
    );
    let _ = app.update(Message::Run(Action::TogglePane(Pane::Detail)));
    assert!(app.sides.panes.is_open(Pane::Detail));
    let _ = app.update(Message::Run(Action::ToggleHud));
}

#[test]
fn ctrl_p_lists_the_projects_and_enter_selects_one() {
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('p')),
        iced::event::Status::Ignored,
    ));
    assert_eq!(app.overlay, Some(Overlay::Palette));
    assert_eq!(app.palette.mode(), palette::Mode::Projects);
    let _ = app.update(Message::PaletteInput("bet".into()));
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Down),
        iced::event::Status::Ignored,
    ));
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Up),
        iced::event::Status::Ignored,
    ));
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Enter),
        iced::event::Status::Ignored,
    ));
    assert_eq!(app.overlay, None);
    assert_eq!(app.rail.model.selected(), Some(ids[1]));
}

#[test]
fn a_draft_made_on_the_board_opens_the_skills_page_on_it() {
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    let skill = mono_core::domain::SkillId::new();
    let made = board::Msg::SkillMade {
        repo: ids[1],
        skill,
    };
    let _ = app.update(Message::Page(pages::Msg::Board(made)));
    assert_eq!(app.active_tab(), Some(&Tab::Page(Page::Skills)));
    assert_eq!(app.pages.skills.model.repo(), Some(ids[1]));
    assert_eq!(app.pages.skills.model.selected, Some(skill));
}

#[test]
fn pages_are_tabs_shared_by_every_project() {
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    let _ = app.update(Message::Run(Action::OpenPage(Page::Skills)));
    assert_eq!(app.active_tab(), Some(&Tab::Page(Page::Skills)));
    assert!(found(&app, "0 skills"));
    let _ = app.update(Message::Bus(Event::SkillsStale {
        repo: ids[0],
        generation: 1,
        count: 1,
    }));
    assert!(found(&app, "acme"), "the page offers the projects");
    let _ = app.update(Message::Run(Action::SelectProject(ids[1])));
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[1])));
    assert_eq!(app.active_tab(), None);
    let msgs = clicked(&app, "Skills");
    assert!(
        matches!(msgs.as_slice(), [Message::FocusPage(Page::Skills)]),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    assert_eq!(app.active_tab(), Some(&Tab::Page(Page::Skills)));
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('w')),
        iced::event::Status::Ignored,
    ));
    assert!(app.open.is_empty());
    assert_eq!(app.active_tab(), None);
    let _ = app.update(Message::Run(Action::SelectProject(ids[0])));
    assert_eq!(app.active_tab(), None);
    let _ = app.update(Message::ClosePage(Page::Vault));
}

#[test]
fn pages_open_without_a_project() {
    let (mut app, _rt) = app();
    let _ = app.update(Message::Run(Action::OpenPage(Page::Infra)));
    assert_eq!(app.active_tab(), Some(&Tab::Page(Page::Infra)));
    assert!(found(&app, "No projects yet."), "the Infra page");
    let _ = app.update(Message::FocusPage(Page::Infra));
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('w')),
        iced::event::Status::Ignored,
    ));
    assert_eq!(app.active_tab(), None);
}

#[test]
fn palette_hides_repo_actions_the_state_does_not_allow() {
    let (mut app, _rt) = app();
    let _ = app.update(Message::Chord(
        Chord::ctrl_shift(Key::Char('p')),
        iced::event::Status::Ignored,
    ));
    assert_eq!(app.overlay, Some(Overlay::Palette));
    let mut ui = crate::testing::simulator(app.view());
    assert!(ui.find("Settings").is_ok());
    assert!(ui.find("Open Board").is_ok());
    assert!(ui.find("Repo: Stage hunk").is_err());
    assert!(ui.find("Focus Explorer").is_err(), "no project");
    drop(ui);
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Escape),
        iced::event::Status::Ignored,
    ));
    assert_eq!(app.overlay, None);
}

fn open_with_head(app: &mut App, id: RepoId, head: HeadState) {
    let mut s = (*at(1)).clone();
    s.head = head;
    let _ = project(app, id).model.update(repo_model::Msg::Opened {
        snapshot: Arc::new(s),
        policy: None,
        watch_error: None,
    });
}

#[test]
fn the_branch_chip_opens_the_popover_whose_panel_link_shows_the_panel_in_changes() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    open_with_head(
        &mut app,
        ids[0],
        HeadState::Merging {
            into: "main".into(),
        },
    );
    project(&mut app, ids[0]).model.workspace = WorkspaceTab::Explorer;
    let _ = app.update(Message::Run(Action::TogglePane(Pane::Workspace)));
    assert!(clicked(&app, "merging into main").is_empty());
    let msgs = clicked(&app, "merging");
    assert!(
        matches!(msgs.as_slice(), [Message::Run(Action::Branches)]),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    assert!(
        project(&mut app, ids[0])
            .model
            .branch_state
            .popover()
            .is_some()
    );
    assert!(!app.sides.panes.is_open(Pane::Workspace));
    let msgs = clicked(&app, "panel");
    assert!(
        matches!(msgs.as_slice(), [Message::Project(_, repo::Msg::ShowPanel)]),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    assert!(
        project(&mut app, ids[0])
            .model
            .branch_state
            .popover()
            .is_none()
    );
    assert!(app.sides.panes.is_open(Pane::Workspace));
    assert_eq!(
        project(&mut app, ids[0]).model.workspace,
        WorkspaceTab::Changes
    );
    assert!(found(&app, "Abort merge"));
    let _ = app.update(Message::FocusPanel);
    assert!(app.sides.panes.is_open(Pane::Workspace));
}

fn press_at(app: &App, x: f32, y: f32) -> Vec<Message> {
    use iced::mouse::{Button, Event};
    let mut ui = wide(app);
    ui.point_at(iced::Point::new(x, y));
    let _ = ui.simulate([
        iced::Event::Mouse(Event::ButtonPressed(Button::Left)),
        iced::Event::Mouse(Event::ButtonReleased(Button::Left)),
    ]);
    ui.into_messages().collect()
}

fn on_key(app: &mut App, chord: Chord) {
    let _ = app.update(Message::Chord(chord, iced::event::Status::Ignored));
}

#[test]
fn ctrl_alt_g_toggles_the_popover_and_esc_and_an_outside_press_close_it() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    open_with_head(
        &mut app,
        ids[0],
        HeadState::OnBranch {
            name: "feat/x".into(),
        },
    );
    let chord = keymap::chord_for(Action::Branches).unwrap();
    let open = |app: &mut App| project(app, ids[0]).model.branch_state.popover().is_some();
    assert!(!open(&mut app) && !found(&app, "Stashes (0)"));
    on_key(&mut app, chord);
    assert!(open(&mut app) && found(&app, "Stashes (0)"));
    on_key(&mut app, chord);
    assert!(!open(&mut app));
    on_key(&mut app, chord);
    on_key(&mut app, Chord::plain(Key::Escape));
    assert!(!open(&mut app), "Esc closes it");
    on_key(&mut app, chord);
    let msgs = press_at(&app, 1500.0, 300.0);
    assert!(
        msgs.iter().any(|m| matches!(
            m,
            Message::Project(
                _,
                repo::Msg::Model(repo_model::Msg::Pop(repo_model::PopMsg::Close))
            )
        )),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    assert!(!open(&mut app), "a press elsewhere closes it");
}

#[test]
fn an_overlay_closes_the_popover_and_keeps_the_keys() {
    use crate::views::repo::model::fixtures::{linear, on_feature};
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    project(&mut app, ids[0]).model = on_feature(linear(None));
    for opener in [
        Action::OpenPalette,
        Action::OpenProjects,
        Action::OpenSettings,
    ] {
        let _ = app.update(Message::Run(Action::Branches));
        assert!(
            project(&mut app, ids[0])
                .model
                .branch_state
                .popover()
                .is_some()
        );
        let _ = app.update(Message::Run(opener));
        assert!(
            project(&mut app, ids[0])
                .model
                .branch_state
                .popover()
                .is_none(),
            "{opener:?}"
        );
        let _ = app.update(Message::Run(Action::CloseOverlay));
    }
    let _ = app.update(Message::Run(Action::Branches));
    app.overlay = Some(Overlay::Palette);
    on_key(&mut app, Chord::plain(Key::Down));
    let pop = project(&mut app, ids[0])
        .model
        .branch_state
        .popover()
        .cloned()
        .unwrap();
    assert_eq!(pop.cursor, 0, "Down went to the palette");
}

#[test]
fn showing_another_project_closes_the_popover() {
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    open_with_head(
        &mut app,
        ids[0],
        HeadState::OnBranch {
            name: "main".into(),
        },
    );
    let _ = app.update(Message::Run(Action::Branches));
    assert!(
        project(&mut app, ids[0])
            .model
            .branch_state
            .popover()
            .is_some()
    );
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[1])));
    assert!(
        project(&mut app, ids[0])
            .model
            .branch_state
            .popover()
            .is_none()
    );
}

#[test]
fn the_popover_takes_the_arrows_and_the_palette_offers_it_with_a_project_only() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    open_with_head(
        &mut app,
        ids[0],
        HeadState::OnBranch {
            name: "feat/x".into(),
        },
    );
    let _ = app.update(Message::Run(Action::OpenPalette));
    assert!(found(&app, "Branches and stashes"));
    let _ = app.update(Message::Run(Action::CloseOverlay));
    on_key(&mut app, Chord::plain(Key::Down));
    assert!(!project(&mut app, ids[0]).model.takes_keys());
    let _ = app.update(Message::Run(Action::Branches));
    assert!(project(&mut app, ids[0]).model.takes_keys());
    let (mut bare, _rt) = self::app();
    let _ = bare.update(Message::Run(Action::Branches));
    let _ = bare.update(Message::Run(Action::OpenPalette));
    assert!(!found(&bare, "Branches and stashes"));
}

#[test]
fn the_settings_overlay_shows_what_the_pool_read() {
    use mono_core::settings::Settings;
    use mono_core::store::Store;
    let (mut app, _rt) = app();
    let _ = app.update(Message::Run(Action::OpenSettings));
    assert_eq!(app.overlay, Some(Overlay::Settings));
    assert!(found(&app, "reading…"));
    let settings = Settings::new(Store::open_in_memory().unwrap());
    let overview = settings.overview().unwrap();
    let _ = app.update(Message::Settings(views::settings::Msg::Fetched {
        job: 1,
        result: Ok((
            views::settings::SettingsRef(std::sync::Arc::new(settings)),
            overview,
        )),
    }));
    for text in ["General", "Repositories", "Git"] {
        assert!(found(&app, text), "{text}");
    }
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Escape),
        iced::event::Status::Ignored,
    ));
    assert_eq!(app.overlay, None);
}

#[test]
fn the_title_bar_gear_and_the_repo_setting_link_open_the_settings_overlay() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    assert!(!found(&app, "Settings"), "the rail has no Settings row");
    let msgs = clicked(&app, &ph(Ui::Gear));
    assert!(
        matches!(msgs.as_slice(), [Message::Run(Action::OpenSettings)]),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    assert_eq!(app.overlay, Some(Overlay::Settings));
    let _ = app.update(Message::Run(Action::CloseOverlay));
    let _ = app.update(Message::Project(ids[0], repo::Msg::OpenRepoSettings));
    assert_eq!(app.overlay, Some(Overlay::Settings));
}

#[test]
fn leaving_the_overlay_saves_the_text_being_typed() {
    use mono_core::settings::{Setting, Settings};
    use mono_core::store::Store;
    let (mut app, _rt) = app();
    let _ = app.update(Message::Run(Action::OpenSettings));
    let settings = Settings::new(Store::open_in_memory().unwrap());
    let overview = settings.overview().unwrap();
    let _ = app.update(Message::Settings(views::settings::Msg::Fetched {
        job: 1,
        result: Ok((
            views::settings::SettingsRef(std::sync::Arc::new(settings)),
            overview,
        )),
    }));
    let target = views::settings::model::Target::global(Setting::UiFontSize);
    let _ = app.update(Message::Settings(views::settings::Msg::Model(
        views::settings::model::Msg::Edit(target, "15".into()),
    )));
    assert_eq!(app.settings.model.status(), None, "typing saves nothing");
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Escape),
        iced::event::Status::Ignored,
    ));
    assert_eq!(app.overlay, None);
    assert_eq!(app.settings.model.status(), Some("saving…"));
}

#[test]
fn settings_changes_reach_the_projects_and_the_rail() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    open_with_head(
        &mut app,
        ids[0],
        HeadState::OnBranch {
            name: "main".into(),
        },
    );
    let _ = app.update(Message::Settings(views::settings::Msg::PolicyChanged));
    let _ = app.update(Message::Settings(views::settings::Msg::GroupsChanged));
    let _ = app.update(Message::Rail(
        projects::model::Msg::Loaded {
            job: 1,
            result: Ok(Loaded::default()),
        }
        .into(),
    ));
    assert_eq!(app.rail.model.selected(), Some(ids[0]));
}

#[test]
fn the_attach_menu_belongs_to_the_shown_project() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    project(&mut app, ids[0]).model = crate::views::repo::model::fixtures::on_feature(
        crate::views::repo::model::fixtures::linear(None),
    );
    let _ = project(&mut app, ids[0])
        .model
        .update(repo_model::Msg::OrphanAttach {
            generation: 1,
            branch: "old".into(),
            at: (20.0, 30.0),
        });
    assert!(found(&app, "[ENG-1] fix the thing"));
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Escape),
        iced::event::Status::Ignored,
    ));
    assert!(!found(&app, "[ENG-1] fix the thing"));
}

fn pump(app: &mut App, start: impl FnOnce(&mut App) -> Task<Message>) -> Vec<Message> {
    let t = start(app);
    let mut queue: std::collections::VecDeque<Message> = crate::testing::drain(t).into();
    let mut seen = Vec::new();
    while let Some(m) = queue.pop_front() {
        seen.push(m.clone());
        assert!(seen.len() < 800, "no quiet point: {:?}", seen.last());
        queue.extend(crate::testing::drain(app.update(m)));
    }
    seen
}

fn with_real_repo(dir: &std::path::Path) -> (App, tokio::runtime::Runtime, RepoId) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (mut app, _) = App::boot(Config {
        paths: vec![],
        db: Some(dir.join("m.db")),
        bus: Bus::new(),
        agents: crate::testing::wiring(),
        pool: Pool::new(rt.handle().clone()),
        zone: mono_core::zone::LocalZone::utc(),
    });
    let id = RepoId::new();
    let project = Project {
        id,
        name: "repo".into(),
        path: dir.join("repo"),
        meta: mono_core::domain::RepoMeta::default(),
    };
    let _ = app.update(Message::Rail(
        projects::model::Msg::Loaded {
            job: 1,
            result: Ok(Loaded {
                ..Loaded::of(Registry {
                    groups: vec![],
                    ungrouped: vec![project],
                    ..Registry::default()
                })
            }),
        }
        .into(),
    ));
    pump(&mut app, |a| {
        a.update(Message::Rail(projects::Msg::Open(id)))
    });
    (app, rt, id)
}

#[test]
fn bus_events_pool_jobs_and_the_subscription() {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let bus = Bus::new();
    let handle = BusHandle(bus.clone());
    let (mut a, mut b) = (DefaultHasher::new(), DefaultHasher::new());
    handle.hash(&mut a);
    BusHandle(Bus::new()).hash(&mut b);
    assert_eq!(a.finish(), b.finish(), "one subscription per app");
    let mut events = Box::pin(bus_events(&handle));
    let repo = RepoId::new();
    bus.publish(Event::RepoChanged {
        repo,
        generation: 3,
    });
    let got = iced::futures::executor::block_on(iced::futures::StreamExt::next(&mut events));
    assert!(matches!(
        got,
        Some(Message::Bus(Event::RepoChanged { generation: 3, .. }))
    ));
    let (mut app, _rt) = app();
    let done = crate::testing::drain(app.pool.task(|| 40 + 2, |n| n));
    assert_eq!(done, [Some(42)]);
    let _ = app.subscription();
    app.hud.toggle();
    let _ = app.subscription();
}

#[test]
fn a_key_with_no_latin_position_uses_its_own_character() {
    let key = keyboard::Key::Character("ê".into());
    let event = iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key: key.clone(),
        modified_key: key,
        physical_key: keyboard::key::Physical::Unidentified(
            keyboard::key::NativeCode::Unidentified,
        ),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::COMMAND,
        text: None,
        repeat: false,
    });
    let got = chord_of(event, iced::event::Status::Ignored, window::Id::unique());
    assert!(matches!(
        got,
        Some(Message::Chord(
            Chord {
                key: Key::Char('ê'),
                ..
            },
            iced::event::Status::Ignored
        ))
    ));
}

#[test]
fn a_real_project_runs_through_the_app() {
    let dir = crate::testing::temp_repo();
    let (mut app, _rt, id) = with_real_repo(dir.path());
    assert!(project(&mut app, id).model.latest() >= 1);
    let general = mono_core::settings::GeneralSettings {
        glass_opacity: 70,
        editor: String::new(),
        theme: mono_core::settings::Theme::Black,
        code_colours: mono_core::settings::CodeColours::Vivid,
        glass: false,
        ui_font_size: 15,
        mono_font_size: 13,
        trailing_newline: mono_core::settings::TrailingNewline::Keep,
        inline_blame: true,
        diff_layout: mono_core::settings::DiffLayout::Mirror,
        diff_wrap: true,
        soft_wrap: mono_core::settings::SoftWrap::None,
        file_icons: mono_core::settings::FileIcons::Material,
        minimap: true,
        motion: true,
        terminal_copy: true,
    };
    pump(&mut app, |a| {
        a.update(Message::Settings(views::settings::Msg::General(general)))
    });
    assert_eq!(app.look.theme, mono_core::settings::Theme::Black);
    let h = project(&mut app, id).row_height();
    assert!(
        (h - 26.0).abs() < f32::EPSILON,
        "15 px text: 1.7 × 15, got {h}"
    );
    let seen = pump(&mut app, |a| {
        a.update(Message::Settings(views::settings::Msg::PolicyChanged))
    });
    assert!(seen.iter().any(|m| matches!(
        m,
        Message::Project(_, repo::Msg::Model(repo_model::Msg::PolicyRead(_)))
    )));
    let seen = pump(&mut app, |a| {
        let scope = mono_core::settings::Scope::Repo(id);
        a.update(Message::Settings(views::settings::Msg::AgentsChanged(
            scope,
        )))
    });
    let loads = |seen: &[Message]| {
        seen.iter()
            .filter(|m| matches!(m, Message::Project(_, repo::Msg::Start(_))))
            .count()
    };
    assert!(loads(&seen) > 0, "the project reloaded its Start state");
    let seen = pump(&mut app, |a| {
        let scope = mono_core::settings::Scope::Repo(RepoId::new());
        a.update(Message::Settings(views::settings::Msg::AgentsChanged(
            scope,
        )))
    });
    assert_eq!(loads(&seen), 0, "another project's write reloads nothing");
    pump(&mut app, |a| a.perform(Action::OpenPalette));
    pump(&mut app, |a| a.perform(Action::CloseOverlay));
    let seen = pump(&mut app, |a| {
        a.perform(Action::Primary(repo_model::Primary::Fetch))
    });
    assert!(seen.iter().any(|m| matches!(
        m,
        Message::Project(_, repo::Msg::Model(repo_model::Msg::PanelEnd(_)))
    )));
    pump(&mut app, |a| {
        a.perform(Action::Repo(repo_model::RepoAction::ToggleDiffMode))
    });
    pump(&mut app, |a| a.perform(Action::History));
    let mut rx = app.bus.0.subscribe();
    let (tx, events) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(e) = rx.blocking_recv() {
            if tx.send(e).is_err() {
                break;
            }
        }
    });
    crate::testing::put(dir.path().join("repo/b.txt"), "b\n");
    let event = loop {
        match events.recv_timeout(std::time::Duration::from_secs(20)) {
            Ok(e @ Event::RepoChanged { .. }) => break e,
            Ok(_) => {}
            Err(e) => panic!("no snapshot event: {e}"),
        }
    };
    pump(&mut app, |a| a.update(Message::Bus(event)));
    assert!(
        project(&mut app, id)
            .model
            .snapshot
            .as_ref()
            .unwrap()
            .untracked
            .contains(&"b.txt".to_owned())
    );
    let more = crate::testing::ph(crate::icons::ui::Ui::DotsThree);
    for label in ["Explorer", more.as_str()] {
        let msgs = clicked(&app, label);
        assert!(
            msgs.iter()
                .all(|m| matches!(m, Message::Project(p, _) if *p == id))
                && !msgs.is_empty(),
            "{label}: {msgs:?}"
        );
    }
    pump(&mut app, |a| a.perform(Action::Branches));
    let msgs = clicked(&app, "feat");
    assert!(
        matches!(msgs.as_slice(), [Message::Project(p, _)] if *p == id),
        "{msgs:?}"
    );
    pump(&mut app, |a| a.perform(Action::Branches));
    pump(&mut app, |a| {
        a.update(Message::Project(
            id,
            repo_model::Msg::OpenFile("README.md".into()).into(),
        ))
    });
    assert!(
        !found(&app, "Open in editor"),
        "a file header has no per-file editor action"
    );
    pump(&mut app, |a| a.perform(Action::OpenPage(Page::Board)));
    assert!(
        crate::testing::simulator(app.view())
            .snapshot(&theme::Look::DEFAULT.iced_theme())
            .is_ok()
    );
    project(&mut app, id).model.editors.docs.clear();
    let seen = pump(&mut app, |a| a.close_page(Page::Board));
    assert!(
        seen.iter().any(|m| matches!(
            m,
            Message::Project(_, repo::Msg::Model(repo_model::Msg::DocLoaded(..)))
        )),
        "{seen:?}"
    );
    pump(&mut app, |a| a.perform(Action::TogglePane(Pane::Workspace)));
    let tools = [
        crate::icons::ui::Ui::ArrowCounterClockwise,
        crate::icons::ui::Ui::ListBullets,
    ];
    assert!(tools.iter().all(|g| !found(&app, &crate::testing::ph(*g))));
    assert!(!found(&app, "Pull") && !found(&app, "Fetch"));
    let explorer = repo_model::Msg::Workspace(WorkspaceTab::Explorer);
    pump(&mut app, |a| {
        a.update(Message::Project(id, explorer.into()))
    });
    let dir = project(&mut app, id)
        .model
        .explorer
        .listings
        .get("")
        .and_then(|l| l.entries.iter().find(|e| e.dir && !e.ignored))
        .map(|e| e.name.clone())
        .expect("a directory in the repository");
    let expand = repo_model::Msg::ExpandDir(dir);
    let seen = pump(&mut app, |a| a.update(Message::Project(id, expand.into())));
    assert!(
        seen.iter().any(|m| matches!(
            m,
            Message::Project(_, repo::Msg::Model(repo_model::Msg::Listed(..)))
        )),
        "the press listed a directory"
    );
}

#[test]
fn the_monos_plus_opens_its_page() {
    let (mut app, _rt, _) = with_projects(&["a"]);
    let msgs = clicked(
        &app,
        crate::testing::ph(crate::icons::ui::Ui::Plus).as_str(),
    );
    assert!(
        matches!(msgs.as_slice(), [Message::Rail(projects::Msg::OpenMonos)]),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    assert!(app.open.contains(&Page::Monos));
    assert!(found(&app, "Reading monos…"));
    assert!(found(&app, "No monos yet"));
}

#[test]
fn ctrl_shift_s_opens_the_calendar_page_and_reads_the_cycle() {
    let (mut app, _rt) = app();
    chord(&mut app, Chord::ctrl_shift(Key::Char('s')));
    assert!(app.open.contains(&Page::Calendar));
    assert_eq!(app.active_tab(), Some(&Tab::Page(Page::Calendar)));
    assert!(
        app.pages.calendar.model.loading,
        "the first read is on its way"
    );
    assert!(found(&app, "reading the cycle…"));
    assert!(found(&app, "Sprint"));
}

#[test]
fn the_rails_calendar_row_opens_the_page_above_the_monos() {
    let (mut app, _rt, _) = with_projects(&["a"]);
    let msgs = clicked(&app, "Calendar");
    assert!(
        matches!(
            msgs.as_slice(),
            [Message::Rail(projects::Msg::OpenCalendar)]
        ),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    assert!(app.open.contains(&Page::Calendar));
}

#[test]
fn the_palette_calendar_actions_open_the_page_and_act() {
    use crate::views::calendar::model::CalendarAction;
    let (mut app, _rt) = app();
    let _ = app.perform(Action::Calendar(CalendarAction::PlanWeek));
    assert!(app.front_page() == Some(Page::Calendar) && app.pages.calendar.model.plan_open);
}

#[test]
fn escape_on_the_calendar_page_closes_its_number_box_first() {
    use crate::views::calendar::model::Msg as CalMsg;
    let (mut app, _rt) = app();
    let _ = app.perform(Action::OpenPage(Page::Calendar));
    let _ = app.pages.calendar.apply(CalMsg::TargetOpen);
    assert!(app.pages.calendar.model.target_box.is_some());
    chord(&mut app, Chord::plain(Key::Escape));
    assert!(app.pages.calendar.model.target_box.is_none());
    assert!(app.front_page() == Some(Page::Calendar), "the page stays");
}

#[test]
fn escape_from_a_focused_input_of_the_calendar_panel_closes_the_panel() {
    use crate::views::calendar::model::Msg as C;
    for typed in [
        C::DueEdited("2026-10-3".into()),
        C::CommentEdited("x".into()),
    ] {
        let (mut app, _rt, ids) = with_projects(&["acme"]);
        calendar_ready(&mut app, ids[0]);
        let _ = app.pages.calendar.apply(typed);
        assert!(app.pages.calendar.model.selected.is_some());
        let _ = app.update(Message::Chord(
            Chord::plain(Key::Escape),
            iced::event::Status::Captured,
        ));
        assert!(
            app.pages.calendar.model.selected.is_none(),
            "the panel is gone"
        );
        assert!(app.front_page() == Some(Page::Calendar), "the page stays");
    }
}

#[test]
fn the_palette_list_scrolls_and_the_hud_draws() {
    let (mut app, _rt) = app();
    let _ = app.perform(Action::OpenPalette);
    let seen = crate::testing::scroll(
        app.view(),
        iced::Size::new(1280.0, 800.0),
        iced::Point::new(640.0, 200.0),
    );
    assert!(
        seen.iter()
            .any(|m| matches!(m, Message::PaletteScrolled(_))),
        "{}",
        seen.len()
    );
    apply(&mut app, seen);
    app.hud.toggle();
    let _ = app.update(Message::Frame(Instant::now()));
    let mut ui = crate::testing::simulator(app.view());
    assert!(ui.snapshot(&theme::Look::DEFAULT.iced_theme()).is_ok());
}

fn app_on(db: &std::path::Path) -> (App, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (mut app, _boot) = App::boot(Config {
        paths: vec![],
        db: Some(db.to_owned()),
        bus: Bus::new(),
        agents: crate::testing::wiring(),
        pool: Pool::new(rt.handle().clone()),
        zone: mono_core::zone::LocalZone::utc(),
    });
    let _ = app.update(Message::WidthLoaded(layout::read_width(db)));
    (app, rt)
}

#[allow(
    clippy::float_cmp,
    reason = "pixel values are clamped or copied, never computed"
)]
#[test]
fn dragging_the_divider_clamps_and_writes_the_store_once_on_release() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("m.db");
    let (mut app, _rt) = app_on(&db);
    assert_eq!(app.sides.splitter.width(), layout::WORKSPACE_W);
    let x = |w: f32| Message::SplitterMoved(layout::PROJECTS_W + w);
    let _ = app.update(x(250.0));
    assert_eq!(app.sides.splitter.width(), layout::WORKSPACE_W);
    let _ = app.update(Message::SplitterPressed);
    let _ = app.update(x(layout::WORKSPACE_W));
    assert_eq!(app.sides.splitter.width(), layout::WORKSPACE_W);
    for w in [260.0, 255.0, 9000.0, -50.0, 270.0] {
        let moved = app.update(x(w));
        assert!(
            crate::testing::drain(moved).is_empty(),
            "no write per pixel"
        );
    }
    assert_eq!(app.sides.splitter.width(), 270.0);
    assert_eq!(layout::read_width(&db), None, "nothing written mid-drag");
    let released = crate::testing::drain(app.update(Message::SplitterReleased));
    for m in released {
        let _ = app.update(m);
    }
    assert_eq!(layout::read_width(&db), Some(270.0));
    let again = crate::testing::drain(app.update(Message::SplitterReleased));
    assert!(again.is_empty());
    let (restarted, _rt) = app_on(&db);
    assert_eq!(restarted.sides.splitter.width(), 270.0);
}

#[allow(
    clippy::float_cmp,
    reason = "pixel values are clamped or copied, never computed"
)]
#[test]
fn dragging_the_rail_divider_moves_only_the_rail_and_stores_its_own_row() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("m.db");
    let (mut app, _rt) = app_on(&db);
    assert_eq!(app.sides.rail_splitter.width(), layout::PROJECTS_W);
    let _ = app.update(Message::RailSplitterPressed);
    let _ = app.update(Message::SplitterMoved(layout::PROJECTS_W));
    for x in [200.0, 9000.0, -50.0, 230.0] {
        let moved = app.update(Message::SplitterMoved(x));
        assert!(
            crate::testing::drain(moved).is_empty(),
            "no write per pixel"
        );
    }
    assert_eq!(app.sides.rail_splitter.width(), 230.0);
    assert_eq!(
        app.sides.splitter.width(),
        layout::WORKSPACE_W,
        "not the pane"
    );
    assert_eq!(layout::read_rail_width(&db), None, "nothing mid-drag");
    for m in crate::testing::drain(app.update(Message::SplitterReleased)) {
        let _ = app.update(m);
    }
    assert_eq!(layout::read_rail_width(&db), Some(230.0));
    assert_eq!(
        layout::read_width(&db),
        None,
        "the workspace row is untouched"
    );
    assert!(crate::testing::drain(app.update(Message::SplitterReleased)).is_empty());
    let (mut restarted, _rt) = app_on(&db);
    let _ = restarted.update(Message::RailWidthLoaded(layout::read_rail_width(&db)));
    assert_eq!(restarted.sides.rail_splitter.width(), 230.0);
    let _ = restarted.update(Message::RailWidthLoaded(None));
    let _ = restarted.update(Message::RailWidthSaved(Err("disk".into())));
    let _ = restarted.update(Message::RailWidthSaved(Ok(())));
    assert_eq!(restarted.sides.rail_splitter.width(), 230.0);
}

#[allow(
    clippy::float_cmp,
    reason = "pixel values are clamped or copied, never computed"
)]
#[test]
fn the_divider_stops_at_the_minimum_and_the_pane_draws_there_with_either_font() {
    let (mut app, _rt, _ids) = with_projects(&["acme"]);
    let _ = app.update(Message::SplitterPressed);
    let _ = app.update(Message::SplitterMoved(500.0));
    for x in [300.0, 0.0, -400.0] {
        let _ = app.update(Message::SplitterMoved(x));
        assert!(app.sides.splitter.width() >= layout::WORKSPACE_MIN, "{x}");
    }
    assert_eq!(app.sides.splitter.width(), layout::WORKSPACE_MIN);
    let _ = app.update(Message::SplitterReleased);
    for ui in [13.0, 16.0] {
        app.look = Look {
            ui,
            mono: ui + 1.0,
            ..Look::DEFAULT
        };
        assert!(found(&app, "Sessions"), "{ui} px: the first tab is whole");
        let mut shot = wide(&app);
        assert!(shot.snapshot(&app.look.iced_theme()).is_ok());
    }
}

#[test]
fn a_rail_release_without_a_database_writes_nothing() {
    let (mut app, _rt) = app();
    let _ = app.update(Message::RailSplitterPressed);
    let _ = app.update(Message::SplitterMoved(100.0));
    let _ = app.update(Message::SplitterMoved(90.0));
    assert!(crate::testing::drain(app.update(Message::SplitterReleased)).is_empty());
    assert!((app.sides.rail_splitter.width() - (layout::PROJECTS_W - 10.0)).abs() < f32::EPSILON);
}

#[test]
fn the_rail_collapses_by_the_title_bar_toggle_and_its_key_and_the_toggle_reopens_it() {
    let (mut app, _rt, _ids) = with_projects(&["acme"]);
    let toggle = ph(Ui::SidebarSimple);
    assert!(found(&app, "Assistants"));
    let msgs = clicked(&app, &toggle);
    assert!(
        matches!(
            msgs.as_slice(),
            [Message::Run(Action::TogglePane(Pane::Rail))]
        ),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    assert!(!app.sides.panes.is_open(Pane::Rail));
    assert!(!found(&app, "Assistants"), "the rail is hidden");
    assert!(found(&app, &toggle), "the toggle stays in the title bar");
    let key = Message::Chord(
        Chord::ctrl_alt(Key::Char('p')),
        iced::event::Status::Ignored,
    );
    let _ = app.update(key.clone());
    assert!(app.sides.panes.is_open(Pane::Rail) && found(&app, "Assistants"));
    let _ = app.update(key);
    assert!(!app.sides.panes.is_open(Pane::Rail));
    let msgs = clicked(&app, "opening…");
    assert!(msgs.is_empty(), "plain text, not a button: {msgs:?}");
    let msgs = clicked(&app, &toggle);
    apply(&mut app, msgs);
    assert!(app.sides.panes.is_open(Pane::Rail));
}

#[test]
fn two_quick_releases_store_the_newer_width_whatever_order_the_writes_run() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("m.db");
    let (mut app, _rt) = app_on(&db);
    let from = layout::PROJECTS_W + layout::WORKSPACE_W;
    let mut writes = Vec::new();
    for to in [from - 20.0, from + 10.0] {
        let _ = app.update(Message::SplitterPressed);
        let _ = app.update(Message::SplitterMoved(from));
        let _ = app.update(Message::SplitterMoved(to));
        writes.push(app.update(Message::SplitterReleased));
    }
    let newer = writes.pop().unwrap();
    let older = writes.pop().unwrap();
    let _ = crate::testing::drain(newer);
    let _ = crate::testing::drain(older);
    assert_eq!(
        layout::read_width(&db),
        Some(270.0),
        "the newer release (260 + 10)"
    );
}

#[allow(
    clippy::float_cmp,
    reason = "pixel values are clamped or copied, never computed"
)]
#[test]
fn a_failed_width_write_is_logged_not_fatal_and_no_db_means_no_write() {
    let (mut app, _rt) = app();
    let _ = app.update(Message::SplitterPressed);
    let from = layout::PROJECTS_W + layout::WORKSPACE_W;
    let _ = app.update(Message::SplitterMoved(from));
    let _ = app.update(Message::SplitterMoved(from - 30.0));
    assert!(crate::testing::drain(app.update(Message::SplitterReleased)).is_empty());
    assert_eq!(app.sides.splitter.width(), 250.0);
    let _ = app.update(Message::WidthSaved(Err("disk".into())));
    let _ = app.update(Message::WidthSaved(Ok(())));
    let _ = app.update(Message::WidthLoaded(None));
    assert_eq!(
        app.sides.splitter.width(),
        250.0,
        "nothing stored changes nothing"
    );
}

#[test]
fn a_left_release_or_a_lost_focus_lets_go_of_a_drawn_secret() {
    use iced::mouse::{Button, Event};
    let id = window::Id::unique();
    let status = iced::event::Status::Captured;
    let up = |b| iced::Event::Mouse(Event::ButtonReleased(b));
    assert!(matches!(
        let_go_event(up(Button::Left), status, id),
        Some(crate::views::secrets::Msg::LetGo)
    ));
    assert!(matches!(
        let_go_event(iced::Event::Window(window::Event::Unfocused), status, id),
        Some(crate::views::secrets::Msg::LetGo)
    ));
    assert!(let_go_event(up(Button::Right), status, id).is_none());
    assert!(let_go_event(iced::Event::Window(window::Event::Focused), status, id).is_none());
}

#[test]
fn window_focus_reaches_the_app_and_pauses_motion() {
    let (mut app, _rt, _ids) = with_projects(&["a"]);
    let id = app.window_state.main.expect("booted with its window");
    let status = iced::event::Status::Ignored;
    let event = |e| chord_of(iced::Event::Window(e), status, id);
    assert!(matches!(
        event(window::Event::Unfocused),
        Some(Message::Focus(w, false)) if w == id
    ));
    assert!(matches!(
        event(window::Event::Focused),
        Some(Message::Focus(w, true)) if w == id
    ));
    assert!(
        !app.window_state.focused,
        "no motion until the window has focus"
    );
    let _ = app.update(Message::Focus(id, true));
    assert!(app.window_state.focused);
    let _ = app.update(Message::Focus(id, false));
    assert!(!app.window_state.focused);
    let _ = app.update(Message::Pressed);
    assert!(
        app.window_state.focused,
        "a press means the window has focus"
    );
    let _ = app.update(Message::Focus(id, false));
    let esc = Chord::plain(Key::Escape);
    let _ = app.update(Message::Chord(esc, iced::event::Status::Ignored));
    assert!(app.window_state.focused, "so does a key");
}

#[allow(
    clippy::float_cmp,
    reason = "pixel values are clamped or copied, never computed"
)]
#[test]
fn the_drag_events_map_to_splitter_messages_only_for_the_left_button() {
    use iced::mouse::{Button, Event};
    let id = window::Id::unique();
    let status = iced::event::Status::Ignored;
    let moved = iced::Event::Mouse(Event::CursorMoved {
        position: iced::Point::new(321.0, 5.0),
    });
    assert!(matches!(
        drag_event(moved, status, id),
        Some(Message::SplitterMoved(x)) if x == 321.0
    ));
    let up = |b| iced::Event::Mouse(Event::ButtonReleased(b));
    assert!(matches!(
        drag_event(up(Button::Left), status, id),
        Some(Message::SplitterReleased)
    ));
    assert!(drag_event(up(Button::Right), status, id).is_none());
    assert!(drag_event(iced::Event::Mouse(Event::CursorEntered), status, id).is_none());
}

#[test]
fn the_subscription_listens_for_the_mouse_only_while_dragging() {
    let (mut app, _rt, _ids) = with_projects(&["a"]);
    let _ = app.view();
    let _ = app.update(Message::SplitterPressed);
    assert!(app.sides.splitter.dragging());
    let _ = app.subscription();
    let _ = app.update(Message::SplitterReleased);
    assert!(!app.sides.splitter.dragging());
}

#[test]
fn show_ignored_is_one_choice_for_every_project_stored_once_and_read_at_start() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("m.db");
    let (mut app, _rt) = app_on(&db);
    assert!(app.code_prefs.show_ignored, "on by default");
    let off = Message::Project(
        RepoId::new(),
        repo::Msg::Model(repo_model::Msg::ShowIgnored(false)),
    );
    let tasks = app.update(off);
    assert!(!app.code_prefs.show_ignored);
    for m in crate::testing::drain(tasks) {
        let _ = app.update(m);
    }
    assert_eq!(layout::read_show_ignored(&db), Some(false));
    let _ = app.update(Message::IgnoredLoaded(layout::read_show_ignored(&db)));
    assert!(!app.code_prefs.show_ignored);
    let (mut again, _rt2) = app_on(&db);
    let _ = again.update(Message::IgnoredLoaded(layout::read_show_ignored(&db)));
    assert!(!again.code_prefs.show_ignored);
    let _ = again.update(Message::IgnoredLoaded(None));
    assert!(
        !again.code_prefs.show_ignored,
        "nothing stored changes nothing"
    );
    let _ = again.update(Message::IgnoredSaved(Err("disk".into())));
    let _ = again.update(Message::IgnoredSaved(Ok(())));
}

#[test]
fn the_wrap_button_asks_for_a_store_and_only_the_setting_applies_it() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("m.db");
    let (mut app, _rt) = app_on(&db);
    assert!(app.code_prefs.diff_wrap, "on by default");
    let id = RepoId::new();
    let off = repo_model::DiffMsg::Wrap {
        on: false,
        top: Some(3),
    };
    let _ = app.update(Message::Project(
        id,
        repo::Msg::Model(repo_model::Msg::DiffView(off)),
    ));
    assert!(
        app.code_prefs.diff_wrap,
        "the button does not apply it by itself"
    );
    assert_eq!(app.code_prefs.wrap_top, Some((id, 3)));
    let _ = app.follow_wrap_setting(true);
    assert!(
        app.code_prefs.diff_wrap,
        "an unchanged setting changes nothing"
    );
    assert_eq!(app.code_prefs.wrap_top, Some((id, 3)), "and keeps the row");
    let _ = app.follow_wrap_setting(false);
    assert!(!app.code_prefs.diff_wrap, "the stored setting applies");
    assert_eq!(app.code_prefs.wrap_top, None, "the row is used once");
}

#[test]
fn the_diff_wrap_setting_reaches_the_app_through_the_general_section() {
    let d = tempfile::tempdir().unwrap();
    let (mut app, _rt) = app_on(&d.path().join("m.db"));
    let general = mono_core::settings::GeneralSettings {
        glass_opacity: 70,
        editor: String::new(),
        theme: mono_core::settings::Theme::Stone,
        code_colours: mono_core::settings::CodeColours::Vivid,
        glass: false,
        ui_font_size: 13,
        mono_font_size: 12,
        trailing_newline: mono_core::settings::TrailingNewline::Keep,
        inline_blame: true,
        diff_layout: mono_core::settings::DiffLayout::Mirror,
        diff_wrap: false,
        soft_wrap: mono_core::settings::SoftWrap::EditorWidth,
        file_icons: mono_core::settings::FileIcons::Material,
        minimap: true,
        motion: true,
        terminal_copy: true,
    };
    let _ = app.update(Message::Settings(views::settings::Msg::General(general)));
    assert!(
        !app.code_prefs.diff_wrap,
        "scrolls sideways without restart"
    );
}

#[test]
fn every_open_project_and_one_opened_later_follow_the_wrap_choice() {
    let (mut app, _rt, ids) = with_projects(&["a", "b", "c"]);
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[0])));
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[1])));
    let off = repo_model::DiffMsg::Wrap {
        on: false,
        top: Some(2),
    };
    let _ = app.update(Message::Project(
        ids[0],
        repo::Msg::Model(repo_model::Msg::DiffView(off)),
    ));
    let _ = app.follow_wrap_setting(false);
    assert!(!app.projects[&ids[0]].model.diff_state.wraps());
    assert!(!app.projects[&ids[1]].model.diff_state.wraps());
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[2])));
    assert!(
        !app.projects[&ids[2]].model.diff_state.wraps(),
        "opened later"
    );
}

#[test]
fn a_project_opened_later_follows_the_choice() {
    let (mut app, _rt, ids) = with_projects(&["a", "b"]);
    let _ = app.update(Message::Project(
        ids[0],
        repo::Msg::Model(repo_model::Msg::ShowIgnored(false)),
    ));
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[1])));
    let v = &app.projects[&ids[1]];
    assert!(!v.model.explorer.show_ignored);
    assert!(!app.projects[&ids[0]].model.explorer.show_ignored);
}

#[test]
fn group_chords_split_focus_move_and_close() {
    use mono_core::layout::splits::Dir;
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    let v = project(&mut app, ids[0]);
    v.model = loaded();
    v.model.tabs.open(Tab::File("README.md".into()));
    let groups = |app: &mut App| -> Vec<Vec<Tab>> {
        project(app, ids[0])
            .model
            .tabs
            .layout()
            .groups()
            .iter()
            .map(|g| g.tabs.clone())
            .collect()
    };
    let chord = |ctrl, shift, alt, key| {
        Message::Chord(
            Chord {
                ctrl,
                shift,
                alt,
                key,
            },
            iced::event::Status::Ignored,
        )
    };
    let _ = app.update(chord(true, false, false, Key::Char('\\')));
    assert_eq!(groups(&mut app).len(), 2);
    assert!(found(&app, "README.md"));
    let right = project(&mut app, ids[0]).model.tabs.focus_group();
    let _ = app.update(chord(true, false, true, Key::Left));
    assert_ne!(project(&mut app, ids[0]).model.tabs.focus_group(), right);
    let _ = app.update(chord(true, true, false, Key::Right));
    assert_eq!(project(&mut app, ids[0]).model.tabs.focus_group(), right);
    let _ = app.update(chord(true, true, false, Key::Char('\\')));
    let n = groups(&mut app).len();
    let _ = app.update(chord(true, true, false, Key::Char('w')));
    assert_eq!(groups(&mut app).len(), n - 1);
    let _ = app.update(Message::Chord(
        Chord::ctrl_shift(Key::Char('p')),
        iced::event::Status::Ignored,
    ));
    let _ = app.update(Message::PaletteInput("split right".into()));
    assert!(found(&app, "Split right"));
    let _ = Dir::Up;
}

#[test]
fn every_group_draws_its_tabs_and_a_press_focuses_it() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    let v = project(&mut app, ids[0]);
    v.model = loaded();
    v.model.workspace = WorkspaceTab::Sessions;
    v.model.tabs.open(Tab::File("README.md".into()));
    let _ = v.split(crate::tabs::SplitAct::Split(Axis::Row));
    v.model.tabs.open(Tab::File("other.md".into()));
    assert!(found(&app, "other.md") && found(&app, "README.md"));
    let msgs = clicked(&app, "letters.txt");
    assert!(
        matches!(
            msgs.as_slice(),
            [Message::Project(
                _,
                repo::Msg::Model(repo_model::Msg::Split(SplitAct::Press { group: 0, .. }))
            )]
        ),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    assert_eq!(project(&mut app, ids[0]).model.tabs.focus_group(), 0);
    let _ = app.perform(Action::OpenPage(Page::Board));
    assert!(found(&app, "Board"));
}

#[test]
fn the_main_panes_dividers_and_tab_drops_reach_the_project() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    let v = project(&mut app, ids[0]);
    v.model = loaded();
    v.model.workspace = WorkspaceTab::Sessions;
    let _ = v.split(SplitAct::Split(Axis::Row));
    let press = iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left));
    let release = iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
        iced::mouse::Button::Left,
    ));
    let moved = |x: f32| {
        iced::Event::Mouse(iced::mouse::Event::CursorMoved {
            position: iced::Point::new(x, 300.0),
        })
    };
    let is_resize = |m: &Message| {
        matches!(
            m,
            Message::Project(
                _,
                repo::Msg::Model(repo_model::Msg::Split(SplitAct::Resize { .. }))
            )
        )
    };
    let mut ui = crate::testing::simulator(app.view());
    for x in (400..1000).step_by(2) {
        #[allow(clippy::cast_precision_loss, reason = "small pixel values")]
        let x = x as f32;
        ui.point_at(iced::Point::new(x, 300.0));
        ui.simulate([press.clone(), moved(x + 30.0), release.clone()]);
    }
    let msgs: Vec<Message> = ui.into_messages().collect();
    assert!(msgs.iter().any(is_resize), "no divider found");
    let id = ids[0];
    let _ = app.update(Message::Project(
        id,
        repo_model::Msg::Split(SplitAct::Press { group: 0, ix: 0 }).into(),
    ));
    let mut ui = crate::testing::simulator(app.view());
    ui.point_at(iced::Point::new(700.0, 300.0));
    ui.simulate([release]);
    assert!(
        ui.into_messages().any(|m| matches!(
            m,
            Message::Project(
                _,
                repo::Msg::Model(repo_model::Msg::Split(SplitAct::Drop(None)))
            )
        )),
        "the drag ends"
    );
}

#[test]
fn tabs_keep_their_width_cut_titles_in_the_middle_and_close_on_a_square() {
    use crate::tabs::{TAB_MAX, TAB_MIN, close_rect, tab_height};
    let l = theme::Look::DEFAULT;
    let item = |name: &str, on: bool| TabItem {
        tab: Tab::File(format!("src/{name}")),
        slot: NOWHERE,
        icon: crate::tabs::TabIcon::File(crate::icons::Icon::Rust),
        dirty: false,
        preview: false,
        hovered: false,
        hits: None,
        label: None,
        on,
        press: Message::FocusPanel,
        close: Message::ClosePage(Page::Board),
    };
    let long = "a_rather_long_name_that_will_never_fit_in_one_tab.rs";
    let items = vec![item(long, true), item("b.rs", false)];
    let widths = strip::widths(l, &items);
    assert_eq!(widths, [TAB_MAX, TAB_MIN], "clamped, never squeezed");
    let el = strip::strip(l, &items, None, 0.0, None);
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(200.0, 60.0),
        el,
    );
    assert!(ui.find(long).is_err(), "cut");
    assert!(
        ui.find("b.rs").is_ok(),
        "the strip scrolls; nothing is squeezed"
    );
    let h = tab_height(l);
    let hit = close_rect(TAB_MAX, h - 2.0);
    let at = crate::kit::block::inset(l);
    let press = |ui: &mut iced_test::Simulator<'_, Message>, x: f32, y: f32| {
        ui.point_at(iced::Point::new(x, y));
        ui.simulate([
            iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)),
            iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                iced::mouse::Button::Left,
            )),
        ]);
    };
    let wide = |items: Vec<TabItem>| {
        iced_test::Simulator::with_size(
            crate::testing::settings(),
            iced::Size::new(600.0, 60.0),
            strip::strip(l, &items, None, 0.0, None),
        )
    };
    let mut ui = wide(vec![item(long, true)]);
    press(&mut ui, at + hit.x + 1.0, at + 2.0 + hit.y + 1.0);
    let msgs: Vec<Message> = ui.into_messages().collect();
    assert!(
        msgs.iter()
            .any(|m| matches!(m, Message::ClosePage(Page::Board))),
        "{msgs:?}"
    );
    let mut ui = wide(vec![item(long, true)]);
    press(&mut ui, at + hit.x - 4.0, at + h / 2.0);
    let msgs: Vec<Message> = ui.into_messages().collect();
    assert!(
        msgs.iter().any(|m| matches!(m, Message::FocusPanel))
            && !msgs.iter().any(|m| matches!(m, Message::ClosePage(_))),
        "{msgs:?}"
    );
    let mut ui = wide(vec![item("c.rs", false)]);
    ui.point_at(iced::Point::new(20.0, h / 2.0));
    ui.simulate([iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
        iced::mouse::Button::Middle,
    ))]);
    assert!(
        ui.into_messages()
            .any(|m| matches!(m, Message::ClosePage(Page::Board)))
    );
}

#[test]
fn the_close_cell_shows_a_cross_a_dot_or_nothing() {
    use strip::Mark::{Close, Dot, Empty};
    let item = |on, dirty, hovered| TabItem {
        tab: Tab::File("a.rs".into()),
        slot: NOWHERE,
        icon: crate::tabs::TabIcon::File(crate::icons::Icon::File),
        dirty,
        preview: false,
        hovered,
        hits: None,
        label: None,
        on,
        press: Message::FocusPanel,
        close: Message::FocusPanel,
    };
    assert_eq!(
        strip::close_mark(&item(true, false, false)),
        Close,
        "active"
    );
    assert_eq!(
        strip::close_mark(&item(false, false, true)),
        Close,
        "hovered"
    );
    assert_eq!(
        strip::close_mark(&item(false, false, false)),
        Empty,
        "neither"
    );
    assert_eq!(strip::close_mark(&item(true, true, false)), Dot, "unsaved");
    assert_eq!(strip::close_mark(&item(false, true, false)), Dot);
    assert_eq!(
        strip::close_mark(&item(true, true, true)),
        Close,
        "until hovered"
    );
}

#[test]
fn the_strip_menus_offer_their_rows_and_disable_what_is_not_there() {
    use crate::widgets::menu::Item;
    let rows = |kind| {
        strip::items(kind)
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
    let plus = rows(strip::StripKind::Plus);
    let names: Vec<(&str, bool)> = plus.iter().map(|(l, e, _)| (l.as_str(), *e)).collect();
    assert_eq!(
        names,
        [
            ("New File", true),
            ("Open File", true),
            ("Search Project", true),
            ("New Terminal", true)
        ]
    );
    assert_eq!(
        plus[0].2.as_deref(),
        Some(crate::keymap::keys("Ctrl+N").as_str())
    );
    assert_eq!(
        plus[1].2.as_deref(),
        Some(crate::keymap::keys("Ctrl+O").as_str())
    );
    assert_eq!(
        plus[2].2.as_deref(),
        Some(crate::keymap::keys("Ctrl+Shift+F").as_str())
    );
    assert_eq!(plus[3].2, None);
    let split = rows(strip::StripKind::Split);
    let names: Vec<&str> = split.iter().map(|(l, _, _)| l.as_str()).collect();
    assert_eq!(
        names,
        ["Split Right", "Split Left", "Split Up", "Split Down"]
    );
    assert!(split.iter().all(|(_, e, _)| *e));
}

#[test]
fn a_lagged_bus_asks_every_open_project_for_its_latest_snapshot() {
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    project(&mut app, ids[0]).model = loaded();
    let msgs = crate::testing::drain(app.update(Message::BusLagged(4)));
    assert!(msgs.is_empty());
}

fn with_file(rel: &str, dirty: bool) -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, ids) = with_projects(&["acme"]);
    let v = project(&mut app, ids[0]);
    v.model = loaded();
    v.model.workspace = WorkspaceTab::Sessions;
    let _ = v.apply(repo_model::Msg::OpenAt(rel.into(), 1));
    let _ = v.apply(repo_model::Msg::DocLoaded(
        rel.into(),
        Ok(Arc::new(crate::testing::editor_model(rel, "a\n"))),
    ));
    if dirty {
        let _ = v.apply(repo_model::Msg::Edit {
            group: 0,
            rel: rel.into(),
            input: repo_model::EditorInput {
                input: repo_model::Input::Command(mono_core::editor::Command::Type("x".into())),
                rows: 10,
                cols: 40,
            },
        });
    }
    (app, rt, ids[0])
}

fn ctrl_g(status: iced::event::Status) -> Option<Message> {
    let key = keyboard::Key::Character("g".into());
    chord_of(
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyG),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::COMMAND,
            text: None,
            repeat: false,
        }),
        status,
        window::Id::unique(),
    )
}

#[test]
fn ctrl_g_is_go_to_line_in_the_editor_and_the_history_elsewhere() {
    assert!(ctrl_g(iced::event::Status::Captured).is_none());
    let Some(Message::Chord(c, iced::event::Status::Ignored)) =
        ctrl_g(iced::event::Status::Ignored)
    else {
        panic!("no chord");
    };
    assert_eq!(keymap::action_for(&c), Some(Action::HistoryHead));
    let Some(Message::Chord(w, iced::event::Status::Ignored)) =
        pressed("w", keyboard::key::Code::KeyW)
    else {
        panic!()
    };
    assert!(!keymap::editor_takes(&w));
    let shift = chord_of(
        iced::Event::Keyboard(keyboard::Event::ModifiersChanged(
            keyboard::Modifiers::SHIFT,
        )),
        iced::event::Status::Ignored,
        window::Id::unique(),
    );
    assert!(matches!(shift, Some(Message::Modifiers(m)) if m.shift()));
}

#[test]
fn the_status_bar_shows_the_focused_editors_segments_and_a_picker() {
    let (mut app, _rt, id) = with_file("a.txt", false);
    for want in ["Ln 1, Col 1", "Spaces: 4", "UTF-8", "LF", "Plain Text"] {
        assert!(found(&app, want), "{want}");
    }
    let msgs = clicked(&app, "LF");
    apply(&mut app, msgs);
    assert!(
        found(&app, "•") && found(&app, "CRLF"),
        "the current one is marked"
    );
    let msgs = clicked(&app, "CRLF");
    apply(&mut app, msgs);
    assert!(
        found(&app, "CRLF") && !found(&app, "•"),
        "the picker closed"
    );
    let msgs = clicked(&app, "CRLF");
    apply(&mut app, msgs);
    for k in [Key::Down, Key::Enter] {
        let _ = app.update(Message::Chord(
            Chord {
                ctrl: false,
                shift: false,
                alt: false,
                key: k,
            },
            iced::event::Status::Ignored,
        ));
    }
    assert!(!found(&app, "•"));
    assert_eq!(
        project(&mut app, id)
            .model
            .editors
            .model("a.txt")
            .unwrap()
            .line_ending_name(),
        "LF"
    );
    let key = project(&mut app, id)
        .model
        .diff_state
        .selection
        .clone()
        .unwrap();
    let _ = app.update(Message::Project(
        id,
        repo_model::Msg::FocusTab(Tab::Diff(key)).into(),
    ));
    assert!(!found(&app, "Ln 1, Col 1"));
}

#[test]
fn a_preview_tab_of_a_dirty_buffer_shows_the_dot() {
    let (mut app, _rt, id) = with_file("a.md", true);
    chord(&mut app, Chord::ctrl_shift(Key::Char('v')));
    let m = &project(&mut app, id).model;
    assert_eq!(m.tabs.active(), Some(&Tab::Preview("a.md".into())));
    assert!(dotted(&app), "the dot is on the preview's cell");
}

#[test]
fn a_dirty_tab_shows_a_dot_until_hovered_and_closing_it_asks() {
    let (mut app, _rt, id) = with_file("a.txt", true);
    assert!(dotted(&app));
    let a = Tab::File("a.txt".into());
    let at = slot_of(&mut app, id, &a);
    let _ = app.update(Message::TabHover(at, a.clone(), true));
    assert!(!dotted(&app), "× on hover");
    let b = strip::TabSlot {
        ix: at.ix + 1,
        ..at
    };
    let _ = app.update(Message::TabHover(b, Tab::File("b.txt".into()), false));
    assert!(!dotted(&app), "still × on hover");
    let _ = app.update(Message::TabHover(at, a, false));
    assert!(dotted(&app), "the dot is back");
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('w')),
        iced::event::Status::Ignored,
    ));
    assert!(found(&app, "Save changes to a.txt?"));
    let msgs = clicked(&app, "Cancel");
    apply(&mut app, msgs);
    assert!(!found(&app, "Save changes to a.txt?"));
    assert!(
        project(&mut app, id)
            .model
            .tabs
            .shows(&Tab::File("a.txt".into()))
    );
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('w')),
        iced::event::Status::Ignored,
    ));
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Escape),
        iced::event::Status::Ignored,
    ));
    assert!(project(&mut app, id).model.ask.is_none());
}

#[test]
fn quitting_with_unsaved_edits_asks_first() {
    let (mut app, _rt, _) = with_file("a.txt", false);
    let _ = app.update(Message::CloseRequested);
    assert!(app.window_state.quit.is_none());
    let (mut app, _rt, _) = with_file("a.txt", true);
    let _ = app.update(Message::CloseRequested);
    assert_eq!(app.window_state.quit, Some(false));
    assert!(found(&app, "Save changes to a.txt?"));
    assert!(wide(&app).snapshot(&iced::Theme::Dark).is_ok());
    let _ = app.update(Message::CloseRequested);
    assert_eq!(app.window_state.quit, Some(false), "asked once");
    let msgs = clicked(&app, "Cancel");
    apply(&mut app, msgs);
    assert!(app.window_state.quit.is_none());
    let _ = app.update(Message::CloseRequested);
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Escape),
        iced::event::Status::Ignored,
    ));
    assert!(app.window_state.quit.is_none());
    let _ = app.update(Message::CloseRequested);
    let seen = pump(&mut app, |a| {
        a.update(Message::QuitAnswer(repo_model::Answer::Save))
    });
    assert!(
        seen.iter().any(|m| matches!(
            m,
            Message::Project(_, repo::Msg::Model(repo_model::Msg::Saved(..)))
        )),
        "{seen:?}"
    );
    assert_eq!(app.window_state.quit, Some(false), "the buttons are back");
    assert!(found(&app, "Don't save"));
    let _ = app.update(Message::QuitAnswer(repo_model::Answer::Discard));
}

#[test]
fn shift_enter_in_the_find_field_steps_back() {
    let (mut app, _rt, id) = with_file("a.txt", false);
    {
        let v = project(&mut app, id);
        let _ = v.apply(repo_model::Msg::Bar {
            group: 0,
            act: repo_model::BarAct::Open(repo_model::BarKind::Find),
        });
    }
    let bar = |act| Message::Project(id, repo_model::Msg::Bar { group: 0, act }.into());
    let _ = app.update(bar(repo_model::BarAct::Query("a".into())));
    let found = {
        let v = project(&mut app, id);
        let doc = v.model.editors.model("a.txt").unwrap();
        Arc::new(doc.find_job(v.model.editors.bars[&0].query.clone()).run())
    };
    let _ = app.update(Message::Project(
        id,
        repo_model::Msg::Found {
            group: 0,
            rel: "a.txt".into(),
            found,
        }
        .into(),
    ));
    let sel = |app: &mut App| {
        let v = project(app, id);
        v.model
            .editors
            .model("a.txt")
            .unwrap()
            .doc()
            .selection()
            .range()
    };
    let _ = app.update(Message::Modifiers(keyboard::Modifiers::SHIFT));
    assert_eq!(app.window_state.modifiers, keyboard::Modifiers::SHIFT);
    let _ = app.update(bar(repo_model::BarAct::Step { back: false }));
    assert_eq!(sel(&mut app), 0..1, "the arrow is not flipped");
    let _ = app.update(bar(repo_model::BarAct::Submit));
    assert_eq!(sel(&mut app), 0..1, "wrapped back onto the only match");
    let _ = app.update(Message::Modifiers(keyboard::Modifiers::empty()));
    let _ = app.update(bar(repo_model::BarAct::Submit));
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Escape),
        iced::event::Status::Ignored,
    ));
    assert!(project(&mut app, id).model.editors.bars.is_empty());
}

#[test]
fn the_trailing_newline_setting_reaches_every_project() {
    let (mut app, _rt, id) = with_file("a.txt", false);
    let general = mono_core::settings::GeneralSettings {
        glass_opacity: 70,
        editor: String::new(),
        theme: mono_core::settings::Theme::Stone,
        code_colours: mono_core::settings::CodeColours::Vivid,
        glass: false,
        ui_font_size: 13,
        mono_font_size: 12,
        trailing_newline: mono_core::settings::TrailingNewline::Strip,
        inline_blame: true,
        diff_layout: mono_core::settings::DiffLayout::Mirror,
        diff_wrap: true,
        soft_wrap: mono_core::settings::SoftWrap::None,
        file_icons: mono_core::settings::FileIcons::Material,
        minimap: true,
        motion: true,
        terminal_copy: true,
    };
    let _ = app.update(Message::Settings(views::settings::Msg::General(general)));
    assert_eq!(
        project(&mut app, id).model.editors.trailing,
        mono_core::settings::TrailingNewline::Strip
    );
    assert_eq!(
        app.code_prefs.trailing,
        mono_core::settings::TrailingNewline::Strip
    );
}

#[test]
fn the_inline_blame_setting_reaches_every_project() {
    let (mut app, _rt, id) = with_file("a.txt", false);
    assert!(
        project(&mut app, id).model.editors.blames.enabled,
        "on by default"
    );
    let general = |on| mono_core::settings::GeneralSettings {
        glass_opacity: 70,
        editor: String::new(),
        theme: mono_core::settings::Theme::Stone,
        code_colours: mono_core::settings::CodeColours::Vivid,
        glass: false,
        ui_font_size: 13,
        mono_font_size: 12,
        trailing_newline: mono_core::settings::TrailingNewline::Keep,
        inline_blame: on,
        diff_layout: mono_core::settings::DiffLayout::Mirror,
        diff_wrap: true,
        soft_wrap: mono_core::settings::SoftWrap::None,
        file_icons: mono_core::settings::FileIcons::Material,
        minimap: true,
        motion: true,
        terminal_copy: true,
    };
    let _ = app.update(Message::Settings(views::settings::Msg::General(general(
        false,
    ))));
    assert!(!project(&mut app, id).model.editors.blames.enabled);
    assert!(!app.code_prefs.inline_blame);
    let _ = app.update(Message::Settings(views::settings::Msg::General(general(
        true,
    ))));
    assert!(project(&mut app, id).model.editors.blames.enabled);
}

#[test]
fn the_soft_wrap_setting_reaches_new_tabs_of_every_project() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    let id = ids[0];
    assert!(app.code_prefs.soft_wrap, "editor_width by default");
    assert!(project(&mut app, id).model.editors.soft_wrap);
    let general = mono_core::settings::GeneralSettings {
        glass_opacity: 70,
        editor: String::new(),
        theme: mono_core::settings::Theme::Stone,
        code_colours: mono_core::settings::CodeColours::Vivid,
        glass: false,
        ui_font_size: 13,
        mono_font_size: 12,
        trailing_newline: mono_core::settings::TrailingNewline::Keep,
        inline_blame: true,
        diff_layout: mono_core::settings::DiffLayout::Mirror,
        diff_wrap: true,
        soft_wrap: mono_core::settings::SoftWrap::None,
        file_icons: mono_core::settings::FileIcons::Material,
        minimap: true,
        motion: true,
        terminal_copy: true,
    };
    let _ = app.update(Message::Settings(views::settings::Msg::General(general)));
    assert!(!app.code_prefs.soft_wrap);
    assert!(!project(&mut app, id).model.editors.soft_wrap);
}

#[test]
fn the_diff_layout_setting_reaches_every_project() {
    use crate::views::repo::diff::Mode;
    let (mut app, _rt, id) = with_file("a.txt", false);
    assert_eq!(
        project(&mut app, id).model.diff_state.diff_tabs.default,
        Mode::Mirror
    );
    let general = mono_core::settings::GeneralSettings {
        glass_opacity: 70,
        editor: String::new(),
        theme: mono_core::settings::Theme::Stone,
        code_colours: mono_core::settings::CodeColours::Vivid,
        glass: false,
        ui_font_size: 13,
        mono_font_size: 12,
        trailing_newline: mono_core::settings::TrailingNewline::Keep,
        inline_blame: true,
        diff_layout: mono_core::settings::DiffLayout::Stacked,
        diff_wrap: true,
        soft_wrap: mono_core::settings::SoftWrap::None,
        file_icons: mono_core::settings::FileIcons::Material,
        minimap: true,
        motion: true,
        terminal_copy: true,
    };
    let _ = app.update(Message::Settings(views::settings::Msg::General(general)));
    assert_eq!(
        project(&mut app, id).model.diff_state.diff_tabs.default,
        Mode::Stacked
    );
    assert_eq!(
        app.code_prefs.diff_layout,
        mono_core::settings::DiffLayout::Stacked
    );
}

#[test]
fn the_settings_carry_the_icon_font_and_close_requests_are_messages() {
    let s = settings();
    assert!(s.fonts.iter().any(|f| f.as_ref() == crate::icons::FONT));
    assert_eq!(s.default_font, theme::ui_font());
    assert!(!window_settings(false).exit_on_close_request);
}

#[test]
fn editors_give_up_the_keyboard_while_a_question_or_picker_is_open() {
    let (mut app, _rt, id) = with_file("a.txt", true);
    assert!(app.editor_keys());
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('w')),
        iced::event::Status::Ignored,
    ));
    assert!(!app.editor_keys(), "the save question is open");
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Escape),
        iced::event::Status::Ignored,
    ));
    assert!(app.editor_keys());
    let _ = app.update(Message::Project(
        id,
        repo_model::Msg::Segment(repo_model::Segment::Indent).into(),
    ));
    assert!(!app.editor_keys(), "a picker is open");
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Escape),
        iced::event::Status::Ignored,
    ));
    let _ = app.update(Message::CloseRequested);
    assert!(!app.editor_keys(), "the quit question is open");
}

use crate::views::projects::menu::{Act, Target};
use crate::widgets::menu::Msg as RowMsg;

fn rail_msg(m: projects::model::Msg) -> Message {
    Message::Rail(m.into())
}

fn open_menu(app: &mut App, id: RepoId) {
    let _ = app.update(rail_msg(projects::model::Msg::OpenMenu {
        target: Target::Project(id),
        at: (40.0, 60.0),
    }));
    assert!(app.rail.model.menu().is_some());
}

fn press_row(app: &mut App, act: Act) -> Vec<Message> {
    pump(app, |a| {
        a.update(rail_msg(projects::model::Msg::Menu(RowMsg::Act(act))))
    })
}

fn key(k: Key) -> Message {
    Message::Chord(
        Chord {
            ctrl: false,
            shift: false,
            alt: false,
            key: k,
        },
        iced::event::Status::Ignored,
    )
}

#[test]
fn archiving_the_shown_project_stops_its_watcher_and_shows_the_next_one() {
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    assert!(app.projects.contains_key(&ids[0]));
    open_menu(&mut app, ids[0]);
    let seen = press_row(&mut app, Act::Archive);
    assert!(
        seen.iter()
            .any(|m| matches!(m, Message::Rail(projects::Msg::Stop(i)) if *i == ids[0])),
        "{seen:?}"
    );
    assert!(
        !app.projects.contains_key(&ids[0]),
        "its open state is gone"
    );
    assert_eq!(app.rail.model.selected(), Some(ids[1]));
    assert!(app.projects.contains_key(&ids[1]), "the next one is open");
    let _ = app.update(Message::Rail(projects::Msg::Stop(ids[0])));
}

#[test]
fn a_project_with_unsaved_files_is_neither_archived_nor_deleted() {
    let (mut app, _rt, id) = with_file("a.txt", true);
    for act in [Act::Archive, Act::Delete] {
        open_menu(&mut app, id);
        press_row(&mut app, act);
        assert!(app.projects.contains_key(&id), "still open");
        assert!(app.rail.model.confirming().is_none());
        assert_eq!(app.rail.model.notice(), Some("Save or close first: a.txt"));
    }
}

#[test]
fn delete_asks_naming_the_path_then_stops_the_project_on_yes() {
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    open_menu(&mut app, ids[0]);
    press_row(&mut app, Act::Delete);
    assert!(found(&app, "Delete acme?") && found(&app, "/nonexistent/acme"));
    assert!(found(
        &app,
        "The project leaves Monochrome with its settings. The directory is not touched."
    ));
    assert!(app.projects.contains_key(&ids[0]), "nothing happened yet");
    let msgs = clicked(&app, "Cancel");
    apply(&mut app, msgs);
    assert!(!found(&app, "Delete acme?") && app.projects.contains_key(&ids[0]));
    open_menu(&mut app, ids[0]);
    press_row(&mut app, Act::Delete);
    let seen = pump(&mut app, |a| {
        a.update(rail_msg(projects::model::Msg::DeleteAnswer(true)))
    });
    assert!(
        seen.iter()
            .any(|m| matches!(m, Message::Rail(projects::Msg::Stop(i)) if *i == ids[0]))
    );
    assert!(!app.projects.contains_key(&ids[0]));
}

#[test]
fn notification_settings_open_the_overlay_on_that_section() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    open_menu(&mut app, ids[0]);
    let t = app.update(rail_msg(projects::model::Msg::Menu(RowMsg::Act(
        Act::Notifications,
    ))));
    let asked = crate::testing::drain(t);
    assert!(matches!(
        asked.as_slice(),
        [Message::Rail(projects::Msg::Notifications(i))] if *i == ids[0]
    ));
    for m in asked {
        let _ = app.update(m);
    }
    assert_eq!(app.overlay, Some(Overlay::Settings));
    assert_eq!(app.settings.model.query(), "Notifications");
}

#[test]
fn project_settings_open_repositories_with_that_project_selected() {
    use mono_core::domain::{Repo, RepoMeta};
    use mono_core::settings::Settings;
    use mono_core::store::{Store, repos};
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    let store = Store::open_in_memory().unwrap();
    for (id, name) in [(ids[0], "acme"), (ids[1], "beta")] {
        let repo = Repo {
            id,
            path: format!("/srv/{name}").into(),
            name: name.into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: RepoMeta::default(),
        };
        repos::insert(store.conn(), &repo).unwrap();
    }
    let _ = app.update(Message::Run(Action::OpenSettings));
    let settings = Settings::new(store);
    let overview = settings.overview().unwrap();
    let _ = app.update(Message::Settings(views::settings::Msg::Fetched {
        job: 1,
        result: Ok((
            views::settings::SettingsRef(std::sync::Arc::new(settings)),
            overview,
        )),
    }));
    assert_eq!(app.settings.model.selected_repo(), Some(ids[0]));
    let _ = app.update(Message::Run(Action::CloseOverlay));
    open_menu(&mut app, ids[1]);
    let t = app.update(rail_msg(projects::model::Msg::Menu(RowMsg::Act(
        Act::ProjectSettings,
    ))));
    let asked = crate::testing::drain(t);
    assert!(matches!(
        asked.as_slice(),
        [Message::Rail(projects::Msg::ProjectSettings(i))] if *i == ids[1]
    ));
    for m in asked {
        let _ = app.update(m);
    }
    assert_eq!(app.overlay, Some(Overlay::Settings));
    assert_eq!(app.settings.model.query(), "Repositories");
    assert_eq!(app.settings.model.selected_repo(), Some(ids[1]));
}

#[test]
fn the_rail_menu_takes_the_arrows_enter_and_esc_before_the_keymap() {
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    open_menu(&mut app, ids[1]);
    let _ = app.update(key(Key::Down));
    assert_eq!(
        app.rail.model.menu().map(|m| m.nav.path().to_vec()),
        Some(vec![1]),
        "the first pressable row, after the header"
    );
    let _ = app.update(key(Key::Escape));
    assert!(app.rail.model.menu().is_none());
    assert_eq!(app.overlay, None);
    open_menu(&mut app, ids[1]);
    let _ = app.update(key(Key::Down));
    let task = app.update(key(Key::Enter));
    assert!(app.rail.model.menu().is_none());
    drop(task);
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('p')),
        iced::event::Status::Ignored,
    ));
    assert_eq!(app.overlay, Some(Overlay::Palette));
    let _ = app.update(key(Key::Escape));
    assert_eq!(app.overlay, None);
    open_menu(&mut app, ids[1]);
    press_row(&mut app, Act::Delete);
    assert!(app.rail.takes_keys());
    let _ = app.update(key(Key::Escape));
    assert!(!app.rail.takes_keys());
}

#[test]
fn the_menu_draws_over_the_window_and_a_press_outside_closes_it() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    open_menu(&mut app, ids[0]);
    assert!(found(&app, "Pin project") && found(&app, "Delete…"));
    let mut ui = wide(&app);
    ui.point_at(iced::Point::new(1500.0, 900.0));
    ui.simulate(iced_test::simulator::click());
    let msgs: Vec<Message> = ui.into_messages().collect();
    apply(&mut app, msgs);
    assert!(app.rail.model.menu().is_none());
}

#[test]
fn a_project_background_shows_behind_the_empty_panes_hint() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    let mut reg = Registry::default();
    reg.ungrouped.push(Project {
        id: ids[0],
        name: "acme".into(),
        path: "/nonexistent/acme".into(),
        meta: mono_core::domain::RepoMeta {
            background_path: Some("/img/b.png".into()),
            ..Default::default()
        },
    });
    let _ = app.update(rail_msg(projects::model::Msg::Reload));
    let _ = app.update(rail_msg(projects::model::Msg::Loaded {
        job: 2,
        result: Ok(Loaded { ..Loaded::of(reg) }),
    }));
    let pix = Arc::new(crate::widgets::pixmap::Pixmap::glyph(
        &crate::glyphs::folder(),
        theme::TEXT_MUTED,
    ));
    let _ = app.update(rail_msg(projects::model::Msg::BackgroundRead {
        id: ids[0],
        path: "/img/b.png".into(),
        result: Ok(pix),
    }));
    assert!(app.rail.model.background().is_some());
    let mut ui = wide(&app);
    assert!(ui.snapshot(&app.look.iced_theme()).is_ok());
}

#[test]
fn stopping_a_project_ends_its_watcher_and_no_event_follows_a_touched_file() {
    let dir = crate::testing::temp_repo();
    let (mut app, _rt, id) = with_real_repo(dir.path());
    let probe = project(&mut app, id).session_probe().expect("a session");
    let mut rx = app.bus.0.subscribe();
    let (tx, events) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(e) = rx.blocking_recv() {
            if tx.send(e).is_err() {
                break;
            }
        }
    });
    let changed = |events: &std::sync::mpsc::Receiver<Event>, wait: u64| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(wait);
        while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
            if let Ok(Event::RepoChanged { .. }) = events.recv_timeout(left) {
                return true;
            }
        }
        false
    };
    crate::testing::put(dir.path().join("repo/b.txt"), "b\n");
    assert!(changed(&events, 20), "no event from the open project");
    let seen = pump(&mut app, |a| {
        a.update(Message::Rail(projects::Msg::Stop(id)))
    });
    assert!(seen.is_empty(), "{seen:?}");
    assert!(!app.projects.contains_key(&id));
    assert!(
        probe.upgrade().is_none(),
        "the session outlived the pool's drop"
    );
    crate::testing::put(dir.path().join("repo/c.txt"), "c\n");
    assert!(!changed(&events, 2), "an event came after the stop");
}

#[test]
fn a_session_that_arrives_for_a_project_no_longer_open_is_dropped_in_the_pool() {
    let dir = crate::testing::temp_repo();
    let git = mono_git::run::Git::locate().unwrap();
    let session =
        repo::jobs::start(&dir.path().join("repo"), Bus::new(), None, None, git, None).unwrap();
    let probe = Arc::downgrade(&session.0);
    let (mut app, _rt, _ids) = with_projects(&["acme"]);
    let gone = RepoId::new();
    let seen = pump(&mut app, |a| {
        a.update(Message::Project(gone, repo::Msg::Started(Ok(session))))
    });
    assert!(seen.is_empty());
    assert!(probe.upgrade().is_none(), "the session was dropped");
    let _ = app.update(Message::Project(gone, repo::Msg::OpenRepoSettings));
}

fn board_with_task(app: &mut App) -> mono_core::domain::Task {
    use crate::views::board::model::{Msg as B, build, layout};
    let t = mono_core::domain::Task {
        id: mono_core::domain::TaskId::new(),
        parent: None,
        source: mono_core::domain::TaskSource::Local,
        title: "Ship".into(),
        purpose: String::new(),
        stage: mono_core::domain::Stage::Todo,
        tags: vec![],
        blocked_by: vec![],
    };
    let _ = app.update(Message::Run(Action::OpenPage(Page::Board)));
    let repo = mono_core::domain::Repo {
        id: RepoId::new(),
        path: "/src/acme".into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: mono_core::domain::RepoMeta::default(),
    };
    let doc = build(vec![t.clone()], vec![], vec![repo]);
    let laid = layout(&doc, &crate::widgets::tree::Expanded::default());
    let _ = app.update(Message::Page(pages::Msg::Board(board::Msg::Model(
        B::Loaded {
            generation: 1,
            seq: 0,
            result: Ok((Arc::new(doc), Arc::new(laid))),
        },
    ))));
    let _ = app.update(Message::Page(pages::Msg::Board(board::Msg::Model(
        B::Select(t.id),
    ))));
    t
}

fn jump(app: &mut App, repo: RepoId) {
    let _ = app.update(Message::Page(pages::Msg::Board(board::Msg::Jump {
        repo,
        branch: "feat".into(),
    })));
}

#[test]
fn a_chip_for_an_open_project_reveals_its_branch_at_once() {
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    let _ = app.update(Message::Run(Action::TogglePane(Pane::Workspace)));
    board_with_task(&mut app);
    jump(&mut app, ids[0]);
    assert_eq!(app.rail.model.selected(), Some(ids[0]));
    assert!(
        app.sides.panes.is_open(Pane::Workspace),
        "the workspace opens again"
    );
    assert_eq!(project(&mut app, ids[0]).model.revealing(), Some("feat"));
    assert!(app.carried.reveal.is_none());
}

#[test]
fn a_chip_for_a_project_not_open_yet_reveals_once_it_opens() {
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    board_with_task(&mut app);
    jump(&mut app, ids[1]);
    assert_eq!(app.carried.reveal, Some((ids[1], "feat".to_owned())));
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[1])));
    assert!(app.carried.reveal.is_none());
    assert_eq!(project(&mut app, ids[1]).model.revealing(), Some("feat"));
}

#[test]
fn a_chip_for_an_unknown_or_archived_project_is_a_notice() {
    let (mut app, _rt, _ids) = with_projects(&["acme"]);
    board_with_task(&mut app);
    jump(&mut app, RepoId::new());
    assert!(app.carried.reveal.is_none(), "nothing left pending");
    let n = app.pages.board.model.notice.clone().unwrap();
    assert!(n.error && n.text.contains("not registered or is archived"));
    let archived = Project {
        id: RepoId::new(),
        name: "old".into(),
        path: "/nonexistent/old".into(),
        meta: mono_core::domain::RepoMeta {
            archived: true,
            ..Default::default()
        },
    };
    let id = archived.id;
    let _ = app.update(Message::Rail(
        projects::model::Msg::Loaded {
            job: 1,
            result: Ok(Loaded {
                ..Loaded::of(Registry {
                    groups: vec![],
                    ungrouped: vec![archived],
                    ..Registry::default()
                })
            }),
        }
        .into(),
    ));
    let _ = app.update(Message::Page(pages::Msg::Board(board::Msg::Model(
        crate::views::board::model::Msg::Dismiss,
    ))));
    jump(&mut app, id);
    assert!(app.carried.reveal.is_none() && !app.projects.contains_key(&id));
    assert!(app.pages.board.model.notice.is_some());
}

#[test]
fn esc_and_menu_keys_reach_only_the_tab_showing() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    project(&mut app, ids[0]).model = crate::views::repo::model::fixtures::on_feature(
        crate::views::repo::model::fixtures::linear(None),
    );
    let _ = project(&mut app, ids[0])
        .model
        .update(repo_model::Msg::OrphanAttach {
            generation: 1,
            branch: "old".into(),
            at: (20.0, 30.0),
        });
    let t = board_with_task(&mut app);
    assert!(
        !found(&app, "[ENG-1] fix the thing"),
        "the project's layer hides"
    );
    let _ = app.update(Message::Page(pages::Msg::Board(board::Msg::Model(
        crate::views::board::model::Msg::Action(crate::views::board::model::BoardAction::NewTask),
    ))));
    assert!(app.pages.board.model.prompt.is_some());
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Escape),
        iced::event::Status::Ignored,
    ));
    assert!(app.pages.board.model.prompt.is_none(), "the Board took it");
    assert!(
        project(&mut app, ids[0])
            .model
            .branch_state
            .attach_menu()
            .is_some(),
        "the hidden project kept its menu"
    );
    let _ = app.update(Message::Page(pages::Msg::Board(board::Msg::Model(
        crate::views::board::model::Msg::OpenRepoMenu { at: (0.0, 0.0) },
    ))));
    assert!(app.pages.board.takes_keys());
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Escape),
        iced::event::Status::Ignored,
    ));
    assert!(!app.pages.board.takes_keys());
    let _ = app.update(Message::Page(pages::Msg::Board(board::Msg::Model(
        crate::views::board::model::Msg::OpenRepoMenu { at: (0.0, 0.0) },
    ))));
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Down),
        iced::event::Status::Ignored,
    ));
    let nav = app
        .pages
        .board
        .model
        .menu
        .as_ref()
        .unwrap()
        .nav
        .path()
        .to_vec();
    assert_eq!(nav, [0], "the Board's menu moved");
    assert_eq!(app.pages.board.model.selected, Some(t.id));
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('w')),
        iced::event::Status::Ignored,
    ));
    assert!(
        found(&app, "[ENG-1] fix the thing"),
        "back with its project"
    );
}

#[test]
fn leaving_the_board_tab_saves_the_purpose_draft() {
    let (mut app, _rt, _ids) = with_projects(&["acme"]);
    let t = board_with_task(&mut app);
    let _ = app.update(Message::Page(pages::Msg::Board(board::Msg::Model(
        crate::views::board::model::Msg::PurposeEdited("why".into()),
    ))));
    assert!(!app.pages.board.model.saving(t.id));
    let _ = app.update(Message::Run(Action::OpenPage(Page::Infra)));
    assert!(
        app.pages.board.model.saving(t.id),
        "Blur on leaving the tab"
    );
}

mod forge {
    use std::path::Path;
    use std::sync::Mutex;
    use std::time::Duration;

    use mono_agents::forge::{Runner, RunnerFor};
    use mono_core::domain::{
        Repo, RepoMeta, Stage, Task as Work, TaskId, TaskSource, Workstream, WorkstreamId,
    };
    use mono_core::store::{Store, repos, tasks, workstreams};

    use super::*;

    const WAIT: Duration = Duration::from_secs(20);
    const QUIET: Duration = Duration::from_millis(400);

    fn counting_with(ci_get: &'static [u8]) -> (RunnerFor, Counts) {
        let (mr_tx, mr) = std::sync::mpsc::channel();
        let (ci_tx, ci) = std::sync::mpsc::channel();
        let tx = Mutex::new((mr_tx, ci_tx));
        let runners: RunnerFor = Arc::new(move |_forge| {
            let (mr_tx, ci_tx) = tx.lock().unwrap().clone();
            let run = move |_: &Path, argv: &[String], _: Duration| {
                let first = argv.first().map(String::as_str);
                if matches!(first, Some("run" | "ci")) {
                    let _ = ci_tx.send(());
                } else if first == Some("api") {
                } else {
                    let _ = mr_tx.send(());
                }
                match argv {
                    [a, b, ..] if a == "ci" && b == "get" => Ok(ci_get.to_vec()),
                    _ => Ok(b"[]".to_vec()),
                }
            };
            Ok(Box::new(run) as Box<dyn Runner>)
        });
        (runners, Counts { mr, ci })
    }

    struct Counts {
        mr: std::sync::mpsc::Receiver<()>,
        ci: std::sync::mpsc::Receiver<()>,
    }

    fn counting() -> (RunnerFor, std::sync::mpsc::Receiver<()>) {
        let (runners, counts) = counting_with(b"[]");
        (runners, counts.mr)
    }

    fn registered(dir: &Path) -> (PathBuf, Project) {
        registered_at(dir, "https://github.com/acme/widget.git")
    }

    fn registered_at(dir: &Path, url: &str) -> (PathBuf, Project) {
        let repo = dir.join("repo");
        let git = crate::testing::isolated_git(&dir.join("home"));
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(dir.join("home")).unwrap();
        let g = |argv: &[&str]| {
            git.raw(&repo, argv, Duration::from_secs(30)).unwrap();
        };
        g(&["init", "-q", "-b", "main"]);
        g(&["commit", "-q", "--allow-empty", "-m", "base"]);
        g(&["branch", "feat"]);
        g(&["remote", "add", "origin", url]);
        let db = dir.join("m.db");
        let store = Store::open(&db).unwrap();
        let row = Repo {
            id: RepoId::new(),
            path: repo.canonicalize().unwrap(),
            name: "widget".into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: RepoMeta::default(),
        };
        repos::insert(store.conn(), &row).unwrap();
        let task = Work {
            id: TaskId::new(),
            parent: None,
            source: TaskSource::Local,
            title: "Rename".into(),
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
            branch: "feat".into(),
            merge_request: None,
            stage: Stage::Doing,
        };
        workstreams::insert(store.conn(), &ws).unwrap();
        let project = Project {
            id: row.id,
            name: "widget".into(),
            path: row.path,
            meta: RepoMeta::default(),
        };
        (db, project)
    }

    fn settle(app: &mut App, task: Task<Message>) {
        let mut queue: std::collections::VecDeque<Message> = crate::testing::drain(task).into();
        while let Some(m) = queue.pop_front() {
            queue.extend(crate::testing::drain(app.update(m)));
        }
    }

    fn load(app: &mut App, job: u64, projects: &[Project]) {
        if job > 1 {
            let _ = app.rail.model.update(projects::model::Msg::Reload);
        }
        let loaded = Loaded {
            ..Loaded::of(Registry {
                groups: vec![],
                ungrouped: projects.to_vec(),
                ..Registry::default()
            })
        };
        let task = app.update(Message::Rail(
            projects::model::Msg::Loaded {
                job,
                result: Ok(loaded),
            }
            .into(),
        ));
        settle(app, task);
    }

    fn queries(rx: &std::sync::mpsc::Receiver<()>) -> usize {
        let mut n = 0;
        while rx.recv_timeout(QUIET).is_ok() {
            n += 1;
        }
        n
    }

    #[test]
    fn the_refresher_starts_once_restarts_on_a_change_and_stops_on_quit() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let (db, project) = registered(dir.path());
        let (mut app, _boot) = App::boot(Config {
            paths: vec![],
            db: Some(db),
            bus: Bus::new(),
            agents: crate::testing::wiring(),
            pool: Pool::new(rt.handle().clone()),
            zone: mono_core::zone::LocalZone::utc(),
        });
        let (runners, rx) = counting();
        app.background.runners = runners;
        load(&mut app, 1, std::slice::from_ref(&project));
        assert!(!app.background.refresher.running());
        assert_eq!(queries(&rx), 0);
        let task = app.update(Message::RefreshPeriod(refresher::Period::every(3600)));
        settle(&mut app, task);
        assert!(app.background.refresher.running());
        rx.recv_timeout(WAIT).unwrap();
        assert_eq!(queries(&rx), 0, "started once");
        let task = app.update(Message::RefreshPeriod(refresher::Period::every(3600)));
        settle(&mut app, task);
        load(&mut app, 2, std::slice::from_ref(&project));
        assert_eq!(queries(&rx), 0, "unchanged: not restarted");
        let old = app.background.refresher.watch().unwrap();
        let task = app.update(Message::RefreshPeriod(refresher::Period::every(1800)));
        settle(&mut app, task);
        assert!(crate::refresher::ended(&rt, old), "the old one stopped");
        rx.recv_timeout(WAIT).unwrap();
        assert_eq!(queries(&rx), 0, "restarted once");
        let other = Project {
            id: RepoId::new(),
            name: "other".into(),
            path: dir.path().join("elsewhere"),
            meta: RepoMeta::default(),
        };
        let old = app.background.refresher.watch().unwrap();
        load(&mut app, 3, &[project.clone(), other]);
        assert!(crate::refresher::ended(&rt, old));
        rx.recv_timeout(WAIT).unwrap();
        assert_eq!(queries(&rx), 0);
        let old = app.background.refresher.watch().unwrap();
        let task = app.update(Message::RefreshPeriod(refresher::Period::every(0)));
        settle(&mut app, task);
        assert!(!app.background.refresher.running() && crate::refresher::ended(&rt, old));
        let task = app.update(Message::RefreshPeriod(refresher::Period::every(60)));
        settle(&mut app, task);
        let running = app.background.refresher.watch().unwrap();
        rx.recv_timeout(WAIT).unwrap();
        let _ = crate::testing::drain(app.update(Message::CloseRequested));
        assert!(!app.background.refresher.running());
        assert!(crate::refresher::ended(&rt, running), "stopped on quit");
    }

    fn boot_on(rt: &tokio::runtime::Runtime, db: &Path) -> (App, std::sync::mpsc::Receiver<()>) {
        let (mut app, _boot) = App::boot(Config {
            paths: vec![],
            db: Some(db.to_owned()),
            bus: Bus::new(),
            agents: crate::testing::wiring(),
            pool: Pool::new(rt.handle().clone()),
            zone: mono_core::zone::LocalZone::utc(),
        });
        let (runners, rx) = counting();
        app.background.runners = runners;
        (app, rx)
    }

    fn multi() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    fn writing_the_setting_restarts_the_refresher_through_the_overlay_message() {
        use mono_core::settings::{Scope, Setting, Settings};
        let rt = multi();
        let dir = tempfile::tempdir().unwrap();
        let (db, project) = registered(dir.path());
        let (mut app, rx) = boot_on(&rt, &db);
        load(&mut app, 1, std::slice::from_ref(&project));
        let task = app.update(Message::RefreshPeriod(refresher::Period::every(3600)));
        settle(&mut app, task);
        rx.recv_timeout(WAIT).unwrap();
        let old = app.background.refresher.watch().unwrap();
        let settings = Settings::open_at(&db).unwrap();
        let parsed = Setting::ForgeRefreshSecs.parse("1800").unwrap();
        settings
            .write(&Scope::Global, Setting::ForgeRefreshSecs, &parsed)
            .unwrap();
        let task = app.update(Message::Settings(views::settings::Msg::RefreshChanged));
        settle(&mut app, task);
        assert_eq!(app.background.refresh.as_ref().map(|p| p.secs), Some(1800));
        assert!(crate::refresher::ended(&rt, old), "the old one stopped");
        rx.recv_timeout(WAIT).unwrap();
        assert_eq!(queries(&rx), 0, "restarted once");
        let (mut no_db, _rt) = super::app();
        let task = no_db.update(Message::Settings(views::settings::Msg::RefreshChanged));
        assert!(crate::testing::drain(task).is_empty());
    }

    #[test]
    fn changing_the_git_binary_restarts_the_refreshers_and_an_unchanged_one_does_not() {
        use mono_core::settings::{Scope, Settings};
        use mono_git::settings::GitSettings;
        let rt = multi();
        let dir = tempfile::tempdir().unwrap();
        let (db, project) = registered(dir.path());
        let (mut app, rx) = boot_on(&rt, &db);
        load(&mut app, 1, std::slice::from_ref(&project));
        let task = app.update(Message::RefreshPeriod(refresher::Period::default()));
        settle(&mut app, task);
        rx.recv_timeout(WAIT).unwrap();
        let old = app.background.refresher.watch().unwrap();
        let old_ci = app.background.pipeline_refresher.watch().unwrap();
        let task = app.update(Message::Settings(views::settings::Msg::RefreshChanged));
        settle(&mut app, task);
        assert_eq!(queries(&rx), 0, "the same binary: not restarted");
        let settings = Settings::open_at(&db).unwrap();
        let mut git = GitSettings::load(&settings, &Scope::Global).unwrap();
        let binary = crate::testing::isolated_git(dir.path()).binary;
        git.binary = binary.display().to_string();
        git.save(&settings, &Scope::Global).unwrap();
        let task = app.update(Message::Settings(views::settings::Msg::RefreshChanged));
        settle(&mut app, task);
        assert_eq!(
            app.background.refresh.as_ref().map(|p| p.git.as_str()),
            Some(git.binary.as_str())
        );
        assert!(
            crate::refresher::ended(&rt, old),
            "the merge request one stopped"
        );
        assert!(
            crate::refresher::ended(&rt, old_ci),
            "the pipeline one stopped"
        );
        rx.recv_timeout(WAIT).unwrap();
        assert!(app.background.refresher.running() && app.background.pipeline_refresher.running());
    }

    #[test]
    fn a_removed_or_archived_project_restarts_or_stops_the_refresher() {
        let rt = multi();
        let dir = tempfile::tempdir().unwrap();
        let (db, project) = registered(dir.path());
        let other = Project {
            id: RepoId::new(),
            name: "other".into(),
            path: dir.path().join("elsewhere"),
            meta: RepoMeta::default(),
        };
        let (mut app, rx) = boot_on(&rt, &db);
        let task = app.update(Message::RefreshPeriod(refresher::Period::every(3600)));
        settle(&mut app, task);
        load(&mut app, 1, &[project.clone(), other]);
        rx.recv_timeout(WAIT).unwrap();
        let both = app.background.refresher.watch().unwrap();
        load(&mut app, 2, std::slice::from_ref(&project));
        assert!(crate::refresher::ended(&rt, both));
        rx.recv_timeout(WAIT).unwrap();
        let running = app.background.refresher.watch().unwrap();
        let mut archived = project;
        archived.meta.archived = true;
        load(&mut app, 3, &[archived]);
        assert!(!app.background.refresher.running());
        assert!(crate::refresher::ended(&rt, running));
        assert_eq!(queries(&rx), 0);
    }

    #[test]
    fn a_refresher_that_cannot_start_is_logged_and_nothing_runs() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _boot) = App::boot(Config {
            paths: vec![],
            db: Some(dir.path().to_owned()),
            bus: Bus::new(),
            agents: crate::testing::wiring(),
            pool: Pool::new(rt.handle().clone()),
            zone: mono_core::zone::LocalZone::utc(),
        });
        let project = Project {
            id: RepoId::new(),
            name: "a".into(),
            path: "/nonexistent/a".into(),
            meta: RepoMeta::default(),
        };
        load(&mut app, 1, &[project]);
        let task = app.update(Message::RefreshPeriod(refresher::Period::every(60)));
        settle(&mut app, task);
        assert!(
            !app.background.refresher.running(),
            "a directory is not a database"
        );
        assert!(!app.background.pipeline_refresher.running());
        let again = app.update(Message::RefreshPeriod(refresher::Period::every(60)));
        assert_eq!(again.units(), 2, "both starts are tried again");
    }

    #[test]
    fn no_database_no_refresher() {
        let (mut app, _rt) = super::app();
        let task = app.update(Message::RefreshPeriod(refresher::Period::every(60)));
        settle(&mut app, task);
        assert!(!app.background.refresher.running());
        assert!(!app.background.pipeline_refresher.running());
    }

    fn ci_queries(counts: &Counts) -> usize {
        let mut n = 0;
        while counts.ci.recv_timeout(QUIET).is_ok() {
            n += 1;
        }
        n
    }

    #[test]
    fn the_pipeline_refresher_starts_once_restarts_on_a_change_and_stops_on_quit() {
        let rt = multi();
        let dir = tempfile::tempdir().unwrap();
        let (db, project) = registered(dir.path());
        let (mut app, _boot) = App::boot(Config {
            paths: vec![],
            db: Some(db),
            bus: Bus::new(),
            agents: crate::testing::wiring(),
            pool: Pool::new(rt.handle().clone()),
            zone: mono_core::zone::LocalZone::utc(),
        });
        let (runners, counts) = counting_with(b"[]");
        app.background.runners = runners;
        load(&mut app, 1, std::slice::from_ref(&project));
        assert!(
            !app.background.pipeline_refresher.running(),
            "the period is unread"
        );
        assert_eq!(ci_queries(&counts), 0);
        let task = app.update(Message::RefreshPeriod(refresher::Period::every(3600)));
        settle(&mut app, task);
        assert!(app.background.pipeline_refresher.running());
        counts.ci.recv_timeout(WAIT).unwrap();
        assert_eq!(ci_queries(&counts), 0, "started once");
        let task = app.update(Message::RefreshPeriod(refresher::Period::every(3600)));
        settle(&mut app, task);
        load(&mut app, 2, std::slice::from_ref(&project));
        assert_eq!(ci_queries(&counts), 0, "unchanged: not restarted");
        let old = app.background.pipeline_refresher.watch().unwrap();
        let task = app.update(Message::RefreshPeriod(refresher::Period::every(1800)));
        settle(&mut app, task);
        assert!(
            crate::refresher::ended(&rt, old),
            "a new period restarts it"
        );
        counts.ci.recv_timeout(WAIT).unwrap();
        let other = Project {
            id: RepoId::new(),
            name: "other".into(),
            path: dir.path().join("elsewhere"),
            meta: RepoMeta::default(),
        };
        let old = app.background.pipeline_refresher.watch().unwrap();
        load(&mut app, 3, &[project.clone(), other]);
        assert!(crate::refresher::ended(&rt, old), "a new set restarts it");
        counts.ci.recv_timeout(WAIT).unwrap();
        let old = app.background.pipeline_refresher.watch().unwrap();
        let task = app.update(Message::RefreshPeriod(refresher::Period::every(0)));
        settle(&mut app, task);
        assert!(!app.background.pipeline_refresher.running() && crate::refresher::ended(&rt, old));
        let task = app.update(Message::RefreshPeriod(refresher::Period::every(60)));
        settle(&mut app, task);
        let running = app.background.pipeline_refresher.watch().unwrap();
        let _ = crate::testing::drain(app.update(Message::CloseRequested));
        assert!(!app.background.pipeline_refresher.running());
        assert!(crate::refresher::ended(&rt, running), "stopped on quit");
    }

    fn on_main(app: &mut App, id: RepoId) {
        let mut snap = (*at(1)).clone();
        snap.head = HeadState::OnBranch {
            name: "main".into(),
        };
        project(app, id).model.snapshot = Some(Arc::new(snap));
    }

    fn pipelines_of(id: RepoId, generation: u64, branch: &str) -> mono_agents::forge::Snapshot {
        use mono_agents::forge::{Job, Pipeline, StageStatus, Status};
        let job = Job {
            id: 1,
            name: "unit".into(),
            stage: "test".into(),
            status: Status::Failed,
            url: "https://forge.example.com/acme/x/-/jobs/1".into(),
            allow_failure: false,
        };
        let pipeline = Pipeline {
            number: 7,
            url: "https://forge.example.com/acme/x/-/pipelines/7".into(),
            branch: branch.into(),
            status: Status::Failed,
            stages: vec![StageStatus {
                name: "test".into(),
                status: Status::Failed,
            }],
            jobs: vec![job],
        };
        [(id, (generation, pipeline))].into_iter().collect()
    }

    #[test]
    fn a_delivered_pipeline_shows_in_the_chip_and_a_press_opens_the_panel() {
        let (mut app, _rt, ids) = with_projects(&["acme"]);
        on_main(&mut app, ids[0]);
        assert!(
            !found(&app, "CI ✗ #7 · jobs 1"),
            "no item before a pipeline"
        );
        let _ = app.update(Message::Pipelines(pipelines_of(ids[0], 3, "main")));
        assert!(found(&app, "CI ✗ #7 · jobs 1"));
        assert!(!found(&app, "Pipeline #7"), "the panel waits for a press");
        let msgs = clicked(&app, "CI ✗ #7 · jobs 1");
        apply(&mut app, msgs);
        assert!(found(&app, "Pipeline #7"));
        assert!(found(&app, "unit"));
        let _ = app.update(Message::Chord(
            Chord::plain(Key::Escape),
            iced::event::Status::Ignored,
        ));
        assert!(!found(&app, "Pipeline #7"));
        let _ = app.update(Message::Pipelines(pipelines_of(ids[0], 4, "feat")));
        assert!(!found(&app, "CI ✗ #7 · jobs 1") && !found(&app, "CI ✗ #7"));
        let _ = app.update(Message::Pipelines(pipelines_of(ids[0], 5, "main")));
        assert!(found(&app, "CI ✗ #7 · jobs 1"));
        let _ = app.update(Message::Pipelines(mono_agents::forge::Snapshot::new()));
        assert!(
            !found(&app, "CI ✗ #7 · jobs 1"),
            "a lost pipeline hides the item"
        );
    }

    #[test]
    fn a_project_opened_later_gets_the_pipelines_already_delivered() {
        let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
        let _ = app.update(Message::Pipelines(pipelines_of(ids[1], 3, "main")));
        assert!(!app.projects.contains_key(&ids[1]));
        let _ = app.open_project(ids[1]);
        on_main(&mut app, ids[1]);
        assert_eq!(project(&mut app, ids[1]).model.pipeline().unwrap().0, 3);
    }

    #[test]
    fn the_palette_action_toggles_the_panel_of_the_shown_project() {
        use crate::views::repo::model::RepoAction;
        let (mut app, _rt, ids) = with_projects(&["acme"]);
        on_main(&mut app, ids[0]);
        let _ = app.update(Message::Pipelines(pipelines_of(ids[0], 3, "main")));
        let _ = app.update(Message::Run(Action::Repo(RepoAction::ToggleCiJobs)));
        assert!(found(&app, "Pipeline #7"));
        let _ = app.update(Message::Run(Action::Repo(RepoAction::ToggleCiJobs)));
        assert!(!found(&app, "Pipeline #7"));
    }

    #[test]
    fn the_palette_over_an_open_ci_popover_is_drawn_unshaded_and_scrolls() {
        use crate::views::repo::model::RepoAction;
        let (mut app, _rt, ids) = with_projects(&["acme"]);
        on_main(&mut app, ids[0]);
        let _ = app.update(Message::Pipelines(pipelines_of(ids[0], 3, "main")));
        let _ = app.update(Message::Run(Action::Repo(RepoAction::ToggleCiJobs)));
        assert!(found(&app, "Pipeline #7"));
        let _ = app.perform(Action::OpenPalette);
        assert!(!found(&app, "Pipeline #7"), "the popover went");
        let seen = crate::testing::scroll(
            app.view(),
            iced::Size::new(1280.0, 800.0),
            iced::Point::new(640.0, 200.0),
        );
        assert!(
            seen.iter()
                .any(|m| matches!(m, Message::PaletteScrolled(_))),
            "{}",
            seen.len()
        );
        assert!(
            !seen.iter().any(|m| matches!(m, Message::Project(..))),
            "no press or scroll reaches the popover"
        );
    }

    #[test]
    fn the_ci_chip_x_is_where_the_real_status_bar_draws_the_item() {
        let long = "feature/a-very-long-branch-name-for-the-status-bar";
        for (branch, ahead, ui_px) in [
            ("main", 0, 13.0),
            ("feat/x", 2, 13.0),
            (long, 2, 13.0),
            (long, 0, 16.0),
            ("feat/x", 3, 16.0),
        ] {
            let l = theme::Look {
                ui: ui_px,
                ..theme::Look::DEFAULT
            };
            let (mut app, _rt, ids) = with_projects(&["acme"]);
            let mut snap = (*at(1)).clone();
            snap.head = HeadState::OnBranch {
                name: branch.into(),
            };
            snap.ahead = ahead;
            snap.behind = 0;
            let id = ids[0];
            let v = project(&mut app, id);
            v.model.snapshot = Some(Arc::new(snap));
            let (_, (_, p)) = pipelines_of(ids[0], 3, branch).into_iter().next().unwrap();
            let _ = v.apply(repo::model::Msg::Pipeline(Some(Box::new((3, p)))));
            let settings = crate::testing::settings();
            let bar = frame::status_bar(
                l,
                v.status_left(l)
                    .into_iter()
                    .map(|e| e.map(move |m| Message::Project(id, m)))
                    .collect(),
                None,
                Vec::new(),
            );
            let mut ui =
                iced_test::Simulator::with_size(settings, iced::Size::new(1920.0, 100.0), bar);
            let glyph = ui.find(ph(Ui::XCircle).as_str()).unwrap().bounds();
            let x = v.ci_chip_x(l);
            assert!(
                (glyph.x - kit::status::PAD - x).abs() < 0.5,
                "{branch} {ahead} {ui_px}: {glyph:?} {x}"
            );
        }
    }

    #[test]
    fn every_pipeline_watch_is_one_subscription() {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let hash = |w: &PipelineWatch| {
            let mut h = DefaultHasher::new();
            w.hash(&mut h);
            h.finish()
        };
        let (a, b) = (
            Arc::new(PipelineCache::new()),
            Arc::new(PipelineCache::new()),
        );
        assert_eq!(hash(&PipelineWatch(a)), hash(&PipelineWatch(b)));
    }

    #[test]
    fn the_app_subscribes_to_the_pipeline_cache() {
        let (app, _rt) = super::app();
        assert_eq!(app.subscription().units(), 7);
    }

    #[test]
    fn the_subscription_delivers_what_the_refresher_found() {
        use iced::futures::StreamExt;
        let rt = multi();
        let dir = tempfile::tempdir().unwrap();
        let (db, project) = registered_at(dir.path(), "https://gitlab.com/acme/widget.git");
        let id = project.id;
        let (mut app, _boot) = App::boot(Config {
            paths: vec![],
            db: Some(db),
            bus: Bus::new(),
            agents: crate::testing::wiring(),
            pool: Pool::new(rt.handle().clone()),
            zone: mono_core::zone::LocalZone::utc(),
        });
        let fixture = include_bytes!("../../../../tests/fixtures/ci/glab_ci_get_branch.json");
        let (runners, _counts) = counting_with(fixture);
        app.background.runners = runners;
        load(&mut app, 1, &[project]);
        let _ = app.update(Message::Rail(projects::Msg::Open(id)));
        on_main(&mut app, id);
        let events = Box::pin(pipeline_events(&PipelineWatch(
            app.background.pipeline_cache.clone(),
        )));
        let task = app.update(Message::RefreshPeriod(refresher::Period::every(3600)));
        settle(&mut app, task);
        let next = |stream: &mut std::pin::Pin<Box<dyn Stream<Item = Message> + Send>>| {
            let (tx, rx) = std::sync::mpsc::channel();
            let waiting = std::mem::replace(stream, Box::pin(iced::futures::stream::empty()));
            rt.spawn(async move {
                let mut waiting = waiting;
                let got = waiting.next().await;
                let _ = tx.send((got, waiting));
            });
            let (got, back) = rx.recv_timeout(WAIT).expect("a message in time");
            *stream = back;
            got.expect("the stream is open")
        };
        let mut events: std::pin::Pin<Box<dyn Stream<Item = Message> + Send>> = events;
        while app.background.pipelines.is_empty() {
            let msg = next(&mut events);
            assert!(matches!(msg, Message::Pipelines(_)));
            let task = app.update(msg);
            settle(&mut app, task);
        }
        assert!(found(&app, "CI ✓✓✓✓ #604 · jobs 4"));
        let mut late: std::pin::Pin<Box<dyn Stream<Item = Message> + Send>> = Box::pin(
            pipeline_events(&PipelineWatch(app.background.pipeline_cache.clone())),
        );
        let Message::Pipelines(held) = next(&mut late) else {
            panic!("the first item is the held snapshot");
        };
        assert_eq!(held.len(), 1);
    }
}

#[test]
fn the_attach_menu_takes_the_arrow_keys_and_its_layer_is_drawn() {
    use crate::views::repo::model::fixtures::{linear, on_feature};
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    let model = on_feature(linear(None));
    project(&mut app, ids[0]).model = model;
    let _ = app.update(Message::Project(
        ids[0],
        repo::Msg::Model(repo_model::Msg::OrphanAttach {
            generation: 1,
            branch: "old".into(),
            at: (20.0, 30.0),
        }),
    ));
    assert!(app.selected().unwrap().model.takes_keys());
    assert!(!app.editor_keys(), "the menu has the keyboard");
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Down),
        iced::event::Status::Ignored,
    ));
    assert_eq!(app.selected().unwrap().model.menu_nav.path(), [0]);
    assert!(found(&app, "[ENG-1] fix the thing"), "the layer is drawn");
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Escape),
        iced::event::Status::Ignored,
    ));
    let _ = app.update(Message::Run(Action::CloseOverlay));
    assert!(!app.selected().unwrap().model.takes_keys());
    assert!(app.editor_keys());
}

#[test]
fn the_refresh_period_is_read_off_the_ui_thread_at_boot() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("m.db");
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let pool = Pool::new(rt.handle().clone());
    let none = crate::testing::drain(refresh_period(&pool, db.clone()));
    assert!(matches!(
        none[..],
        [Message::RefreshPeriod(refresher::Period {
            secs: refresher::DEFAULT_SECS,
            ..
        })]
    ));
    let typed = mono_core::settings::Settings::open_at(&db).unwrap();
    let fifteen = Setting::ForgeRefreshSecs.parse("15").unwrap();
    typed
        .write(&Scope::Global, Setting::ForgeRefreshSecs, &fifteen)
        .unwrap();
    let got = crate::testing::drain(refresh_period(&pool, db));
    assert!(
        matches!(
            got[..],
            [Message::RefreshPeriod(refresher::Period { secs: 15, .. })]
        ),
        "{got:?}"
    );
}

#[test]
fn explorer_keys_are_plain_arrows_enter_f2_and_delete() {
    use repo_model::ExplorerKey as K;
    for (chord, want) in [
        (Chord::plain(Key::Up), Some(K::Up)),
        (Chord::plain(Key::Down), Some(K::Down)),
        (Chord::plain(Key::Left), Some(K::Left)),
        (Chord::plain(Key::Right), Some(K::Right)),
        (Chord::plain(Key::Enter), Some(K::Enter)),
        (Chord::plain(Key::F(2)), Some(K::Rename)),
        (Chord::plain(Key::Delete), Some(K::Trash)),
        (Chord::ctrl(Key::Delete), Some(K::Delete)),
        (Chord::ctrl(Key::Up), None),
        (Chord::ctrl_shift(Key::Enter), None),
        (Chord::plain(Key::Char('a')), None),
    ] {
        assert_eq!(explorer_key(&chord), want, "{}", chord.label());
    }
}

#[test]
fn changes_keys_are_plain_space_delete_and_enter_for_a_focused_tree_only() {
    use repo_model::ChangesKey as K;
    for (chord, want) in [
        (Chord::plain(Key::Char(' ')), Some(K::Toggle)),
        (Chord::plain(Key::Delete), Some(K::Discard)),
        (Chord::plain(Key::Enter), Some(K::Open)),
        (Chord::ctrl(Key::Delete), None),
        (Chord::ctrl_shift(Key::Enter), None),
        (Chord::plain(Key::Char('a')), None),
    ] {
        assert_eq!(changes_key(&chord), want, "{}", chord.label());
    }
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    let id = ids[0];
    let v = project(&mut app, id);
    v.model = loaded();
    v.model.workspace = WorkspaceTab::Changes;
    let delete = Message::Chord(Chord::plain(Key::Delete), iced::event::Status::Ignored);
    let _ = app.update(delete.clone());
    assert!(
        project(&mut app, id).model.changes.discard_ask.is_none(),
        "no row was pressed: the tree has no keys"
    );
    let row = repo_model::Msg::ChangesRow(repo_model::fixtures::unstaged_key());
    let _ = project(&mut app, id).update(repo::Msg::Model(row));
    let _ = app.update(delete);
    let ask = project(&mut app, id)
        .model
        .changes
        .discard_ask
        .clone()
        .unwrap();
    assert_eq!(
        ask.text,
        "Discard changes to letters.txt? This cannot be undone"
    );
    assert_eq!(ask.paths, ["letters.txt"]);
}

fn with_explorer() -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, ids) = with_projects(&["acme"]);
    let v = project(&mut app, ids[0]);
    v.model = loaded();
    v.model.workspace = WorkspaceTab::Explorer;
    let entries = vec![
        DirEntry {
            name: "a.txt".into(),
            dir: false,
            ignored: false,
            lossy: false,
        },
        DirEntry {
            name: "b.txt".into(),
            dir: false,
            ignored: false,
            lossy: false,
        },
    ];
    let fx = v.model.update(repo_model::Msg::Listed(
        1,
        0,
        String::new(),
        Ok(Some(Arc::new(entries))),
    ));
    for e in fx {
        if let repo_model::Effect::LayoutExplorer(input) = e {
            let doc = repo_model::layout(&input);
            v.model
                .update(repo_model::Msg::ExplorerLaid(1, Arc::new(doc)));
        }
    }
    (app, rt, ids[0])
}

#[test]
fn the_explorer_takes_its_keys_only_once_a_row_gave_it_the_keyboard() {
    let (mut app, _rt, id) = with_explorer();
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Down),
        iced::event::Status::Ignored,
    ));
    assert_eq!(project(&mut app, id).model.explorer.selected, None);
    project(&mut app, id).model.explorer.focused = true;
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Down),
        iced::event::Status::Ignored,
    ));
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Down),
        iced::event::Status::Ignored,
    ));
    assert_eq!(
        project(&mut app, id).model.explorer.selected.as_deref(),
        Some("b.txt")
    );
    let _ = app.update(Message::Chord(
        Chord::plain(Key::F(2)),
        iced::event::Status::Ignored,
    ));
    assert!(project(&mut app, id).model.explorer.prompt.is_some());
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Escape),
        iced::event::Status::Ignored,
    ));
    let _ = app.update(Message::Chord(
        Chord::ctrl_shift(Key::Char('p')),
        iced::event::Status::Ignored,
    ));
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Up),
        iced::event::Status::Ignored,
    ));
    assert_eq!(
        project(&mut app, id).model.explorer.selected.as_deref(),
        Some("b.txt")
    );
}

#[test]
fn ctrl_n_opens_the_name_prompt_and_ctrl_o_opens_the_finder() {
    let (mut app, _rt, id) = with_explorer();
    project(&mut app, id).model.workspace = WorkspaceTab::Sessions;
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('n')),
        iced::event::Status::Ignored,
    ));
    let m = &project(&mut app, id).model;
    assert_eq!(m.workspace, WorkspaceTab::Explorer);
    assert!(m.explorer.prompt.is_some());
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('o')),
        iced::event::Status::Ignored,
    ));
    assert!(
        project(&mut app, id).model.finding.finder().is_some(),
        "Ctrl+O opens the finder"
    );
}

#[test]
fn the_split_menu_splits_and_zoom_shows_the_focused_group_alone() {
    let (mut app, _rt, id) = with_explorer();
    let _ = project(&mut app, id).apply(repo_model::Msg::OpenAt("a.txt".into(), 1));
    assert!(found(&app, &ph(Ui::ArrowsOutSimple)), "the zoom button");
    let group = project(&mut app, id).model.tabs.focus_group();
    let _ = app.update(Message::StripMenu {
        project: id,
        group,
        kind: strip::StripKind::Split,
        at: iced::Point::new(600.0, 40.0),
    });
    assert!(found(&app, "Split Left"));
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Escape),
        iced::event::Status::Ignored,
    ));
    assert!(!found(&app, "Split Left"));
    let _ = app.update(Message::StripMenu {
        project: id,
        group,
        kind: strip::StripKind::Split,
        at: iced::Point::new(600.0, 40.0),
    });
    let msgs = clicked(&app, "Split Left");
    apply(&mut app, msgs);
    let tabs = &project(&mut app, id).model.tabs;
    assert_eq!(tabs.layout().groups().len(), 2);
    assert_eq!(
        tabs.focus_group(),
        tabs.layout().groups()[0].id,
        "the new one, left"
    );
    assert!(app.tab_strip.strip_menu.is_none(), "a pick closes it");
    let _ = app.update(Message::Chord(
        Chord::ctrl_shift(Key::Enter),
        iced::event::Status::Ignored,
    ));
    assert!(project(&mut app, id).model.tabs.zoomed().is_some());
    assert!(found(&app, &ph(Ui::ArrowsInSimple)) && !found(&app, &ph(Ui::ArrowsOutSimple)));
    let focus = project(&mut app, id).model.tabs.focus_group();
    let _ = app.update(Message::StripZoom(id, focus));
    assert_eq!(project(&mut app, id).model.tabs.zoomed(), None);
    assert!(!found(&app, &ph(Ui::ArrowsInSimple)));
    let _ = app.update(Message::StripMenu {
        project: id,
        group: focus,
        kind: strip::StripKind::Split,
        at: iced::Point::new(600.0, 40.0),
    });
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Down),
        iced::event::Status::Ignored,
    ));
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Enter),
        iced::event::Status::Ignored,
    ));
    assert_eq!(project(&mut app, id).model.tabs.layout().groups().len(), 3);
}

#[test]
fn a_right_press_on_a_tab_offers_close_others_and_close_all() {
    let (mut app, _rt, id) = with_explorer();
    for rel in ["a.txt", "b.txt"] {
        let _ = project(&mut app, id).apply(repo_model::Msg::OpenAt(rel.into(), 1));
    }
    let group = project(&mut app, id).model.tabs.focus_group();
    let tabs = |app: &mut App| {
        project(app, id)
            .model
            .tabs
            .layout()
            .group(group)
            .map(|g| g.tabs.clone())
            .unwrap_or_default()
    };
    let a = tabs(&mut app)
        .iter()
        .position(|t| *t == Tab::File("a.txt".into()))
        .expect("a.txt open");
    assert!(tabs(&mut app).contains(&Tab::File("b.txt".into())));
    let items: Vec<TabItem> = {
        let v = app.selected().unwrap();
        let g = v.model.tabs.layout().group(group).unwrap();
        app.group_items(v, g, true, None)
    };
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(800.0, 60.0),
        strip::strip_with_menu(theme::Look::DEFAULT, &items, Some(id), None, 0.0, None),
    );
    let at = ui.find("a.txt").unwrap();
    let p = iced_test::selector::Bounded::visible_bounds(&at)
        .unwrap()
        .center();
    ui.point_at(p);
    ui.simulate([iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
        iced::mouse::Button::Right,
    ))]);
    let open = ui
        .into_messages()
        .find(
            |m| matches!(m, Message::StripMenu { kind: strip::StripKind::Tab(ix), .. } if *ix == a),
        )
        .expect("the right press opens the tab menu for a.txt");
    let _ = app.update(open);
    assert!(found(&app, "Close Others") && found(&app, "Close All"));
    let msgs = clicked(&app, "Close Others");
    apply(&mut app, msgs);
    assert_eq!(tabs(&mut app), vec![Tab::File("a.txt".into())]);
    let _ = project(&mut app, id).apply(repo_model::Msg::OpenAt("b.txt".into(), 1));
    let _ = app.update(Message::StripMenu {
        project: id,
        group,
        kind: strip::StripKind::Tab(0),
        at: iced::Point::new(100.0, 40.0),
    });
    let msgs = clicked(&app, "Close All");
    apply(&mut app, msgs);
    assert!(tabs(&mut app).is_empty(), "every tab of the group closed");
}

#[test]
fn the_plus_menu_offers_new_file_and_a_terminal() {
    let (mut app, _rt, id) = with_explorer();
    let group = project(&mut app, id).model.tabs.focus_group();
    let _ = app.update(Message::StripMenu {
        project: id,
        group,
        kind: strip::StripKind::Plus,
        at: iced::Point::new(600.0, 40.0),
    });
    assert!(found(&app, "New Terminal"));
    let msgs = clicked(&app, "New File");
    apply(&mut app, msgs);
    assert!(project(&mut app, id).model.explorer.prompt.is_some());
}

#[test]
fn an_overflowing_strip_is_scrolled_to_the_active_tab() {
    let (mut app, _rt, id) = with_explorer();
    for n in 0..14 {
        let rel = format!("file_number_{n}.txt");
        let _ = project(&mut app, id).apply(repo_model::Msg::OpenAt(rel, 1));
    }
    let _ = app.update(Message::TabHover(NOWHERE, Tab::History, false));
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(1200.0, 700.0),
        app.view(),
    );
    ui.simulate([iced::Event::Window(window::Event::RedrawRequested(
        Instant::now(),
    ))]);
    let seen: Vec<Message> = ui
        .into_messages()
        .filter(|m| matches!(m, Message::StripScrolled(..)))
        .collect();
    assert!(!seen.is_empty(), "the strip overflows and reports");
    apply(&mut app, seen);
    let group = project(&mut app, id).model.tabs.focus_group();
    let st = &app.tab_strip.strips[&(id, group)];
    assert!(st.offset > 0.0, "scrolled to the last tab: {st:?}");
    assert!(!st.pending);
    let back = st.clone();
    let _ = app.update(Message::TabHover(NOWHERE, Tab::History, false));
    assert!((app.tab_strip.strips[&(id, group)].offset - back.offset).abs() < f32::EPSILON);
}

#[test]
fn the_strip_buttons_open_their_menus_and_zoom() {
    let (mut app, _rt, id) = with_explorer();
    let _ = project(&mut app, id).apply(repo_model::Msg::OpenAt("a.txt".into(), 1));
    let split = clicked(&app, &ph(Ui::Columns));
    assert!(
        split.iter().any(|m| matches!(
            m,
            Message::StripMenu {
                kind: strip::StripKind::Split,
                ..
            }
        )),
        "{split:?}"
    );
    let zoom = clicked(&app, &ph(Ui::ArrowsOutSimple));
    assert!(
        zoom.iter()
            .any(|m| matches!(m, Message::StripZoom(p, _) if *p == id)),
        "{zoom:?}"
    );
}

#[test]
fn a_key_a_text_field_took_never_reaches_the_explorer() {
    let (mut app, _rt, id) = with_explorer();
    let m = &mut project(&mut app, id).model;
    m.explorer.focused = true;
    m.explorer.selected = Some("a.txt".into());
    let taken = iced::event::Status::Captured;
    for key in [Key::Delete, Key::Down, Key::Enter, Key::F(2)] {
        let _ = app.update(Message::Chord(Chord::plain(key), taken));
        let _ = app.update(Message::Chord(Chord::ctrl(key), taken));
    }
    let m = &project(&mut app, id).model;
    assert_eq!(m.explorer.selected.as_deref(), Some("a.txt"));
    assert!(m.explorer.prompt.is_none() && m.explorer.confirm_delete.is_none());
    assert!(
        !m.tabs.shows(&Tab::File("a.txt".into())),
        "Enter opened nothing"
    );
}

#[test]
fn a_press_outside_the_explorer_takes_its_keys_back() {
    let (mut app, _rt, id) = with_explorer();
    project(&mut app, id).model.explorer.focused = true;
    let _ = app.update(Message::Project(id, repo::Msg::InExplorer(true)));
    let _ = app.update(Message::Pressed);
    assert!(project(&mut app, id).model.explorer.focused);
    let _ = app.update(Message::Project(id, repo::Msg::InExplorer(false)));
    let _ = app.update(Message::Pressed);
    assert!(!project(&mut app, id).model.explorer.focused);
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Delete),
        iced::event::Status::Ignored,
    ));
    assert!(project(&mut app, id).model.explorer.selected.is_none());
}

#[test]
fn strips_are_measured_on_change_only_and_forgotten_with_their_group() {
    let (mut app, _rt, id) = with_explorer();
    let _ = app.update(Message::Project(
        id,
        repo_model::Msg::OpenAt("a.txt".into(), 1).into(),
    ));
    let sig = app.tab_strip.strip_sig.clone();
    assert_eq!(sig.0.len(), 1, "one group measured");
    let _ = app.update(Message::TabHover(NOWHERE, Tab::History, false));
    assert_eq!(app.tab_strip.strip_sig, sig, "a hover changes no strip");
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('\\')),
        iced::event::Status::Ignored,
    ));
    let groups: Vec<u32> = project(&mut app, id)
        .model
        .tabs
        .layout()
        .groups()
        .iter()
        .map(|g| g.id)
        .collect();
    assert_eq!(groups.len(), 2);
    assert!(
        groups
            .iter()
            .all(|g| app.tab_strip.strips.contains_key(&(id, *g)))
    );
    let _ = app.update(Message::Chord(
        Chord::ctrl_shift(Key::Char('w')),
        iced::event::Status::Ignored,
    ));
    let left: Vec<u32> = project(&mut app, id)
        .model
        .tabs
        .layout()
        .groups()
        .iter()
        .map(|g| g.id)
        .collect();
    let kept: Vec<u32> = app
        .tab_strip
        .strips
        .keys()
        .filter(|(p, _)| *p == id)
        .map(|(_, g)| *g)
        .collect();
    assert_eq!(kept, left, "the closed group's strip is gone");
}

#[test]
fn a_strip_menu_of_a_project_no_longer_shown_does_nothing() {
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    project(&mut app, ids[0]).model = loaded();
    let _ = app.update(Message::StripMenu {
        project: ids[1],
        group: 0,
        kind: strip::StripKind::Split,
        at: iced::Point::new(10.0, 10.0),
    });
    let _ = app.update(Message::StripNav(menu::Msg::Act(strip::StripAct::Group(
        GroupAction::SplitRight,
    ))));
    assert!(app.tab_strip.strip_menu.is_none());
    assert_eq!(
        project(&mut app, ids[0]).model.tabs.layout().groups().len(),
        1
    );
    let _ = app.update(Message::StripZoom(ids[1], 0));
    assert_eq!(project(&mut app, ids[0]).model.tabs.zoomed(), None);
}

#[test]
fn a_strip_scrolled_away_from_its_start_says_so() {
    let l = theme::Look::DEFAULT;
    let items = strip_items(30, false, 0);
    let (left, right) = (ph(Ui::CaretLeft), ph(Ui::CaretRight));
    let mut ui = crate::testing::simulator(strip::strip(l, &items, None, 100.0, None));
    assert!(ui.find(left.as_str()).is_ok() && ui.find(right.as_str()).is_ok());
    let mut ui = crate::testing::simulator(strip::strip(l, &items, None, 0.0, None));
    assert!(ui.find(left.as_str()).is_err() && ui.find(right.as_str()).is_ok());
    let mut ui = crate::testing::simulator(strip::strip(l, &items, None, f32::MAX, None));
    assert!(ui.find(left.as_str()).is_ok() && ui.find(right.as_str()).is_err());
    let few = strip_items(1, false, 0);
    let mut ui = crate::testing::simulator(strip::strip(l, &few, None, 100.0, None));
    assert!(
        ui.find(left.as_str()).is_err() && ui.find(right.as_str()).is_err(),
        "a strip that fits hides nothing, whatever offset was stored"
    );
}

fn strip_items(n: usize, long: bool, active: usize) -> Vec<TabItem> {
    (0..n)
        .map(|ix| TabItem {
            tab: Tab::File(if long {
                format!("a_rather_long_module_name_{ix}.rs")
            } else {
                format!("f{ix}.rs")
            }),
            slot: strip::TabSlot { group: None, ix },
            icon: crate::tabs::TabIcon::File(crate::icons::Icon::File),
            dirty: false,
            preview: false,
            hovered: false,
            hits: None,
            label: None,
            on: ix == active,
            press: Message::FocusPanel,
            close: Message::FocusPanel,
        })
        .collect()
}

struct Scroller {
    asked: f32,
    stored: f32,
    width: Option<f32>,
    pending: bool,
}

impl Scroller {
    fn step(&mut self, l: theme::Look, items: &[TabItem], bar: f32) -> strip::Geometry {
        let shown = strip::Geometry::of(l, items, bar, self.stored);
        if shown.total > shown.view {
            self.stored = self.asked.min(shown.total - shown.view);
            self.width = Some(shown.view);
        }
        if let Some(view) = self.width.filter(|_| self.pending) {
            self.pending = false;
            if let Some(x) = strip::reveal(l, items, self.stored, view) {
                self.stored = x;
                self.asked = x;
            }
        }
        shown
    }
}

#[test]
fn every_strip_comes_to_rest_at_once_with_its_active_tab_in_full_view() {
    let l = theme::Look::DEFAULT;
    let mut bad = Vec::new();
    for bar in (150..=1000u16).map(f32::from) {
        for n in [1, 2, 4, 9, 17, 30] {
            for active in [0, n / 2, n - 1] {
                for long in [false, true] {
                    let items = strip_items(n, long, active);
                    for start in [0.0, 333.0, 1.0e6] {
                        let mut s = Scroller {
                            asked: start,
                            stored: start,
                            width: None,
                            pending: true,
                        };
                        let shown: Vec<strip::Geometry> =
                            (0..6).map(|_| s.step(l, &items, bar)).collect();
                        let rest = &shown[3];
                        let still = shown[3..].iter().all(|g| g == rest);
                        let w = rest.widths[active];
                        let from: f32 = rest.widths[..active].iter().map(|w| w + 1.0).sum();
                        let seen = w > rest.view
                            || (from >= rest.offset - 0.5
                                && from + w <= rest.offset + rest.view + 0.5);
                        let gutters = !rest.over || (rest.view + 24.0 - bar).abs() < f32::EPSILON;
                        if !(still && seen && gutters) {
                            bad.push(format!(
                                "bar {bar} n {n} active {active} long {long} start {start}: {:?}",
                                shown
                                    .iter()
                                    .map(|g| (g.offset, g.view, g.hidden_left(), g.hidden_right()))
                                    .collect::<Vec<_>>()
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} restless: {:#?}",
        bad.len(),
        &bad[..bad.len().min(5)]
    );
}

fn chord(app: &mut App, c: Chord) {
    let _ = app.update(Message::Chord(c, iced::event::Status::Ignored));
}

fn session_page() -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, ids) = with_projects(&["acme"]);
    let v = project(&mut app, ids[0]);
    v.model = loaded();
    v.rename("acme".into());
    let _ = v.new_terminal();
    (app, rt, ids[0])
}

const AGENT_MARKDOWN: &str = "## Plan\n- run **all** tests\n- then `cargo fmt`";

const AGENT_TASK: &str = "ENG-1 Fix the widget";

fn agent_page() -> (App, tokio::runtime::Runtime, RepoId) {
    use mono_agents::harness::SessionEvent;
    use mono_agents::limits::{Limits, Window};
    let (mut app, rt, id) = session_page();
    let at = std::time::Instant::now();
    let header = session::model::Header {
        task: Some(AGENT_TASK.into()),
        started: Some(at),
        last: Some(at + std::time::Duration::from_secs(3)),
        ..session::model::Header::default()
    };
    let window = |name: &str, used| Window {
        name: name.into(),
        used: Some(used),
        resets_at: None,
    };
    let events = vec![
        SessionEvent::Started {
            model: "model-x".into(),
            mode: String::new(),
            session: "s-1".into(),
            commands: Vec::new(),
        },
        SessionEvent::Context {
            used: Some(36_760),
            window: Some(1_000_000),
        },
        SessionEvent::Limits(Limits {
            windows: vec![window("five_hour", 47.0), window("seven_day", 8.0)],
            limited: false,
            refused: None,
        }),
        SessionEvent::Text {
            text: "Read the widget.".into(),
        },
        SessionEvent::Text {
            text: AGENT_MARKDOWN.into(),
        },
    ];
    let v = project(&mut app, id);
    let _ = v.session_page.seat_agent(header, Some("work"), events);
    (app, rt, id)
}

#[test]
fn new_terminal_in_the_plus_menu_opens_the_session_page() {
    let (mut app, _rt, id) = with_explorer();
    let group = project(&mut app, id).model.tabs.focus_group();
    let _ = app.update(Message::StripMenu {
        project: id,
        group,
        kind: strip::StripKind::Plus,
        at: iced::Point::new(600.0, 40.0),
    });
    let msgs = clicked(&app, "New Terminal");
    apply(&mut app, msgs);
    assert_eq!(app.active_tab(), Some(&Tab::Session));
    assert_eq!(project(&mut app, id).session_page.model.tabs.len(), 1);
    assert!(found(&app, "SHELL is not set"));
}

#[test]
fn ctrl_w_closes_the_terminal_tab_then_the_page() {
    let (mut app, _rt, id) = session_page();
    chord(&mut app, Chord::ctrl(Key::Char('w')));
    assert_eq!(app.active_tab(), Some(&Tab::Session), "the page stays");
    assert!(project(&mut app, id).session_page.model.tabs.is_empty());
    chord(&mut app, Chord::ctrl(Key::Char('w')));
    assert_ne!(app.active_tab(), Some(&Tab::Session));
}

#[test]
fn ctrl_shift_enter_zooms_the_page_and_a_focused_terminal_keeps_its_keys() {
    let (mut app, _rt, id) = session_page();
    chord(&mut app, Chord::ctrl_shift(Key::Enter));
    assert!(project(&mut app, id).session_zoomed());
    assert!(!found(&app, "Assistants"), "the rail is gone");
    let tab = project(&mut app, id).session_page.model.active.unwrap();
    let frame = std::sync::Arc::new(session::grid::GridSnap::default());
    for m in [
        session::Msg::Frame(tab, frame),
        session::Msg::Focus(session::model::Focus::Terminal(tab)),
    ] {
        let _ = app.update(Message::Project(id, repo::Msg::Session(m)));
    }
    assert!(project(&mut app, id).terminal_keys());
    let captured = iced::event::Status::Captured;
    let _ = app.update(Message::Chord(Chord::ctrl(Key::Char('k')), captured));
    assert_eq!(app.overlay, None, "the shell took Ctrl+K");
    chord(&mut app, Chord::ctrl_shift(Key::Enter));
    assert!(!project(&mut app, id).session_zoomed());
    assert!(found(&app, "Assistants"));
}

fn found_two(app: &mut App, id: RepoId) {
    use repo_model::{Done, Results, SearchOut};
    let m = &mut project(app, id).model;
    let hit = |line| mono_git::search::Hit {
        path: "a.txt".into(),
        line,
        col: 1,
        len: 3,
        text: format!("row {line}"),
    };
    let files = repo_model::group(vec![hit(2), hit(9)], |_| Some("x\n".repeat(20)));
    let rows = repo_model::search_rows(&files, &std::collections::HashSet::<String>::new());
    m.search.fields.text = "row".into();
    m.search.current = Some(0);
    m.search.done = Some(Done {
        seq: 1,
        generation: m.latest(),
        out: SearchOut {
            results: Results {
                fields: m.search.effective(),
                files,
                stopped: false,
            },
            rows,
        },
    });
}

#[test]
fn ctrl_shift_f_opens_the_search_tab_and_ctrl_alt_f_still_fetches() {
    let (mut app, _rt, id) = with_explorer();
    chord(&mut app, Chord::ctrl_shift(Key::Char('f')));
    let m = &project(&mut app, id).model;
    assert_eq!(m.tabs.active(), Some(&Tab::Search));
    assert!(m.tabs.search_shown());
    chord(&mut app, Chord::ctrl_alt(Key::Char('f')));
    let m = &project(&mut app, id).model;
    assert!(!m.search.filters, "Fetch is not a toggle");
    assert_eq!(m.tabs.active(), Some(&Tab::Search), "and it opens nothing");
}

#[test]
fn the_search_keys_act_only_while_the_search_tab_is_shown() {
    let (mut app, _rt, id) = with_explorer();
    chord(&mut app, Chord::alt(Key::Char('c')));
    assert!(
        !project(&mut app, id).model.search.fields.case,
        "no tab: no toggle"
    );
    chord(&mut app, Chord::ctrl_shift(Key::Char('f')));
    for (c, check) in [
        (Chord::alt(Key::Char('c')), 0),
        (Chord::alt(Key::Char('w')), 1),
        (Chord::alt(Key::Char('r')), 2),
        (Chord::alt(Key::Char('f')), 3),
        (
            Chord {
                ctrl: true,
                shift: true,
                alt: true,
                key: Key::Char('h'),
            },
            4,
        ),
    ] {
        chord(&mut app, c);
        let s = &project(&mut app, id).model.search;
        let on = [
            s.fields.case,
            s.fields.word,
            s.fields.pattern,
            s.filters,
            s.replace,
        ];
        assert!(on[check], "{c:?}");
    }
    chord(&mut app, Chord::alt(Key::Char('c')));
    assert!(
        !project(&mut app, id).model.search.fields.case,
        "a second press turns it off"
    );
}

#[test]
fn arrows_step_through_the_matches_and_enter_opens_the_current_one() {
    let (mut app, _rt, id) = with_explorer();
    chord(&mut app, Chord::ctrl_shift(Key::Char('f')));
    found_two(&mut app, id);
    chord(&mut app, Chord::plain(Key::Down));
    assert_eq!(project(&mut app, id).model.search.current, Some(1));
    chord(&mut app, Chord::plain(Key::Up));
    chord(&mut app, Chord::plain(Key::Up));
    assert_eq!(project(&mut app, id).model.search.current, Some(1), "wraps");
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Enter),
        iced::event::Status::Captured,
    ));
    assert_eq!(
        project(&mut app, id).model.tabs.active(),
        Some(&Tab::Search),
        "a box that took Enter submitted it itself"
    );
    chord(&mut app, Chord::plain(Key::Enter));
    let m = &project(&mut app, id).model;
    assert_eq!(m.tabs.active(), Some(&Tab::File("a.txt".into())));
    assert!(m.tabs.is_preview(&Tab::File("a.txt".into())));
}

#[test]
fn alt_enter_opens_the_current_matchs_file_pinned() {
    let (mut app, _rt, id) = with_explorer();
    chord(&mut app, Chord::ctrl_shift(Key::Char('f')));
    found_two(&mut app, id);
    chord(&mut app, Chord::alt(Key::Enter));
    let m = &project(&mut app, id).model;
    let tab = Tab::File("a.txt".into());
    assert_eq!(m.tabs.active(), Some(&tab));
    assert!(!m.tabs.is_preview(&tab));
}

#[test]
fn the_search_keys_do_not_reach_an_open_overlay() {
    let (mut app, _rt, id) = with_explorer();
    chord(&mut app, Chord::ctrl_shift(Key::Char('f')));
    chord(&mut app, Chord::ctrl_shift(Key::Char('p')));
    chord(&mut app, Chord::alt(Key::Char('c')));
    assert!(!project(&mut app, id).model.search.fields.case);
}

#[test]
fn the_palette_offers_search_and_go_to_file() {
    let (mut app, _rt, _id) = with_explorer();
    let _ = app.perform(Action::OpenPalette);
    let shown = app.palette.matching();
    assert!(shown.contains(&Action::SearchProject) && shown.contains(&Action::FindFile));
    assert!(shown.contains(&Action::OpenFile));
    let (mut bare, _rt2) = super::tests::app();
    let _ = bare.perform(Action::OpenPalette);
    assert!(
        !bare.palette.matching().contains(&Action::SearchProject),
        "needs a project"
    );
}

#[test]
fn ctrl_t_opens_the_finder_which_takes_the_arrows_ctrl_enter_and_escape() {
    use repo_model::{FinderMsg, Msg as M, SearchMsg};
    let (mut app, _rt, id) = with_explorer();
    chord(&mut app, Chord::ctrl(Key::Char('t')));
    assert!(project(&mut app, id).model.finding.finder().is_some());
    let m = &mut project(&mut app, id).model;
    let files = std::sync::Arc::new(vec!["a.txt".into(), "b.txt".into()]);
    let fx = m.update(M::Search(SearchMsg::Listed(1, Ok(files))));
    let repo_model::Effect::Rank(job) = &fx[0] else {
        panic!("{fx:?}")
    };
    m.update(M::Finder(FinderMsg::Ranked {
        seq: job.seq,
        generation: job.generation,
        files: job.files.clone(),
        order: std::sync::Arc::new(repo_model::rank(&job.query, &job.files, &job.recent)),
    }));
    chord(&mut app, Chord::plain(Key::Down));
    assert_eq!(
        project(&mut app, id)
            .model
            .finding
            .finder()
            .unwrap()
            .selected,
        1
    );
    chord(&mut app, Chord::ctrl(Key::Enter));
    let m = &project(&mut app, id).model;
    let tab = Tab::File("b.txt".into());
    assert_eq!(m.tabs.active(), Some(&tab));
    assert!(!m.tabs.is_preview(&tab), "Ctrl+Enter pins");
    assert!(m.finding.finder().is_none());
    chord(&mut app, Chord::ctrl(Key::Char('t')));
    assert!(project(&mut app, id).model.finding.finder().is_some());
    chord(&mut app, Chord::plain(Key::Escape));
    assert!(
        project(&mut app, id).model.finding.finder().is_none(),
        "Esc closes it"
    );
}

#[test]
fn the_plus_menu_opens_the_search_tab_and_the_finder() {
    let (mut app, _rt, id) = with_explorer();
    for (act, check) in [
        (strip::StripAct::SearchProject, 0),
        (strip::StripAct::OpenFile, 1),
    ] {
        let _ = app.update(Message::StripMenu {
            project: id,
            group: 0,
            kind: strip::StripKind::Plus,
            at: iced::Point::new(10.0, 10.0),
        });
        let _ = app.update(Message::StripNav(menu::Msg::Act(act)));
        let m = &project(&mut app, id).model;
        match check {
            0 => assert_eq!(m.tabs.active(), Some(&Tab::Search)),
            _ => assert!(m.finding.finder().is_some()),
        }
    }
}

#[test]
fn the_search_tab_has_a_magnifier_and_its_title_counts_the_matches() {
    let (mut app, _rt, id) = with_explorer();
    chord(&mut app, Chord::ctrl_shift(Key::Char('f')));
    let items = |app: &App| {
        let v = app.projects.get(&id).unwrap();
        let g = v.model.tabs.layout().group(0).unwrap();
        app.group_items(v, g, true, None)
    };
    let search = |items: Vec<TabItem>| items.into_iter().find(|i| i.tab == Tab::Search).unwrap();
    let before = search(items(&app));
    assert_eq!(
        before.icon,
        crate::tabs::TabIcon::File(crate::icons::Icon::Search)
    );
    assert_eq!(before.hits, None, "no search ended yet");
    found_two(&mut app, id);
    let after = search(items(&app));
    assert_eq!(after.hits, Some(2));
    let l = theme::Look::DEFAULT;
    let mut ui = crate::testing::simulator(strip::strip(l, &[after], None, 0.0, None));
    assert!(ui.find("Project Search · 2").is_ok());
}

#[test]
fn ctrl_w_closes_the_search_tab_and_ctrl_shift_f_opens_it_again_with_its_query_kept() {
    let (mut app, _rt, id) = with_explorer();
    chord(&mut app, Chord::ctrl_shift(Key::Char('f')));
    let m = &mut project(&mut app, id).model;
    m.update(repo_model::Msg::Search(repo_model::SearchMsg::Field(
        repo_model::SearchField::Query,
        "kept".into(),
    )));
    chord(&mut app, Chord::ctrl(Key::Char('w')));
    let m = &project(&mut app, id).model;
    assert!(!m.tabs.shows(&Tab::Search));
    assert!(!m.tabs.search_shown());
    chord(&mut app, Chord::ctrl_shift(Key::Char('f')));
    let m = &project(&mut app, id).model;
    assert_eq!(m.tabs.active(), Some(&Tab::Search));
    assert_eq!(m.search.fields.text, "kept");
}

#[test]
fn the_search_keys_leave_the_explorer_its_arrows_and_yield_to_a_popover() {
    let (mut app, _rt, id) = with_explorer();
    chord(&mut app, Chord::ctrl_shift(Key::Char('f')));
    found_two(&mut app, id);
    project(&mut app, id).model.workspace = WorkspaceTab::Explorer;
    project(&mut app, id).model.explorer.focused = true;
    chord(&mut app, Chord::plain(Key::Down));
    assert_eq!(
        project(&mut app, id).model.search.current,
        Some(0),
        "not stepped"
    );
    chord(&mut app, Chord::alt(Key::Char('c')));
    assert!(
        project(&mut app, id).model.search.fields.case,
        "Alt keys are not the Explorer's"
    );
    project(&mut app, id).model.explorer.focused = false;
    let _ = app.perform(Action::Branches);
    assert!(project(&mut app, id).model.takes_keys());
    chord(&mut app, Chord::alt(Key::Char('w')));
    assert!(!project(&mut app, id).model.search.fields.word);
}

fn with_markdown() -> (App, tokio::runtime::Runtime, RepoId) {
    let (mut app, rt, id) = with_explorer();
    let m = &mut project(&mut app, id).model;
    m.update(repo_model::Msg::OpenAt("a.md".into(), 1));
    let doc = Arc::new(crate::testing::editor_model("a.md", "# A\n"));
    m.update(repo_model::Msg::DocLoaded("a.md".into(), Ok(doc)));
    (app, rt, id)
}

#[test]
fn ctrl_shift_v_opens_the_preview_with_the_markdown_icon() {
    let (mut app, _rt, id) = with_markdown();
    chord(&mut app, Chord::ctrl_shift(Key::Char('v')));
    let tab = Tab::Preview("a.md".into());
    let v = app.projects.get(&id).unwrap();
    assert_eq!(v.model.tabs.active(), Some(&tab));
    let g = v
        .model
        .tabs
        .layout()
        .group(v.model.tabs.focus_group())
        .unwrap();
    let items = app.group_items(v, g, true, None);
    let item = items.iter().find(|i| i.tab == tab).unwrap();
    assert_eq!(
        item.icon,
        crate::tabs::TabIcon::File(crate::icons::Icon::Markdown)
    );
    let mut ui =
        crate::testing::simulator(strip::strip(theme::Look::DEFAULT, &items, None, 0.0, None));
    assert!(ui.find("Preview a.md").is_ok());
}

#[test]
fn a_restored_preview_tab_draws_the_markdown_icon_in_its_box() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    let id = ids[0];
    let mut stored = crate::tabs::Tabs::default();
    stored.open(Tab::File("src/lib.rs".into()));
    stored.open(Tab::Preview("docs/reading.md".into()));
    let layout = Box::new(stored.layout().clone());
    let v = project(&mut app, id);
    v.model = loaded();
    v.model.tabs = crate::tabs::Tabs::default();
    v.model.update(repo_model::Msg::LayoutLoaded(Some(layout)));
    let v = app.projects.get(&id).unwrap();
    let g = v
        .model
        .tabs
        .layout()
        .group(v.model.tabs.focus_group())
        .unwrap();
    let items = app.group_items(v, g, true, None);
    let preview = items
        .iter()
        .find(|i| i.tab == Tab::Preview("docs/reading.md".into()))
        .expect("the preview tab is restored");
    assert_eq!(
        preview.icon,
        crate::tabs::TabIcon::File(crate::icons::Icon::Markdown)
    );
    for ui_size in [13.0, 16.0] {
        let l = theme::Look {
            ui: ui_size,
            ..theme::Look::DEFAULT
        };
        let one = vec![preview.clone()];
        let mut ui = crate::testing::simulator(strip::strip(l, &one, None, 0.0, None));
        let strip_box = ui.find(strip::bar_id()).unwrap().bounds();
        let icon_box = ui.find(strip::icon_id()).unwrap().bounds();
        let side = crate::icons::ui::size(l);
        assert!(
            (icon_box.width - side).abs() < f32::EPSILON,
            "{ui_size}: icon box {icon_box:?}"
        );
        assert!(
            strip_box.contains(icon_box.position())
                && strip_box.contains(iced::Point::new(icon_box.x + side, icon_box.y + side)),
            "{ui_size}: {icon_box:?} outside {strip_box:?}"
        );
    }
}

#[test]
fn a_tab_icon_comes_from_its_path_for_every_tab_kind() {
    use crate::icons::Icon;
    use crate::icons::ui::Ui;
    use crate::tabs::TabIcon;
    use crate::views::repo::diff::DiffKey;
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    let v = project(&mut app, ids[0]);
    for path in ["README.md", "src/lib.rs", "Cargo.toml", "a/b/notes.md"] {
        assert_eq!(
            v.tab_icon(&Tab::Preview(path.into())),
            v.tab_icon(&Tab::File(path.into())),
            "{path}: a preview shows its file's icon"
        );
    }
    assert_eq!(
        v.tab_icon(&Tab::Preview("a.md".into())),
        TabIcon::File(Icon::Markdown)
    );
    assert_eq!(
        v.tab_icon(&Tab::File("a.rs".into())),
        TabIcon::File(Icon::Rust)
    );
    assert_eq!(v.tab_icon(&Tab::Search), TabIcon::File(Icon::Search));
    assert_eq!(v.tab_icon(&Tab::History), TabIcon::File(Icon::Git));
    let git = TabIcon::File(Icon::Git);
    for (tab, want) in [
        (Tab::Session, TabIcon::Glyph(Ui::Sparkle)),
        (Tab::Page(Page::Board), TabIcon::Glyph(Ui::SquaresFour)),
        (Tab::Diff(DiffKey::Commit("0123456789".into())), git),
        (
            Tab::Diff(DiffKey::CommitFile {
                id: "0123456789".into(),
                path: "a.md".into(),
            }),
            git,
        ),
        (
            Tab::Diff(DiffKey::Path {
                section: crate::views::repo::model::Section::Unstaged,
                path: "src/lib.rs".into(),
            }),
            TabIcon::File(Icon::Rust),
        ),
    ] {
        assert_eq!(v.tab_icon(&tab), want, "{tab:?}");
    }
}

#[test]
fn the_preview_segment_swaps_in_place_and_with_alt_splits_right() {
    let (mut app, _rt, id) = with_markdown();
    let sent = clicked(&app, "Preview");
    let open = sent
        .into_iter()
        .find(|m| {
            matches!(
                m,
                Message::Project(
                    _,
                    repo::Msg::Model(repo_model::Msg::Preview(repo_model::PreviewMsg::Open {
                        split: false,
                        ..
                    }))
                )
            )
        })
        .unwrap();
    let _ = app.update(Message::Modifiers(keyboard::Modifiers::ALT));
    let _ = app.update(open);
    let m = &project(&mut app, id).model;
    let groups = m.tabs.layout().groups();
    assert_eq!(groups.len(), 2, "Alt split the group");
    assert_eq!(groups[1].tabs, [Tab::Preview("a.md".into())]);
}

#[test]
fn the_preview_segment_without_alt_swaps_the_tab_and_source_swaps_back() {
    let (mut app, _rt, id) = with_markdown();
    let sent = clicked(&app, "Preview");
    for m in sent {
        let _ = app.update(m);
    }
    let m = &project(&mut app, id).model;
    assert_eq!(m.tabs.active(), Some(&Tab::Preview("a.md".into())));
    assert!(!m.tabs.shows(&Tab::File("a.md".into())), "swapped in place");
    let sent = clicked(&app, "Source");
    for m in sent {
        let _ = app.update(m);
    }
    let m = &project(&mut app, id).model;
    assert_eq!(m.tabs.active(), Some(&Tab::File("a.md".into())));
    assert!(!m.tabs.shows(&Tab::Preview("a.md".into())));
}

#[test]
fn alt_on_the_source_segment_splits_the_file_right() {
    let (mut app, _rt, id) = with_markdown();
    chord(&mut app, Chord::ctrl_shift(Key::Char('v')));
    let sent = clicked(&app, "Source");
    let _ = app.update(Message::Modifiers(keyboard::Modifiers::ALT));
    for m in sent {
        let _ = app.update(m);
    }
    let m = &project(&mut app, id).model;
    let groups = m.tabs.layout().groups();
    assert_eq!(groups.len(), 2, "Alt split the group");
    assert_eq!(groups[1].tabs, [Tab::File("a.md".into())]);
}

fn to_search(app: &mut App, m: search::model::Msg) {
    let _ = app.update(Message::Page(pages::Msg::Search(search::Msg::Model(m))));
}

fn searching(names: &[&str], files: &[&str]) -> (App, tokio::runtime::Runtime, Vec<RepoId>) {
    use search::model::{FileHit, FilesOut, Msg as S};
    let (mut app, rt, ids) = with_projects(names);
    project(&mut app, ids[0]).model = loaded();
    chord(&mut app, Chord::ctrl(Key::Char('k')));
    to_search(&mut app, S::Query("lib".into()));
    let list = Arc::new(files.iter().map(std::path::PathBuf::from).collect());
    for id in &ids[..1] {
        to_search(
            &mut app,
            S::Listed {
                repo: *id,
                generation: 1,
                result: Ok(Arc::clone(&list)),
            },
        );
    }
    let hits = files
        .iter()
        .map(|f| FileHit {
            repo: ids[0],
            project: names[0].into(),
            path: (*f).into(),
            matched: vec![],
            generation: 1,
        })
        .collect();
    let out = FilesOut {
        hits,
        capped: false,
        used: vec![(ids[0], 1)],
    };
    let seq = app.pages.search.model.files_seq();
    to_search(
        &mut app,
        S::Files {
            seq,
            out: Box::new(out),
        },
    );
    (app, rt, ids)
}

#[test]
fn ctrl_k_opens_the_search_page_and_the_palette_stays_on_ctrl_shift_p() {
    let (mut app, _rt, _ids) = with_projects(&["acme"]);
    chord(&mut app, Chord::ctrl(Key::Char('k')));
    assert_eq!(app.front_page(), Some(Page::Search));
    assert!(app.open.contains(&Page::Search));
    assert_eq!(app.overlay, None, "the palette did not open");
    assert!(found(&app, "Search projects, files and sessions"));
    chord(&mut app, Chord::ctrl_shift(Key::Char('p')));
    assert_eq!(app.overlay, Some(Overlay::Palette));
}

#[test]
fn the_rail_search_row_opens_the_page() {
    let (mut app, _rt, _ids) = with_projects(&["acme"]);
    let msgs = clicked(&app, "Search");
    assert!(matches!(
        msgs.as_slice(),
        [Message::Rail(projects::Msg::OpenSearch)]
    ));
    apply(&mut app, msgs);
    assert_eq!(app.front_page(), Some(Page::Search));
}

#[test]
fn alt_digits_pick_modes_and_escape_empties_the_query_on_the_page() {
    use search::model::{Mode, Msg as S};
    let (mut app, _rt, _ids) = with_projects(&["acme"]);
    chord(&mut app, Chord::ctrl(Key::Char('k')));
    to_search(&mut app, S::Query("lib".into()));
    for (digit, mode) in [
        ('4', Mode::Projects),
        ('3', Mode::Files),
        ('2', Mode::Sessions),
        ('1', Mode::All),
    ] {
        chord(&mut app, Chord::alt(Key::Char(digit)));
        assert_eq!(app.pages.search.model.mode(), mode);
    }
    chord(&mut app, Chord::plain(Key::Escape));
    assert_eq!(app.pages.search.model.query(), "");
    assert!(
        app.front_page() == Some(Page::Search),
        "Esc empties the box and keeps the page"
    );
}

#[test]
fn the_arrows_and_enter_of_the_page_reach_its_list() {
    let (mut app, _rt, ids) = searching(&["acme"], &["src/lib.rs", "src/liberty.rs"]);
    assert_eq!(app.pages.search.model.selected(), 1);
    chord(&mut app, Chord::plain(Key::Down));
    assert_eq!(app.pages.search.model.selected(), 2);
    chord(&mut app, Chord::plain(Key::Up));
    assert_eq!(app.pages.search.model.selected(), 1);
    chord(&mut app, Chord::plain(Key::Enter));
    let m = &project(&mut app, ids[0]).model;
    assert_eq!(m.tabs.active(), Some(&Tab::File("src/lib.rs".into())));
}

#[test]
fn a_file_press_opens_it_in_that_projects_editor() {
    let (mut app, _rt, ids) = searching(&["acme", "ledger"], &["src/lib.rs"]);
    to_search(&mut app, search::model::Msg::Press(1));
    assert_eq!(app.rail.model.selected(), Some(ids[0]));
    let m = &project(&mut app, ids[0]).model;
    assert_eq!(m.tabs.active(), Some(&Tab::File("src/lib.rs".into())));
    assert!(
        app.front_page() != Some(Page::Search),
        "the editor's tab is shown"
    );
}

#[test]
fn a_file_press_after_the_snapshot_moved_opens_nothing() {
    let (mut app, _rt, ids) = searching(&["acme"], &["src/lib.rs"]);
    let _ = app.update(Message::Project(
        ids[0],
        repo_model::Msg::Changed(at(7)).into(),
    ));
    let before = project(&mut app, ids[0]).model.tabs.active().cloned();
    to_search(&mut app, search::model::Msg::Press(1));
    let m = &project(&mut app, ids[0]).model;
    assert_eq!(m.tabs.active().cloned(), before);
    assert!(!matches!(m.tabs.active(), Some(Tab::File(_))));
    assert!(
        app.pages
            .search
            .model
            .notice()
            .unwrap()
            .contains("changed underneath"),
        "the page says why"
    );
}

#[test]
fn a_new_snapshot_under_a_shown_search_runs_its_files_again() {
    let (mut app, _rt, ids) = searching(&["acme"], &["src/lib.rs"]);
    let seq = app.pages.search.model.files_seq();
    let _ = app.update(Message::Project(
        ids[0],
        repo_model::Msg::Changed(at(7)).into(),
    ));
    assert!(
        app.pages.search.model.files_seq() > seq,
        "a newer ranking asked for"
    );
}

#[test]
fn a_project_press_shows_that_project() {
    use search::model::{Mode, Msg as S};
    let (mut app, _rt, ids) = with_projects(&["acme", "ledger"]);
    chord(&mut app, Chord::ctrl(Key::Char('k')));
    to_search(&mut app, S::Mode(Mode::Projects));
    to_search(&mut app, S::Query("led".into()));
    to_search(&mut app, S::Press(1));
    assert_eq!(app.rail.model.selected(), Some(ids[1]));
    assert!(app.projects.contains_key(&ids[1]), "it is opened");
}

#[test]
fn a_session_press_shows_its_project_on_the_sessions_tab() {
    use mono_core::domain::SessionId;
    use mono_core::store::sessions::{Found, SessionHit};
    use search::model::Msg as S;
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    project(&mut app, ids[0]).model = loaded();
    project(&mut app, ids[0]).model.workspace = WorkspaceTab::Changes;
    chord(&mut app, Chord::ctrl(Key::Char('k')));
    to_search(&mut app, S::Query("deploy".into()));
    let seq = app.pages.search.model.sessions_seq();
    let hit = SessionHit {
        id: SessionId::new(),
        title: "Deploy".into(),
        repo: Some(ids[0]),
        repo_name: Some("acme".into()),
        harness: "harness-a".into(),
        started_at: 0,
        excerpt: None,
    };
    let result = Ok(Found {
        hits: vec![hit],
        capped: false,
        ..Found::default()
    });
    to_search(&mut app, S::Sessions { seq, result });
    to_search(&mut app, S::Press(1));
    assert_eq!(
        project(&mut app, ids[0]).model.workspace,
        WorkspaceTab::Sessions
    );
}

#[test]
fn leaving_and_reopening_the_page_keeps_the_query_and_searches_again() {
    use search::model::Msg as S;
    let (mut app, _rt, _ids) = with_projects(&["acme"]);
    chord(&mut app, Chord::ctrl(Key::Char('k')));
    to_search(&mut app, S::Query("lib".into()));
    let seq = app.pages.search.model.sessions_seq();
    let _ = app.update(Message::Run(Action::OpenPage(Page::Audit)));
    assert_ne!(app.front_page(), Some(Page::Search));
    chord(&mut app, Chord::ctrl(Key::Char('k')));
    assert_eq!(app.front_page(), Some(Page::Search));
    assert_eq!(app.pages.search.model.query(), "lib");
    assert!(
        app.pages.search.model.sessions_seq() > seq,
        "a fresh search ran"
    );
}

#[test]
fn a_session_press_opens_the_workspace_pane_when_it_is_hidden() {
    use mono_core::domain::SessionId;
    use mono_core::store::sessions::{Found, SessionHit};
    use search::model::Msg as S;
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    project(&mut app, ids[0]).model = loaded();
    project(&mut app, ids[0]).model.workspace = WorkspaceTab::Changes;
    chord(&mut app, Chord::ctrl(Key::Char('k')));
    chord(&mut app, Chord::ctrl(Key::Char('b')));
    assert!(!app.sides.panes.is_open(Pane::Workspace));
    to_search(&mut app, S::Query("deploy".into()));
    let seq = app.pages.search.model.sessions_seq();
    let hit = SessionHit {
        id: SessionId::new(),
        title: "Deploy".into(),
        repo: Some(ids[0]),
        repo_name: Some("acme".into()),
        harness: "harness-a".into(),
        started_at: 0,
        excerpt: None,
    };
    let found = Found {
        hits: vec![hit],
        ..Found::default()
    };
    to_search(
        &mut app,
        S::Sessions {
            seq,
            result: Ok(found),
        },
    );
    to_search(&mut app, S::Press(1));
    assert!(
        app.sides.panes.is_open(Pane::Workspace),
        "the pane is shown"
    );
    assert_eq!(
        project(&mut app, ids[0]).model.workspace,
        WorkspaceTab::Sessions
    );
}

#[test]
fn a_project_press_leaves_the_search_tab_even_for_the_selected_project() {
    use search::model::{Mode, Msg as S};
    let (mut app, _rt, ids) = with_projects(&["acme", "ledger"]);
    assert_eq!(app.rail.model.selected(), Some(ids[0]));
    chord(&mut app, Chord::ctrl(Key::Char('k')));
    assert_eq!(app.front_page(), Some(Page::Search));
    to_search(&mut app, S::Mode(Mode::Projects));
    to_search(&mut app, S::Query("acme".into()));
    to_search(&mut app, S::Press(1));
    assert_eq!(app.rail.model.selected(), Some(ids[0]));
    assert!(
        app.front_page() != Some(Page::Search),
        "the Search tab is closed"
    );
    assert!(!app.open.contains(&Page::Search));
}

mod lint {
    use std::hash::{DefaultHasher, Hash, Hasher};

    use mono_core::diagnostics::{Diagnostic, Severity, Tool};
    use mono_core::settings::Scope;

    use super::*;
    use crate::views::repo::model::RepoAction;

    fn settle(app: &mut App, task: Task<Message>) {
        let mut queue: std::collections::VecDeque<Message> = crate::testing::drain(task).into();
        while let Some(m) = queue.pop_front() {
            queue.extend(crate::testing::drain(app.update(m)));
        }
    }

    fn finding(path: &str, line: u32, severity: Severity) -> Diagnostic {
        Diagnostic {
            path: path.into(),
            line,
            col: None,
            severity,
            tool: Tool::Tflint,
            code: "rule".into(),
            message: "text".into(),
            url: None,
        }
    }

    fn lints_of(id: RepoId, generation: u64, list: Vec<Diagnostic>) -> Lints {
        [(id, (generation, Arc::new(list)))].into_iter().collect()
    }

    fn shown(app: &mut App, id: RepoId) {
        project(app, id).model.snapshot = Some(at(1));
    }

    #[test]
    fn every_project_is_wired_to_the_one_cache() {
        let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
        assert!(project(&mut app, ids[0]).lint_wired());
        let _ = app.open_project(ids[1]);
        assert!(project(&mut app, ids[1]).lint_wired());
    }

    #[test]
    fn delivered_findings_reach_the_open_views_by_generation() {
        let (mut app, _rt, ids) = with_projects(&["acme"]);
        let list = vec![finding("a.tf", 3, Severity::Warning)];
        let _ = app.update(Message::Diagnostics(lints_of(ids[0], 5, list)));
        let model = &project(&mut app, ids[0]).model;
        assert_eq!(model.lint.problems_generation(), 5);
        assert_eq!(model.lint.lint_marks("a.tf").len(), 1);
        let older = vec![finding("a.tf", 1, Severity::Error); 2];
        let _ = app.update(Message::Diagnostics(lints_of(ids[0], 4, older)));
        let model = &project(&mut app, ids[0]).model;
        assert_eq!(
            model.lint.problems_generation(),
            5,
            "an older result is dropped"
        );
        let c = model.lint.lint_totals();
        assert_eq!((c.errors, c.warnings), (0, 1));
        let _ = app.update(Message::Diagnostics(Lints::new()));
        let model = &project(&mut app, ids[0]).model;
        assert!(
            model.lint.lint_marks("a.tf").is_empty(),
            "forgotten by the cache"
        );
    }

    #[test]
    fn a_project_opened_later_gets_the_findings_already_delivered() {
        let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
        let list = vec![finding("b.tf", 2, Severity::Error)];
        let _ = app.update(Message::Diagnostics(lints_of(ids[1], 8, list)));
        assert!(!app.projects.contains_key(&ids[1]));
        let _ = app.open_project(ids[1]);
        let model = &project(&mut app, ids[1]).model;
        assert_eq!(model.lint.problems_generation(), 8);
        assert_eq!(model.lint.lint_marks("b.tf").len(), 1);
    }

    #[test]
    fn the_palette_action_scans_the_shown_project_and_ends_without_a_session() {
        let (mut app, _rt, ids) = with_projects(&["acme"]);
        let none = app.update(Message::Run(Action::Repo(RepoAction::LintNow)));
        assert!(
            crate::testing::drain(none).is_empty(),
            "no snapshot: not offered"
        );
        shown(&mut app, ids[0]);
        let task = app.update(Message::Run(Action::Repo(RepoAction::LintNow)));
        assert!(project(&mut app, ids[0]).model.lint.lint_running());
        settle(&mut app, task);
        assert!(
            !project(&mut app, ids[0]).model.lint.lint_running(),
            "no session: the scan ended at once"
        );
    }

    #[test]
    fn a_lint_switch_scans_its_repository_or_every_open_one() {
        let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
        let _ = app.open_project(ids[1]);
        let one = Message::Settings(views::settings::Msg::LintChanged(Scope::Repo(ids[1])));
        let task = app.update(one);
        assert!(!project(&mut app, ids[0]).model.lint.lint_running());
        assert!(project(&mut app, ids[1]).model.lint.lint_running());
        settle(&mut app, task);
        let task = app.update(Message::Settings(views::settings::Msg::LintChanged(
            Scope::Global,
        )));
        assert!(project(&mut app, ids[0]).model.lint.lint_running());
        assert!(project(&mut app, ids[1]).model.lint.lint_running());
        settle(&mut app, task);
        let other = Scope::Repo(RepoId::new());
        let _ = app.update(Message::Settings(views::settings::Msg::LintChanged(other)));
        assert!(!project(&mut app, ids[0]).model.lint.lint_running());
    }

    #[test]
    fn every_findings_watch_is_one_subscription() {
        let hash = |w: &DiagnosticsWatch| {
            let mut h = DefaultHasher::new();
            w.hash(&mut h);
            h.finish()
        };
        let (a, b) = (
            Arc::new(DiagnosticsCache::new()),
            Arc::new(DiagnosticsCache::new()),
        );
        assert_eq!(hash(&DiagnosticsWatch(a)), hash(&DiagnosticsWatch(b)));
    }

    #[test]
    fn the_subscription_delivers_the_cache_current_findings_then_each_change() {
        use iced::futures::StreamExt;
        use iced::futures::executor::block_on;
        let cache = Arc::new(DiagnosticsCache::new());
        let (bus, id) = (Bus::new(), RepoId::new());
        let ticket = cache.begin();
        let list = vec![finding("a.tf", 1, Severity::Warning)];
        cache.update(&bus, id, ticket, list, &AtomicBool::new(false));
        let mut stream = Box::pin(diagnostics_events(&DiagnosticsWatch(cache.clone())));
        let Some(Message::Diagnostics(first)) = block_on(stream.next()) else {
            panic!("no first delivery");
        };
        assert_eq!(first.get(&id).map(|(g, _)| *g), Some(ticket));
        let ticket = cache.begin();
        cache.update(&bus, id, ticket, Vec::new(), &AtomicBool::new(false));
        let Some(Message::Diagnostics(next)) = block_on(stream.next()) else {
            panic!("no change");
        };
        assert_eq!(next.get(&id).map(|(g, _)| *g), Some(ticket));
        drop(cache);
        assert!(block_on(stream.next()).is_none(), "ends with the cache");
    }

    #[test]
    fn quitting_stops_the_scans_that_are_still_writing() {
        let (mut app, _rt, _ids) = with_projects(&["acme"]);
        assert!(
            !app.background
                .lint_cancel
                .load(std::sync::atomic::Ordering::SeqCst)
        );
        let _ = crate::testing::drain(app.update(Message::CloseRequested));
        assert!(
            app.background
                .lint_cancel
                .load(std::sync::atomic::Ordering::SeqCst)
        );
    }
}

#[test]
fn the_detail_pane_has_a_close_button_that_toggles_it() {
    let (mut app, _rt, _ids) = with_projects(&["acme"]);
    let _ = app.update(Message::Run(Action::TogglePane(Pane::Detail)));
    assert!(app.sides.panes.is_open(Pane::Detail));
    let x = crate::testing::ph(crate::icons::ui::Ui::X);
    let mut ui = wide(&app);
    let pane = ui.find(super::frame::Part::Detail.id()).unwrap().bounds();
    let at = ui
        .find(|c: iced_test::selector::Candidate<'_>| match c {
            iced_test::selector::Candidate::Text {
                content, bounds, ..
            } if content == x && pane.contains(bounds.center()) => Some(bounds.center()),
            _ => None,
        })
        .expect("the pane's X");
    ui.point_at(at);
    let _ = ui.simulate(iced_test::simulator::click());
    let sent: Vec<Message> = ui.into_messages().collect();
    assert!(
        sent.iter()
            .any(|m| matches!(m, Message::Run(Action::TogglePane(Pane::Detail)))),
        "{sent:?}"
    );
}

#[test]
fn booting_over_a_database_reads_the_saved_layout_off_the_ui_thread() {
    use iced::futures::StreamExt;
    use iced_test::runtime::{Action as RuntimeAction, task};
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (_app, boot) = App::boot(Config {
        paths: vec![],
        db: Some(dir.path().join("m.db")),
        bus: Bus::new(),
        agents: crate::testing::wiring(),
        pool: Pool::new(rt.handle().clone()),
        zone: mono_core::zone::LocalZone::utc(),
    });
    let wanted = [
        "RailWidthLoaded",
        "WidthLoaded",
        "IgnoredLoaded",
        "RefreshPeriod",
    ];
    let mut said = String::new();
    let mut stream = Box::pin(task::into_stream(boot).unwrap());
    iced::futures::executor::block_on(async {
        while let Some(action) = stream.next().await {
            if let RuntimeAction::Output(m) = action {
                let _ = write!(said, "{m:?}");
            }
            if wanted.iter().all(|w| said.contains(w)) {
                break;
            }
        }
    });
    for want in wanted {
        assert!(said.contains(want), "{want} in {said}");
    }
}

#[test]
fn a_press_in_the_pipeline_panel_reaches_its_project() {
    use mono_agents::forge::{Job, Pipeline, StageStatus, Status};
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    let id = ids[0];
    let pipeline = Pipeline {
        number: 12,
        url: "https://forge.example.com/acme/x/-/pipelines/12".into(),
        branch: "feat/x".into(),
        status: Status::Failed,
        stages: vec![StageStatus {
            name: "test".into(),
            status: Status::Failed,
        }],
        jobs: vec![Job {
            id: 2,
            name: "unit".into(),
            stage: "test".into(),
            status: Status::Failed,
            url: "https://f.example.com/2".into(),
            allow_failure: false,
        }],
    };
    let v = project(&mut app, id);
    v.model.snapshot = Some(at(1));
    let _ = v.apply(repo::model::Msg::Pipeline(Some(Box::new((4, pipeline)))));
    let _ = v.apply(repo::model::Msg::ToggleCi);
    let sent = clicked(&app, "unit");
    assert!(
        sent.iter()
            .any(|m| matches!(m, Message::Project(p, repo::Msg::Model(_)) if *p == id)),
        "{sent:?}"
    );
}

#[test]
fn quitting_ends_every_open_terminal_first() {
    let (mut app, _rt, id) = session_page();
    let tab = project(&mut app, id).session_page.model.active.unwrap();
    let (probe, notes) = session::term::TermHandle::probe();
    let page = &mut project(&mut app, id).session_page.model;
    assert!(page.shell_ready(tab, std::sync::Arc::new(probe)));
    let _ = app.exit();
    let got: Vec<_> = notes.try_iter().collect();
    assert!(got.contains(&session::term::Note::Shutdown), "{got:?}");
}

#[test]
fn window_buttons_leave_the_app_state_alone() {
    let (mut app, _rt) = app();
    for m in [
        Message::WindowDrag,
        Message::WindowMaximize,
        Message::WindowMinimize,
        Message::WindowResize(window::Direction::South),
    ] {
        let _ = app.update(m);
    }
    assert!(app.window_state.quit.is_none());
}

fn calendar_ready(app: &mut App, project: RepoId) {
    use crate::views::calendar::model::Msg as C;
    let doc = crate::views::calendar::model::tests::sample_doc();
    let _ = app.update(Message::Run(Action::OpenPage(Page::Calendar)));
    let _ = app.update(Message::Page(pages::Msg::Calendar(calendar::Msg::Model(
        C::Loaded {
            generation: 1,
            which: mono_agents::linear::sprint::Which::Active,
            result: Ok(Arc::new(doc)),
        },
    ))));
    let _ = app.update(Message::Page(pages::Msg::Calendar(calendar::Msg::Model(
        C::Select("id-1".into()),
    ))));
    app.pages
        .calendar
        .set_projects(app.rail.model.projects(), Some(project));
}

#[test]
fn the_calendar_ticks_only_while_its_tab_is_shown() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    calendar_ready(&mut app, ids[0]);
    assert!(
        app.pages.calendar.model.ticking(),
        "opening the page starts the loop"
    );
    let _ = app.update(Message::Run(Action::OpenPage(Page::Board)));
    assert!(!app.pages.calendar.model.ticking(), "another tab stops it");
    let _ = app.update(Message::Run(Action::OpenPage(Page::Calendar)));
    assert!(
        app.pages.calendar.model.ticking(),
        "coming back starts it again"
    );
}

fn handoff(repo: RepoId, project: &str) -> calendar::model::detail::Handoff {
    calendar::model::detail::Handoff {
        repo,
        project: project.into(),
        title: "ENG-1 Issue 1".into(),
        prompt: "Work on this Linear issue:".into(),
        checkout: mono_core::settings::Checkout::Worktree,
    }
}

#[test]
fn a_double_send_to_agent_opens_one_session_in_the_project() {
    use crate::views::calendar::model::Msg as C;
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    calendar_ready(&mut app, ids[0]);
    let press = || Message::Page(pages::Msg::Calendar(calendar::Msg::Model(C::SendToAgent)));
    let mut out = crate::testing::drain(app.update(press()));
    out.extend(crate::testing::drain(app.update(press())));
    let sent: Vec<Message> = out
        .into_iter()
        .filter(|m| {
            matches!(
                m,
                Message::Page(pages::Msg::Calendar(calendar::Msg::SendToAgent(_)))
            )
        })
        .collect();
    assert_eq!(sent.len(), 1, "the second press waits");
    assert!(app.pages.calendar.model.sending);
    apply(&mut app, sent);
    assert!(!app.pages.calendar.model.sending, "routed");
    let tabs = &project(&mut app, ids[0]).session_page.model.tabs;
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0].title, "ENG-1 Issue 1");
}

#[test]
fn a_hand_off_to_a_closed_project_starts_when_it_opens() {
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    let _ = app.update(Message::Page(pages::Msg::Calendar(
        calendar::Msg::SendToAgent(handoff(ids[1], "beta")),
    )));
    assert!(app.carried.handoff.is_some(), "waits for beta to open");
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[1])));
    assert!(app.carried.handoff.is_none());
    assert_eq!(project(&mut app, ids[1]).session_page.model.tabs.len(), 1);
}

#[test]
fn a_waiting_hand_off_goes_on_another_project_or_a_failed_open() {
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    let _ = app.update(Message::Page(pages::Msg::Calendar(
        calendar::Msg::SendToAgent(handoff(ids[1], "beta")),
    )));
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[0])));
    assert!(app.carried.handoff.is_none(), "another project was chosen");
    let gone = RepoId::new();
    app.carried.handoff = Some(handoff(gone, "gone"));
    let _ = app.open_project(gone);
    assert!(app.carried.handoff.is_none(), "the open failed");
}

#[test]
fn a_hand_off_to_an_unknown_project_says_so_in_the_calendar() {
    let (mut app, _rt, _ids) = with_projects(&["acme"]);
    let _ = app.update(Message::Page(pages::Msg::Calendar(
        calendar::Msg::SendToAgent(handoff(RepoId::new(), "gone")),
    )));
    let notice = app.pages.calendar.model.notice.clone().unwrap();
    assert_eq!(notice.text, "gone is not a registered project");
    assert!(notice.error && app.carried.handoff.is_none());
}

#[test]
fn file_icons_and_glyphs_share_one_icon_box_size() {
    use crate::tabs::TabIcon;
    for ui_size in [13.0, 16.0] {
        let l = theme::Look {
            ui: ui_size,
            ..theme::Look::DEFAULT
        };
        let side = crate::icons::ui::size(l);
        for icon in [
            TabIcon::File(crate::icons::Icon::Rust),
            TabIcon::Glyph(Ui::Sparkle),
        ] {
            let items = vec![TabItem {
                tab: Tab::File("a.rs".into()),
                slot: NOWHERE,
                icon,
                dirty: false,
                preview: false,
                hovered: false,
                hits: None,
                label: None,
                on: true,
                press: Message::FocusPanel,
                close: Message::FocusPanel,
            }];
            let mut ui = crate::testing::simulator(strip::strip(l, &items, None, 0.0, None));
            let b = ui.find(strip::icon_id()).unwrap().bounds();
            assert!(
                (b.width - side).abs() < 0.5 && (b.height - side).abs() < 0.5,
                "{ui_size} {icon:?}: {b:?}"
            );
        }
    }
}

fn audit_event_of(app: &mut App, id: RepoId, commit: bool) {
    use crate::views::audit::model as am;
    let h = mono_agents::audit::Hit {
        id: 1,
        at: "2026-10-20T06:07:08.000Z".into(),
        session: "0192f0a0-0000-7000-8000-000000000000".into(),
        repo: Some(id.0.to_string()),
        kind: "command".into(),
        actor: "agent".into(),
        subject: "ls".into(),
        cwd: None,
        outcome: "allowed".into(),
        policy_rule: None,
        parent: None,
        source: "shim".into(),
        excerpt: None,
        truncated: false,
        tool_use_id: None,
        tool: None,
        wire_bytes: None,
        hits: None,
    };
    app.pages
        .audit
        .model
        .set_projects(vec![views::audit::Project {
            id,
            name: "acme".into(),
            root: "/nonexistent/acme".into(),
        }]);
    app.pages.audit.model.update(am::Msg::Opened);
    let read = am::Msg::Read {
        generation: 1,
        result: Ok(vec![h.clone()]),
    };
    app.pages.audit.model.update(read);
    app.pages.audit.model.update(am::Msg::Press(1));
    let detail = mono_agents::audit::Detail {
        hit: h,
        payload: None,
        cut: false,
        unreadable: false,
    };
    app.pages.audit.model.update(am::Msg::Detailed {
        generation: 1,
        id: 1,
        result: Ok(Some(Box::new(detail))),
    });
    if commit {
        let line = views::audit::model::CommitLine {
            id: "abc123".into(),
            subject: "base".into(),
            of_file: false,
        };
        app.pages.audit.model.update(am::Msg::Committed {
            generation: 1,
            id: 1,
            result: Ok(Some(line)),
        });
    }
}

#[test]
fn opening_an_audit_events_session_shows_the_projects_sessions_tab() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    audit_event_of(&mut app, ids[0], false);
    project(&mut app, ids[0]).model.workspace = WorkspaceTab::Changes;
    let msg = views::audit::model::Msg::OpenSession;
    let _ = app.update(Message::Page(pages::Msg::Audit(views::audit::Msg::Model(
        msg,
    ))));
    assert_eq!(
        project(&mut app, ids[0]).model.workspace,
        WorkspaceTab::Sessions
    );
}

#[test]
fn copying_an_audit_events_commit_hands_the_clipboard_task_up() {
    let (mut app, _rt, ids) = with_projects(&["acme"]);
    audit_event_of(&mut app, ids[0], true);
    let msg = views::audit::model::Msg::CopyCommit;
    let task = app.update(Message::Page(pages::Msg::Audit(views::audit::Msg::Model(
        msg,
    ))));
    assert!(task.units() > 0, "a clipboard write was queued");
}

#[test]
fn a_press_in_the_zoomed_session_page_reaches_its_project() {
    let (mut app, _rt, id) = session_page();
    chord(&mut app, Chord::ctrl_shift(Key::Enter));
    assert!(project(&mut app, id).session_zoomed());
    let got = clicked(&app, &ph(Ui::Plus));
    let hit = got
        .iter()
        .any(|m| matches!(m, Message::Project(p, repo::Msg::Session(session::Msg::NewShell)) if *p == id));
    assert!(hit, "{got:?}");
}

const NOWHERE: strip::TabSlot = strip::TabSlot {
    group: None,
    ix: usize::MAX,
};

fn slot_of(app: &mut App, id: RepoId, tab: &Tab) -> strip::TabSlot {
    let layout = project(app, id).model.tabs.layout();
    layout
        .groups()
        .iter()
        .find_map(|g| {
            let ix = g.tabs.iter().position(|t| t == tab)?;
            Some(strip::TabSlot {
                group: Some(g.id),
                ix,
            })
        })
        .unwrap()
}

#[test]
fn closing_a_tab_drops_the_strip_hover_and_pressing_one_keeps_it() {
    let (mut app, _rt, id) = with_file("a.txt", false);
    let a = Tab::File("a.txt".into());
    let at = slot_of(&mut app, id, &a);
    let (group, ix) = (at.group.unwrap(), at.ix);
    let split = |act| Message::Project(id, repo_model::Msg::Split(act).into());
    let _ = app.update(Message::TabHover(at, a.clone(), true));
    let _ = app.update(split(SplitAct::Press { group, ix }));
    assert_eq!(app.tab_strip.tab_hover, Some((at, a)), "no tab moved");
    let _ = app.update(split(SplitAct::Close { group, ix }));
    assert_eq!(app.tab_strip.tab_hover, None);
}

#[test]
fn a_preview_replaced_under_a_still_pointer_drops_the_strip_hover() {
    let (mut app, _rt, id) = with_file("a.txt", false);
    let show = |rel: &str| Message::Project(id, repo_model::Msg::ShowFound(rel.into()).into());
    let _ = app.update(show("b.txt"));
    let b = Tab::File("b.txt".into());
    let at = slot_of(&mut app, id, &b);
    let _ = app.update(Message::TabHover(at, b.clone(), true));
    assert_eq!(app.tab_strip.tab_hover, Some((at, b)));
    let _ = app.update(show("c.txt"));
    assert_eq!(slot_of(&mut app, id, &Tab::File("c.txt".into())), at);
    assert_eq!(app.tab_strip.tab_hover, None);
}

#[test]
fn closing_or_opening_another_tab_keeps_the_strip_hover() {
    let (mut app, _rt, id) = with_file("a.txt", false);
    let open = |rel: &str| Message::Project(id, repo_model::Msg::OpenAt(rel.into(), 1).into());
    let _ = app.update(open("b.txt"));
    let a = Tab::File("a.txt".into());
    let at = slot_of(&mut app, id, &a);
    let _ = app.update(Message::TabHover(at, a.clone(), true));
    let b = slot_of(&mut app, id, &Tab::File("b.txt".into()));
    assert!(b.ix > at.ix, "b is after a");
    let split = |act| Message::Project(id, repo_model::Msg::Split(act).into());
    let group = at.group.unwrap();
    let _ = app.update(split(SplitAct::Close { group, ix: b.ix }));
    assert_eq!(
        app.tab_strip.tab_hover,
        Some((at, a.clone())),
        "a closed tab after it"
    );
    let _ = app.update(open("c.txt"));
    assert_eq!(slot_of(&mut app, id, &a), at);
    assert_eq!(
        app.tab_strip.tab_hover,
        Some((at, a)),
        "an opened tab after it"
    );
}

#[test]
fn the_window_profile_picks_which_projects_the_rail_shows() {
    use mono_core::settings::Shelf;
    let (mut app, _rt) = app();
    let project = |n: &str| Project {
        id: RepoId::new(),
        name: n.into(),
        path: format!("/nonexistent/{n}").into(),
        meta: mono_core::domain::RepoMeta::default(),
    };
    let (home, job) = (project("home"), project("job"));
    let shelf = |p: &Project| {
        let mut s = Shelf::default();
        s.members.insert(p.id, String::new());
        s
    };
    let _ = app.update(Message::Rail(
        projects::model::Msg::Loaded {
            job: 1,
            result: Ok(Loaded {
                shelves: [
                    ("Personal".into(), shelf(&home)),
                    ("Work".into(), shelf(&job)),
                ]
                .into(),
                profiles: vec!["Personal".into(), "Work".into()],
                ..Loaded::of(Registry {
                    ungrouped: vec![home.clone(), job.clone()],
                    ..Registry::default()
                })
            }),
        }
        .into(),
    ));
    let shown = |app: &App| -> Vec<RepoId> {
        app.rail
            .model
            .projects()
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    };
    assert_eq!(
        app.rail.model.profile(),
        Some("Personal"),
        "the first profile"
    );
    assert_eq!(shown(&app), [home.id]);
    assert_eq!(app.rail.model.selected(), Some(home.id));
    let _ = app.update(Message::Rail(projects::Msg::PickProfile("Work".into())));
    assert_eq!(shown(&app), [job.id], "a pick swaps the list");
    assert_eq!(app.rail.model.selected(), Some(job.id));
}

#[test]
fn a_banner_click_opens_its_project_session_tab() {
    use crate::notify::Target;
    use crate::views::session::model::Header;
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    let _ = app.update(Message::Rail(projects::model::Msg::Select(ids[1]).into()));
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[1])));
    let v = project(&mut app, ids[1]);
    let first = v
        .session_page
        .seat_agent(Header::default(), None, Vec::new());
    let other = v
        .session_page
        .seat_agent(Header::default(), None, Vec::new());
    assert_eq!(v.session_page.model.active, Some(other));
    let _ = app.update(Message::Rail(projects::model::Msg::Select(ids[0]).into()));
    let states = app.agent_states();
    assert_eq!(states.len(), 2, "both agents are watched: {states:?}");
    let _ = app.open_alert(Target::Session {
        repo: ids[1],
        tab: first,
    });
    assert_eq!(app.rail.model.selected(), Some(ids[1]));
    assert!(matches!(app.active_tab(), Some(Tab::Session)));
    assert_eq!(
        project(&mut app, ids[1]).session_page.model.active,
        Some(first)
    );
    let gone = app.open_alert(Target::Session {
        repo: RepoId::new(),
        tab: 1,
    });
    drop(gone);
    assert_eq!(
        app.rail.model.selected(),
        Some(ids[1]),
        "an unknown project changes nothing"
    );
    let red = |status| {
        let p = mono_agents::forge::Pipeline {
            number: 5,
            url: String::new(),
            branch: "feat/x".into(),
            status,
            stages: Vec::new(),
            jobs: Vec::new(),
        };
        HashMap::from([(ids[0], (1, p))])
    };
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[0])));
    project(&mut app, ids[0]).model = loaded();
    let _ = app.update(Message::Pipelines(red(mono_agents::forge::Status::Running)));
    let _ = app.update(Message::Pipelines(red(mono_agents::forge::Status::Failed)));
    let _ = app.open_alert(Target::Pipeline {
        repo: ids[0],
        number: 5,
    });
    assert_eq!(app.rail.model.selected(), Some(ids[0]));
    assert!(
        project(&mut app, ids[0]).model.ci_open(),
        "the pipeline popover opens"
    );
    let _ = app.open_alert(Target::Pipeline {
        repo: ids[0],
        number: 5,
    });
    assert!(
        project(&mut app, ids[0]).model.ci_open(),
        "a second click keeps it open"
    );
}

#[test]
fn a_session_waiting_for_approval_gets_a_card_and_the_bell_lists_what_happened() {
    use crate::app::alerts::{ALLOW, AlertMsg, BELL_TITLE};
    use crate::notify::Target;
    use crate::notify::delivery::Item;
    use crate::views::session::model::Header;
    const ASK: &str = include_str!("../../../../tests/fixtures/claude/permission-ask.jsonl");
    let ask = ASK
        .lines()
        .filter_map(mono_agents::harness::claude::parse_line)
        .find(|e| matches!(e, mono_agents::harness::SessionEvent::PermissionAsked(_)))
        .unwrap();
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    let _ = app.update(Message::Rail(projects::model::Msg::Select(ids[1]).into()));
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[1])));
    let tab = project(&mut app, ids[1])
        .session_page
        .seat_agent(Header::default(), None, vec![ask]);
    let _ = app.update(Message::Rail(projects::model::Msg::Select(ids[0]).into()));
    let toasts = app.toasts();
    assert_eq!(toasts.len(), 1, "{toasts:?}");
    let target = Target::Session { repo: ids[1], tab };
    assert_eq!(toasts[0].target, target);
    assert!(!toasts[0].question);
    assert_eq!(toasts[0].project, "beta");
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(1400.0, 900.0),
        app.view(),
    );
    ui.click(ALLOW).unwrap();
    let permit = ui
        .into_messages()
        .find(|m| matches!(m, Message::Alert(AlertMsg::Permit(t, _, _, true)) if *t == target))
        .expect("Allow answers the card's request");
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(1400.0, 900.0),
        app.view(),
    );
    ui.click("beta").unwrap();
    assert!(
        ui.into_messages().next().is_some(),
        "the cards leave the rest of the window pressable"
    );
    let _ = app.update(permit);
    app.window_state.focused = true;
    let _ = app.update(Message::Alert(AlertMsg::Toast(target)));
    assert_eq!(app.rail.model.selected(), Some(ids[1]));
    app.alerts.feed.push(Item {
        target,
        title: "Fix the build".into(),
        body: "Agent finished".into(),
        at: 0,
        read: false,
    });
    let _ = app.update(Message::Rail(projects::model::Msg::Select(ids[0]).into()));
    let _ = app.update(Message::Alert(AlertMsg::Bell));
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(1400.0, 900.0),
        app.view(),
    );
    assert!(ui.find(BELL_TITLE).is_ok());
    ui.click("Fix the build").unwrap();
    let open: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(open.as_slice(), [Message::Alert(AlertMsg::BellOpen(0))]),
        "{open:?}"
    );
    for m in open {
        let _ = app.update(m);
    }
    assert_eq!(app.rail.model.selected(), Some(ids[1]));
    assert_eq!(app.alerts.feed.unread(), 0);
    assert!(!app.alerts.bell, "the list closes on a pick");
}

#[test]
fn a_left_release_a_space_release_or_a_lost_focus_ends_a_held_dictation() {
    use iced::keyboard::{self, Key, key};
    use iced::mouse;
    let ends = |e| {
        matches!(
            super::dictation_release(e, iced::event::Status::Ignored, iced::window::Id::unique()),
            Some(Message::DictationReleased)
        )
    };
    let released = |k: Key| {
        iced::Event::Keyboard(keyboard::Event::KeyReleased {
            key: k.clone(),
            modified_key: k,
            physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::CTRL,
        })
    };
    assert!(ends(iced::Event::Mouse(mouse::Event::ButtonReleased(
        mouse::Button::Left
    ))));
    assert!(ends(released(Key::Named(key::Named::Space))));
    assert!(ends(iced::Event::Window(iced::window::Event::Unfocused)));
    assert!(!ends(iced::Event::Mouse(mouse::Event::ButtonReleased(
        mouse::Button::Right
    ))));
    assert!(!ends(released(Key::Named(key::Named::Control))));
}
