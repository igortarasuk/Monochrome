use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use iced::{Size, Task, keyboard, window};
use mono_agents::forge::{PipelineCache, Snapshot as Pipelines, path_runners};
use mono_core::diagnostics::{DiagnosticsCache, Snapshot as Lints};
use mono_core::events::Bus;

use super::bus::BusHandle;
use super::{
    App, Background, Carried, CodePrefs, Message, ProfileState, Sides, TabStrip, WindowState,
    alerts, refreshers,
};
use crate::hud::Hud;
use crate::layout::{self, Panes, Splitter};
use crate::pages::{Env, Msg as PageMsg, Pages};
use crate::palette::Palette;
use crate::pool::Pool;
use crate::refresher::Refresher;
use crate::tabs::Tabs;
use crate::theme::{self, Look};
use crate::views;
use crate::views::projects::ProjectsView;
use crate::views::settings::SettingsView;
use crate::wiring::AgentWiring;

pub(super) struct Config {
    pub(super) paths: Vec<PathBuf>,
    pub(super) db: Option<PathBuf>,
    pub(super) bus: Bus,
    pub(super) agents: AgentWiring,
    pub(super) pool: Pool,
    pub(super) zone: mono_core::zone::LocalZone,
}

fn backend_info(id: window::Id) -> Task<Message> {
    window::run(id, |w| {
        use iced::window::raw_window_handle::RawWindowHandle;
        let windowing = match w.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Wayland(_)) => "wayland",
            Ok(RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)) => "x11",
            _ => "other",
        };
        format!("renderer wgpu, windowing {windowing}")
    })
    .map(Message::Backend)
}

const BLOCKING_JOBS: usize = 32;

impl App {
    pub(super) fn boot(config: Config) -> (Self, Task<Message>) {
        config.agents.publish_team(&config.pool);
        let mut settings = SettingsView::new(config.pool.clone(), config.agents.clone());
        let mut pages = Pages::new(&Env {
            pool: config.pool.clone(),
            db: config.db.clone(),
            zone: config.zone.clone(),
            wiring: config.agents.clone(),
            bus: config.bus.clone(),
        });
        let search_path = config.agents.launch.search_path();
        let quick = views::quick::QuickView::new(config.pool.clone(), config.db.clone());
        let mut rail =
            ProjectsView::new(config.pool.clone(), config.db.clone(), config.zone.clone())
                .with_search_path(config.agents.launch.search_path());
        let glass = boot_glass(config.db.clone());
        let (main, opened) = window::open(window_settings(glass));
        let mut tasks = vec![
            opened.then(backend_info),
            rail.boot(config.paths).map(Message::Rail),
            settings.boot(config.db.clone()).map(Message::Settings),
            pages.monos.open().map(|m| Message::Page(PageMsg::Monos(m))),
        ];
        if let Some(db) = config.db.clone() {
            let db2 = db.clone();
            let db3 = db.clone();
            let db4 = db.clone();
            tasks.push(refreshers::refresh_period(&config.pool, db.clone()));
            tasks.push(config.pool.task(
                move || layout::read_window_profile(&db4),
                |p| Message::WindowProfileLoaded(p.flatten()),
            ));
            tasks.push(config.pool.task(
                move || layout::read_rail_width(&db3),
                |w| Message::RailWidthLoaded(w.flatten()),
            ));
            tasks.push(config.pool.task(
                move || layout::read_width(&db),
                |w| Message::WidthLoaded(w.flatten()),
            ));
            tasks.push(config.pool.task(
                move || layout::read_show_ignored(&db2),
                |v| Message::IgnoredLoaded(v.flatten()),
            ));
        }
        let app = Self {
            window_state: WindowState {
                main: Some(main),
                popup: None,
                tray: super::tray::Tray::default(),
                focused: false,
                modifiers: keyboard::Modifiers::default(),
                quit: None,
            },
            bus: BusHandle(config.bus),
            background: Background {
                diag_cache: config
                    .agents
                    .diagnostics
                    .clone()
                    .unwrap_or_else(|| Arc::new(DiagnosticsCache::new())),
                runners: path_runners(search_path),
                refresh: None,
                refresher: Refresher::default(),
                pipeline_cache: Arc::new(PipelineCache::new()),
                pipelines: Pipelines::new(),
                pipeline_refresher: Refresher::default(),
                lints: Lints::new(),
                lint_cancel: Arc::new(AtomicBool::new(false)),
            },
            agents: config.agents,
            pool: config.pool,
            db: config.db,
            pages,
            open: Vec::new(),
            loose: Tabs::default(),
            sides: Sides {
                panes: Panes::default(),
                splitter: Splitter::default(),
                width: layout::Saved::default(),
                rail_splitter: Splitter::rail(),
                rail_width: layout::Saved::default(),
            },
            code_prefs: CodePrefs {
                show_ignored: true,
                ignored: layout::Saved::default(),
                diff_wrap: true,
                wrap_top: None,
                trailing: mono_core::settings::TrailingNewline::default(),
                inline_blame: true,
                diff_layout: mono_core::settings::DiffLayout::default(),
                soft_wrap: mono_core::settings::SoftWrap::default().wraps(),
            },
            profiles: ProfileState {
                window_profile_write: layout::Saved::default(),
                window_profile: None,
                pages_profile: None,
                leases_sent: Vec::new(),
                profile_menu: false,
            },
            overlay: None,
            palette: Palette::new(),
            hud: Hud::default(),
            rail,
            projects: HashMap::new(),
            alerts: alerts::Alerts::default(),
            settings,
            look: Look::default(),
            tab_strip: TabStrip {
                tab_hover: None,
                strip_menu: None,
                strips: HashMap::new(),
                strip_sig: (Vec::new(), None),
            },
            quick,
            carried: Carried {
                reveal: None,
                handoff: None,
                mono_handoff: None,
            },
            zone: config.zone,
        };
        (app, Task::batch(tasks))
    }
}

pub(super) fn settings() -> iced::Settings {
    iced::Settings {
        default_font: theme::ui_font(),
        default_text_size: Look::default().ui.into(),
        fonts: theme::FONTS
            .into_iter()
            .chain([crate::icons::FONT, crate::icons::ui::FONT])
            .map(Into::into)
            .collect(),
        ..Default::default()
    }
}

pub(super) fn window_settings(glass: bool) -> window::Settings {
    crate::glass::window(
        window::Settings {
            size: Size::new(1280.0, 800.0),
            min_size: Some(Size::new(720.0, 480.0)),
            exit_on_close_request: false,
            decorations: false,
            #[cfg(target_os = "linux")]
            platform_specific: window::settings::PlatformSpecific {
                application_id: "monochrome".into(),
                ..Default::default()
            },
            ..Default::default()
        },
        glass,
    )
}

fn boot_glass(db: Option<PathBuf>) -> bool {
    db.and_then(|p| mono_core::settings::Settings::open_at(&p).ok())
        .and_then(|s| mono_core::settings::GeneralSettings::load(&s).ok())
        .is_some_and(|g| g.glass)
}

pub fn run(
    bus: Bus,
    paths: Vec<PathBuf>,
    zone: mono_core::zone::LocalZone,
    agents: crate::wiring::AgentWiring,
) -> anyhow::Result<()> {
    let db = agents.db.clone();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(BLOCKING_JOBS)
        .thread_name("mono-ui-pool")
        .enable_all()
        .build()?;
    let config = RefCell::new(Some(Config {
        paths,
        db,
        bus,
        agents,
        pool: Pool::new(runtime.handle().clone()),
        zone,
    }));
    iced::daemon(
        move || {
            #[allow(clippy::expect_used, reason = "iced calls boot exactly once")]
            let config = config.borrow_mut().take().expect("booted once");
            App::boot(config)
        },
        App::update,
        App::view_of,
    )
    .title("Monochrome")
    .subscription(App::subscription)
    .settings(settings())
    .theme(|app: &App, _: window::Id| app.look.iced_theme())
    .style(|app: &App, _| crate::glass::style(app.look))
    .run()?;
    runtime.shutdown_background();
    Ok(())
}
