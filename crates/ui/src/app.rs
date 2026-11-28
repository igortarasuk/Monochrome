use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use iced::futures::{Stream, channel::oneshot, stream};
use iced::keyboard::{self, key::Named};
use iced::widget::scrollable::Viewport;
use iced::widget::{column, container, opaque, row, stack};
use iced::window;
use iced::{Element, Length, Size, Subscription, Task};
use mono_agents::forge::{PipelineCache, RunnerFor, Snapshot as Pipelines, path_runners};
use mono_core::diagnostics::{DiagnosticsCache, Snapshot as Lints};
use mono_core::domain::RepoId;
use mono_core::events::{Bus, Event};
use mono_core::layout::splits::Axis;
use mono_core::settings::Scope;
use tokio::sync::broadcast::error::RecvError;

use crate::hud::Hud;
use crate::keymap::{self, Action, Chord, GroupAction, Key};
use crate::kit;
use crate::layout::{self, Pane, Panes, Splitter};
use crate::pages::{Page, PageEvents};
use crate::palette::{self, Palette};
use crate::refresher::{self, Refresher};
use crate::tabs::{SplitAct, Tab, Tabs};
use crate::theme::{self, Look, color};
use crate::views;
use crate::views::audit::{self, AuditView};
use crate::views::board::{self, BoardView};
use crate::views::calendar::{self, CalendarView};
use crate::views::memory::{self, MemoryView};
use crate::views::notes::{self, NotesView};
use crate::views::projects::{self, ProjectsView};
use crate::views::repo::model::{self as repo_model, Trigger, WorkspaceTab};
use crate::views::repo::{self, RepoView, jobs::Pool};
use crate::views::search::{self, SearchView};
use crate::views::secrets::{self, SecretsView};
use crate::views::settings::SettingsView;
use crate::views::skills::{self, SkillsView};
use crate::widgets::{menu, splits};
use quick::QUICK_CHORD;

mod alerts;
mod frame;
mod monos;
mod quick;
mod strip;
mod titlebar;
use strip::TabItem;

struct Config {
    paths: Vec<PathBuf>,
    db: Option<PathBuf>,
    bus: Bus,
    pool: Pool,
    offset: time::UtcOffset,
}

#[derive(Clone, Debug)]
enum Message {
    Chord(Chord, iced::event::Status),
    Pressed,
    Run(Action),
    Bus(Event),
    BusLagged(u64),
    Approval(crate::views::session::Shared<mono_agents::approver::Note>),
    Backend(String),
    Frame(Instant),
    PaletteInput(String),
    PaletteScrolled(crate::widgets::virtual_list::Port),
    Shade,
    Rail(projects::Msg),
    Project(RepoId, repo::Msg),
    Settings(views::settings::Msg),
    Board(board::Msg),
    Calendar(calendar::Msg),
    PlannerReady(Result<crate::views::monos::page::Handoff, String>),
    Search(search::Msg),
    Audit(audit::Msg),
    Skills(skills::Msg),
    Memory(memory::Msg),
    Notes(notes::Msg),
    Secrets(secrets::Msg),
    Monos(views::monos::page::Msg),
    Infra(views::infra::Msg),
    Quick(views::quick::Msg),
    FocusPage(Page),
    ClosePage(Page),
    FocusPanel,
    SplitterPressed,
    RailSplitterPressed,
    SplitterMoved(f32),
    SplitterReleased,
    LetGoSecret,
    Focus(bool),
    WidthLoaded(Option<f32>),
    WidthSaved(Result<(), String>),
    RailWidthLoaded(Option<f32>),
    RailWidthSaved(Result<(), String>),
    IgnoredLoaded(Option<bool>),
    IgnoredSaved(Result<(), String>),
    WindowProfileLoaded(Option<String>),
    WindowProfileSaved(Result<(), String>),
    AlertPermission(Option<crate::notify::Permission>),
    Alert(alerts::AlertMsg),
    Modifiers(keyboard::Modifiers),
    CloseRequested,
    WindowDrag,
    WindowMaximize,
    WindowMinimize,
    WindowResize(window::Direction),
    QuitAnswer(repo_model::Answer),
    TabHover(strip::TabSlot, Tab, bool),
    RefreshSecs(u64),
    RefresherStarted(u64, Result<refresher::Started, String>),
    PipelineRefresherStarted(u64, Result<refresher::Started, String>),
    Pipelines(Pipelines),
    Diagnostics(Lints),
    StripScrolled(RepoId, u32, Viewport),
    StripMenu {
        project: RepoId,
        group: u32,
        kind: strip::StripKind,
        at: iced::Point,
    },
    StripNav(menu::Msg<strip::StripAct>),
    StripZoom(RepoId, u32),
}

#[derive(Clone, Debug, Default)]
struct StripState {
    offset: f32,
    width: Option<f32>,
    seen: Option<(Tab, usize)>,
    pending: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Overlay {
    Palette,
    Settings,
    Quick,
}

struct App {
    bus: BusHandle,
    pool: Pool,
    db: Option<PathBuf>,
    page_events: PageEvents,
    pages: Vec<Page>,
    loose: Tabs,
    panes: Panes,
    splitter: Splitter,
    width_seq: u64,
    width_gate: layout::WriteGate,
    rail_splitter: Splitter,
    rail_width_seq: u64,
    rail_width_gate: layout::WriteGate,
    show_ignored: bool,
    ignored_seq: u64,
    ignored_gate: layout::WriteGate,
    window_profile_seq: u64,
    window_profile_gate: layout::WriteGate,
    diff_wrap: bool,
    wrap_top: Option<(RepoId, usize)>,
    overlay: Option<Overlay>,
    palette: Palette,
    hud: Hud,
    rail: ProjectsView,
    projects: HashMap<RepoId, RepoView>,
    window_profile: Option<String>,
    alerts: alerts::Alerts,
    pages_profile: Option<String>,
    leases_sent: Vec<(String, String)>,
    profile_menu: bool,
    settings: SettingsView,
    look: Look,
    focused: bool,
    trailing: mono_core::settings::TrailingNewline,
    inline_blame: bool,
    diff_layout: mono_core::settings::DiffLayout,
    soft_wrap: bool,
    modifiers: keyboard::Modifiers,
    quit: Option<bool>,
    tab_hover: Option<(strip::TabSlot, Tab)>,
    board: BoardView,
    calendar: CalendarView,
    search: SearchView,
    audit: AuditView,
    skills: SkillsView,
    memory: MemoryView,
    notes: NotesView,
    secrets: SecretsView,
    monos: views::monos::MonosView,
    infra: views::infra::InfraView,
    quick: views::quick::QuickView,
    reveal: Option<(RepoId, String)>,
    handoff: Option<calendar::model::detail::Handoff>,
    mono_handoff: Option<views::monos::page::Handoff>,
    runners: RunnerFor,
    refresh_secs: Option<u64>,
    refresher: Refresher,
    pipeline_cache: Arc<PipelineCache>,
    pipelines: Pipelines,
    pipeline_refresher: Refresher,
    diag_cache: Arc<DiagnosticsCache>,
    lints: Lints,
    lint_cancel: Arc<AtomicBool>,
    offset: time::UtcOffset,
    strip_menu: Option<strip::StripMenu>,
    strips: HashMap<(RepoId, u32), StripState>,
    strip_sig: StripSig,
}

type StripSig = (Vec<(u32, Option<Tab>, usize)>, Option<Tab>);

#[derive(Clone)]
struct BusHandle(Bus);

impl Hash for BusHandle {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "mono-core-bus".hash(state);
    }
}

#[derive(Clone)]
struct PipelineWatch(Arc<PipelineCache>);

impl Hash for PipelineWatch {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "mono-pipeline-cache".hash(state);
    }
}

fn pipeline_events(watch: &PipelineWatch) -> impl Stream<Item = Message> + use<> {
    let mut rx = watch.0.subscribe();
    rx.mark_changed();
    stream::unfold(rx, |mut rx| async move {
        rx.changed().await.ok()?;
        let found = rx.borrow_and_update().clone();
        Some((Message::Pipelines(found), rx))
    })
}

#[derive(Clone)]
struct DiagnosticsWatch(Arc<DiagnosticsCache>);

impl Hash for DiagnosticsWatch {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "mono-diagnostics-cache".hash(state);
    }
}

fn diagnostics_events(watch: &DiagnosticsWatch) -> impl Stream<Item = Message> + use<> {
    let mut rx = watch.0.subscribe();
    rx.mark_changed();
    stream::unfold(rx, |mut rx| async move {
        rx.changed().await.ok()?;
        let found = rx.borrow_and_update().clone();
        Some((Message::Diagnostics(found), rx))
    })
}

fn bus_events(handle: &BusHandle) -> impl Stream<Item = Message> + use<> {
    stream::unfold(handle.0.subscribe(), |mut rx| async move {
        match rx.recv().await {
            Ok(event) => Some((Message::Bus(event), rx)),
            Err(RecvError::Lagged(n)) => Some((Message::BusLagged(n), rx)),
            Err(RecvError::Closed) => None,
        }
    })
}

fn chord_of(event: iced::Event, status: iced::event::Status, _id: window::Id) -> Option<Message> {
    let iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        ..
    }) = event
    else {
        if let iced::Event::Keyboard(keyboard::Event::ModifiersChanged(m)) = event {
            return Some(Message::Modifiers(m));
        }
        if let iced::Event::Mouse(iced::mouse::Event::ButtonPressed(_)) = event {
            return Some(Message::Pressed);
        }
        return match event {
            iced::Event::Window(window::Event::Focused) => Some(Message::Focus(true)),
            iced::Event::Window(window::Event::Unfocused) => Some(Message::Focus(false)),
            _ => None,
        };
    };
    let key = match &key {
        keyboard::Key::Named(Named::Escape) => Key::Escape,
        keyboard::Key::Named(Named::Enter) => Key::Enter,
        keyboard::Key::Named(Named::ArrowUp) => Key::Up,
        keyboard::Key::Named(Named::ArrowDown) => Key::Down,
        keyboard::Key::Named(Named::ArrowLeft) => Key::Left,
        keyboard::Key::Named(Named::ArrowRight) => Key::Right,
        keyboard::Key::Named(Named::Delete) => Key::Delete,
        keyboard::Key::Named(Named::Space) => Key::Char(' '),
        keyboard::Key::Named(named) => Key::F(function_key(*named)?),
        keyboard::Key::Character(c) => {
            let ch = punct_of(physical_key)
                .or_else(|| key.to_latin(physical_key))
                .or_else(|| c.chars().next())?
                .to_lowercase()
                .next()?;
            Key::Char(ch)
        }
        keyboard::Key::Unidentified => return None,
    };
    let chord = Chord {
        ctrl: modifiers.command(),
        shift: modifiers.shift(),
        alt: modifiers.alt(),
        key,
    };
    if status == iced::event::Status::Captured && keymap::editor_takes(&chord) {
        return None;
    }
    Some(Message::Chord(chord, status))
}

fn menu_key(chord: &Chord) -> Option<menu::Key> {
    use menu::Key as K;
    if chord.ctrl || chord.alt || chord.shift {
        return None;
    }
    match chord.key {
        Key::Up => Some(K::Up),
        Key::Down => Some(K::Down),
        Key::Left => Some(K::Left),
        Key::Right => Some(K::Right),
        Key::Enter => Some(K::Enter),
        _ => None,
    }
}

fn explorer_key(chord: &Chord) -> Option<repo_model::ExplorerKey> {
    use repo_model::ExplorerKey as K;
    if chord.alt || chord.shift {
        return None;
    }
    Some(match (chord.ctrl, chord.key) {
        (false, Key::Up) => K::Up,
        (false, Key::Down) => K::Down,
        (false, Key::Left) => K::Left,
        (false, Key::Right) => K::Right,
        (false, Key::Enter) => K::Enter,
        (false, Key::F(2)) => K::Rename,
        (false, Key::Delete) => K::Trash,
        (true, Key::Delete) => K::Delete,
        _ => return None,
    })
}

fn changes_key(chord: &Chord) -> Option<repo_model::ChangesKey> {
    use repo_model::ChangesKey as K;
    if chord.ctrl || chord.alt || chord.shift {
        return None;
    }
    match chord.key {
        Key::Char(' ') => Some(K::Toggle),
        Key::Delete => Some(K::Discard),
        Key::Enter => Some(K::Open),
        _ => None,
    }
}

fn history_key(chord: &Chord, status: iced::event::Status) -> Option<repo_model::HistoryKey> {
    use repo_model::HistoryKey as K;
    let free = status == iced::event::Status::Ignored;
    match (chord.ctrl, chord.shift, chord.alt, chord.key) {
        (false, false, false, Key::Up) => Some(K::Up),
        (false, false, false, Key::Down) => Some(K::Down),
        (false, false, false, Key::Enter) if free => Some(K::Enter),
        (true, false, false, Key::Char('c')) if free => Some(K::Copy),
        _ => None,
    }
}

fn punct_of(physical: keyboard::key::Physical) -> Option<char> {
    use keyboard::key::{Code, Physical};
    match physical {
        Physical::Code(Code::Comma) => Some(','),
        Physical::Code(Code::Backquote) => Some('`'),
        Physical::Code(Code::Backslash) => Some('\\'),
        Physical::Code(Code::BracketLeft) => Some('['),
        Physical::Code(Code::BracketRight) => Some(']'),
        _ => None,
    }
}

fn function_key(named: Named) -> Option<u8> {
    Some(match named {
        Named::F1 => 1,
        Named::F2 => 2,
        Named::F3 => 3,
        Named::F4 => 4,
        Named::F5 => 5,
        Named::F6 => 6,
        Named::F7 => 7,
        Named::F8 => 8,
        Named::F9 => 9,
        Named::F10 => 10,
        Named::F11 => 11,
        Named::F12 => 12,
        _ => return None,
    })
}

fn keyed(id: RepoId, task: Task<repo::Msg>) -> Task<Message> {
    task.map(move |m| Message::Project(id, m))
}

fn refresh_period(db: PathBuf) -> Task<Message> {
    Task::perform(off_ui(move || refresher::read_secs(&db)), |secs| {
        Message::RefreshSecs(secs.unwrap_or(refresher::DEFAULT_SECS))
    })
}

fn off_ui<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> impl Future<Output = Option<T>> {
    let (tx, rx) = oneshot::channel();
    #[cfg(test)]
    let busy = crate::testing::busy();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    async move {
        let r = rx.await.ok();
        #[cfg(test)]
        drop(busy);
        r
    }
}

fn backend_info() -> Task<Message> {
    window::oldest().then(|id| match id {
        Some(id) => window::run(id, |w| {
            use iced::window::raw_window_handle::RawWindowHandle;
            let windowing = match w.window_handle().map(|h| h.as_raw()) {
                Ok(RawWindowHandle::Wayland(_)) => "wayland",
                Ok(RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)) => "x11",
                _ => "other",
            };
            format!("renderer wgpu, windowing {windowing}")
        })
        .map(Message::Backend),
        None => Task::none(),
    })
}

fn faint<'a>(l: Look, s: &str) -> Element<'a, Message> {
    l.text(s.to_owned()).color(color(theme::TEXT_FAINT)).into()
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "the signature iced's listen_with takes"
)]
fn drag_event(
    event: iced::Event,
    _status: iced::event::Status,
    _id: window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
            Some(Message::SplitterMoved(position.x))
        }
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left)) => {
            Some(Message::SplitterReleased)
        }
        _ => None,
    }
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "the signature iced's listen_with takes"
)]
fn let_go_event(
    event: iced::Event,
    _status: iced::event::Status,
    _id: window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left))
        | iced::Event::Window(window::Event::Unfocused) => Some(Message::LetGoSecret),
        _ => None,
    }
}

const NO_PROJECT: &str = "No projects yet. Add a working directory with «+» next to Projects \
                          on the left, or run `monochrome <path>` in a terminal.";

impl App {
    fn boot(config: Config) -> (Self, Task<Message>) {
        crate::wiring::publish_team();
        let mut settings = SettingsView::new(config.pool.clone());
        let board = BoardView::new(config.pool.clone(), config.db.clone());
        let calendar = CalendarView::new(config.pool.clone(), config.db.clone(), config.offset);
        let search = SearchView::new(config.pool.clone(), config.db.clone());
        let audit = AuditView::new(
            config.pool.clone(),
            crate::wiring::current().audit,
            config.db.clone(),
            config.offset,
        );
        let skills = SkillsView::new(config.pool.clone(), config.db.clone(), config.offset);
        let memory = MemoryView::new(config.pool.clone(), config.db.clone(), config.offset);
        let notes = NotesView::new(config.pool.clone(), config.db.clone(), config.offset);
        let secrets = SecretsView::new(config.pool.clone(), config.db.clone(), config.offset);
        let mut monos =
            views::monos::MonosView::new(config.pool.clone(), config.db.clone(), config.offset);
        let infra = views::infra::InfraView::new(config.pool.clone(), config.db.clone());
        let quick = views::quick::QuickView::new(config.pool.clone(), config.db.clone());
        let mut rail = ProjectsView::new(config.pool.clone(), config.db.clone());
        let mut tasks = vec![
            backend_info(),
            rail.boot(config.paths).map(Message::Rail),
            settings.boot(config.db.clone()).map(Message::Settings),
            monos.open().map(Message::Monos),
        ];
        if let Some(db) = config.db.clone() {
            let db2 = db.clone();
            let db3 = db.clone();
            let db4 = db.clone();
            tasks.push(refresh_period(db.clone()));
            tasks.push(Task::perform(
                off_ui(move || layout::read_window_profile(&db4)),
                |p| Message::WindowProfileLoaded(p.flatten()),
            ));
            tasks.push(Task::perform(
                off_ui(move || layout::read_rail_width(&db3)),
                |w| Message::RailWidthLoaded(w.flatten()),
            ));
            tasks.push(Task::perform(
                off_ui(move || layout::read_width(&db)),
                |w| Message::WidthLoaded(w.flatten()),
            ));
            tasks.push(Task::perform(
                off_ui(move || layout::read_show_ignored(&db2)),
                |v| Message::IgnoredLoaded(v.flatten()),
            ));
        }
        let app = Self {
            bus: BusHandle(config.bus),
            pool: config.pool,
            db: config.db,
            page_events: PageEvents::default(),
            pages: Vec::new(),
            loose: Tabs::default(),
            panes: Panes::default(),
            splitter: Splitter::default(),
            width_seq: 0,
            width_gate: layout::WriteGate::default(),
            rail_splitter: Splitter::rail(),
            rail_width_seq: 0,
            rail_width_gate: layout::WriteGate::default(),
            show_ignored: true,
            ignored_seq: 0,
            ignored_gate: layout::WriteGate::default(),
            window_profile_seq: 0,
            window_profile_gate: layout::WriteGate::default(),
            diff_wrap: true,
            wrap_top: None,
            overlay: None,
            palette: Palette::new(),
            hud: Hud::default(),
            rail,
            projects: HashMap::new(),
            window_profile: None,
            alerts: alerts::Alerts::default(),
            pages_profile: None,
            leases_sent: Vec::new(),
            profile_menu: false,
            settings,
            look: Look::default(),
            focused: false,
            trailing: mono_core::settings::TrailingNewline::default(),
            inline_blame: true,
            diff_layout: mono_core::settings::DiffLayout::default(),
            soft_wrap: mono_core::settings::SoftWrap::default().wraps(),
            modifiers: keyboard::Modifiers::default(),
            quit: None,
            tab_hover: None,
            board,
            calendar,
            search,
            audit,
            skills,
            memory,
            notes,
            secrets,
            monos,
            infra,
            quick,
            reveal: None,
            handoff: None,
            mono_handoff: None,
            runners: path_runners(),
            refresh_secs: None,
            refresher: Refresher::default(),
            pipeline_cache: Arc::new(PipelineCache::new()),
            pipelines: Pipelines::new(),
            pipeline_refresher: Refresher::default(),
            diag_cache: crate::wiring::current()
                .diagnostics
                .unwrap_or_else(|| Arc::new(DiagnosticsCache::new())),
            lints: Lints::new(),
            lint_cancel: Arc::new(AtomicBool::new(false)),
            offset: config.offset,
            strip_menu: None,
            strips: HashMap::new(),
            strip_sig: (Vec::new(), None),
        };
        (app, Task::batch(tasks))
    }

    fn selected(&self) -> Option<&RepoView> {
        self.projects.get(&self.rail.model.selected()?)
    }

    fn on_selected(&mut self, f: impl FnOnce(&mut RepoView) -> Task<repo::Msg>) -> Task<Message> {
        let Some(id) = self.rail.model.selected() else {
            return Task::none();
        };
        match self.projects.get_mut(&id) {
            Some(v) => keyed(id, f(v)),
            None => Task::none(),
        }
    }

    fn open_project(&mut self, id: RepoId) -> Task<Message> {
        self.handoff.take_if(|h| h.repo != id);
        self.mono_handoff.take_if(|h| h.repo != id);
        for (other, v) in &mut self.projects {
            if *other != id {
                let _ = v.apply(repo_model::Msg::Pop(repo_model::PopMsg::Close));
            }
        }
        let task = if let Some(v) = self.projects.get_mut(&id) {
            v.relayout()
        } else {
            let Some(p) = self.rail.model.project(id) else {
                self.handoff = None;
                self.mono_handoff = None;
                return Task::none();
            };
            let mut v = RepoView::new(
                id,
                p.name.clone(),
                p.path.clone(),
                self.db.clone(),
                self.pool.clone(),
                self.bus.0.clone(),
            );
            v = v
                .with_runners(self.runners.clone())
                .with_lint(self.diag_cache.clone(), self.lint_cancel.clone())
                .with_offset(self.offset);
            v.follow(self.look);
            let _ = v.apply(repo_model::Msg::ShowIgnored(self.show_ignored));
            let _ = v.apply(repo_model::Msg::Trailing(self.trailing));
            let _ = v.apply(repo_model::Msg::InlineBlame(self.inline_blame));
            let _ = v.apply(repo_model::Msg::SoftWrap(self.soft_wrap));
            let layout = repo_model::DiffMsg::Default(self.diff_layout);
            let _ = v.apply(repo_model::Msg::DiffView(layout));
            let wrap = repo_model::DiffMsg::Wrap {
                on: self.diff_wrap,
                top: None,
            };
            let _ = v.apply(repo_model::Msg::DiffView(wrap));
            let mut boot = v.boot();
            if let Some((_, branch)) = self.reveal.take_if(|(r, _)| *r == id) {
                boot = Task::batch([boot, v.apply(repo_model::Msg::RevealBranch(branch))]);
            }
            if let Some(h) = self.handoff.take_if(|h| h.repo == id) {
                boot = Task::batch([boot, v.send_to_agent(h.title, h.prompt, h.checkout)]);
            }
            if let Some(h) = self.mono_handoff.take_if(|h| h.repo == id) {
                boot = Task::batch([boot, v.send_mono(h.title, *h.start)]);
            }
            let known = self.pipelines.get(&id).cloned().map(Box::new);
            boot = Task::batch([boot, v.apply(repo_model::Msg::Pipeline(known))]);
            let found = self.lints.get(&id).cloned().map(Box::new);
            boot = Task::batch([boot, v.apply(repo_model::Msg::Diagnostics(found))]);
            v.set_face(projects::model::project_face(p));
            self.projects.insert(id, v);
            boot
        };
        task.map(move |m| Message::Project(id, m))
    }

    fn sync_names(&mut self) {
        for (id, view) in &mut self.projects {
            if let Some(p) = self.rail.model.project(*id) {
                if p.name != view.name() {
                    view.rename(p.name.clone());
                }
                view.set_face(projects::model::project_face(p));
            }
        }
    }

    fn discard_late(&self, msg: repo::Msg) -> Task<Message> {
        match msg {
            repo::Msg::Started(Ok(repo::jobs::SessionRef(session))) => {
                Task::perform(self.pool.run(move || drop(session)), |_| ()).discard()
            }
            _ => Task::none(),
        }
    }

    fn stop_project(&mut self, id: RepoId) -> Task<Message> {
        match self.projects.remove(&id).and_then(RepoView::into_session) {
            Some(session) => Task::perform(self.pool.run(move || drop(session)), |_| ()).discard(),
            None => Task::none(),
        }
    }

    fn guard_project(&mut self, id: RepoId, intent: projects::model::Intent) -> Task<Message> {
        let dirty = self
            .projects
            .get(&id)
            .map(|v| v.model.dirty_files())
            .unwrap_or_default();
        let msg = if dirty.is_empty() {
            projects::model::Msg::Proceed(id, intent)
        } else {
            projects::model::Msg::Refuse(format!("Save or close first: {}", dirty.join(", ")))
        };
        self.rail.update(msg.into()).map(Message::Rail)
    }

    fn set_show_ignored(&mut self, show: bool) -> Task<Message> {
        self.show_ignored = show;
        Task::batch(
            self.projects
                .iter_mut()
                .map(|(id, v)| keyed(*id, v.apply(repo_model::Msg::ShowIgnored(show)))),
        )
    }

    fn set_diff_wrap(&mut self, on: bool, pressed: Option<(RepoId, usize)>) -> Task<Message> {
        self.diff_wrap = on;
        Task::batch(self.projects.iter_mut().map(|(id, v)| {
            let top = pressed.filter(|(p, _)| p == id).map(|(_, top)| top);
            let wrap = repo_model::DiffMsg::Wrap { on, top };
            keyed(*id, v.apply(repo_model::Msg::DiffView(wrap)))
        }))
    }

    fn follow_wrap_setting(&mut self, on: bool) -> Task<Message> {
        if self.diff_wrap == on {
            return Task::none();
        }
        let pressed = self.wrap_top.take();
        self.set_diff_wrap(on, pressed)
    }

    fn set_look(&mut self, look: Look) {
        self.look = look;
        self.rail.follow(look);
        self.settings.follow(look);
        self.palette.follow(look);
        self.board.follow(look);
        self.calendar.follow(look);
        self.search.follow(look);
        self.audit.follow(look);
        self.skills.follow(look);
        self.memory.follow(look);
        self.notes.follow(look);
        self.secrets.follow(look);
        self.monos.follow(look);
        self.infra.follow(look);
        for v in self.projects.values_mut() {
            v.follow(look);
        }
    }

    fn relayout_selected(&mut self) -> Task<Message> {
        let Some(id) = self.rail.model.selected() else {
            return Task::none();
        };
        self.projects
            .get_mut(&id)
            .map_or_else(Task::none, |v| v.relayout().discard())
    }

    fn tabs(&self) -> &Tabs {
        self.selected().map_or(&self.loose, |v| &v.model.tabs)
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.tabs()
            .active()
            .filter(|t| !matches!(t, Tab::Page(p) if !self.pages.contains(p)))
    }

    fn focus_tab(&mut self, tab: Tab) -> Task<Message> {
        if self.selected().is_some() {
            self.on_selected(|v| v.apply(repo_model::Msg::FocusTab(tab)))
        } else {
            self.loose.focus(&tab);
            Task::none()
        }
    }

    fn close_page(&mut self, p: Page) -> Task<Message> {
        self.pages.retain(|q| *q != p);
        if p == Page::Audit {
            let _ = self.audit.model.update(audit::model::Msg::Closed);
        }
        self.loose.close(&Tab::Page(p));
        let tab = Tab::Page(p);
        Task::batch(self.projects.iter_mut().map(|(id, v)| {
            let id = *id;
            v.apply(repo_model::Msg::CloseTab(tab.clone()))
                .map(move |m| Message::Project(id, m))
        }))
    }

    fn workspace_released(&mut self) -> Task<Message> {
        let Some(width) = self.splitter.release() else {
            return Task::none();
        };
        let relayout = self.relayout_selected();
        match self.db.clone() {
            Some(db) => {
                self.width_seq += 1;
                let (seq, gate) = (self.width_seq, self.width_gate.clone());
                Task::batch([
                    relayout,
                    Task::perform(
                        off_ui(move || layout::write_width(&db, width, seq, &gate)),
                        |r| Message::WidthSaved(r.unwrap_or(Err("width writer died".into()))),
                    ),
                ])
            }
            None => relayout,
        }
    }

    fn rail_released(&mut self) -> Task<Message> {
        let Some(width) = self.rail_splitter.release() else {
            return Task::none();
        };
        let relayout = self.relayout_selected();
        match self.db.clone() {
            Some(db) => {
                self.rail_width_seq += 1;
                let (seq, gate) = (self.rail_width_seq, self.rail_width_gate.clone());
                Task::batch([
                    relayout,
                    Task::perform(
                        off_ui(move || layout::write_rail_width(&db, width, seq, &gate)),
                        |r| Message::RailWidthSaved(r.unwrap_or(Err("width writer died".into()))),
                    ),
                ])
            }
            None => relayout,
        }
    }

    fn show_pane(&mut self, pane: Pane) -> Task<Message> {
        if self.panes.is_open(pane) {
            Task::none()
        } else {
            self.perform(Action::TogglePane(pane))
        }
    }

    fn board_shown(&self) -> bool {
        self.active_tab() == Some(&Tab::Page(Page::Board))
    }

    fn page_shown(&self) -> bool {
        self.board_shown()
            || self.calendar_shown()
            || self.search_shown()
            || self.audit_shown()
            || self.secrets_shown()
    }

    fn secrets_shown(&self) -> bool {
        self.active_tab() == Some(&Tab::Page(Page::Vault))
    }

    fn audit_shown(&self) -> bool {
        self.active_tab() == Some(&Tab::Page(Page::Audit))
    }

    fn memory_shown(&self) -> bool {
        self.active_tab() == Some(&Tab::Page(Page::Memory))
    }

    fn audit_projects(&mut self) {
        let projects = self
            .rail
            .model
            .searchable()
            .into_iter()
            .map(|(p, _)| audit::Project {
                id: p.id,
                name: p.name.clone(),
                root: p.path.clone(),
            })
            .collect();
        self.audit.model.set_projects(projects);
        self.audit.model.set_who(self.secrets_who());
    }

    fn secrets_projects(&mut self) {
        let projects = self
            .rail
            .model
            .searchable()
            .into_iter()
            .map(|(p, _)| secrets::model::Project {
                id: p.id,
                name: p.name.clone(),
            })
            .collect();
        self.secrets.model.set_projects(projects);
        self.secrets.model.set_who(self.secrets_who());
    }

    fn secrets_who(&self) -> Option<String> {
        match self.window_who() {
            mono_core::store::profiles::Profiled::Only(d) => d,
            mono_core::store::profiles::Profiled::Any => None,
        }
    }

    fn audit_apply(&mut self, msg: audit::Msg) -> Task<Message> {
        let (task, acts) = self.audit.update(msg);
        let acts: Vec<Task<Message>> = acts.into_iter().map(|a| self.audit_act(a)).collect();
        Task::batch([task.map(Message::Audit), Task::batch(acts)])
    }

    fn audit_model(&mut self, msg: audit::model::Msg) -> Task<Message> {
        self.audit_apply(audit::Msg::Model(msg))
    }

    fn notes_apply(&mut self, msg: notes::Msg) -> Task<Message> {
        let (task, acts) = self.notes.update(msg);
        let acts = acts.into_iter().map(|a| match a {
            notes::Act::Session { repo, id } => self.audit_act(audit::Act::Session { repo, id }),
        });
        let acts: Vec<Task<Message>> = acts.collect();
        Task::batch([task.map(Message::Notes), Task::batch(acts)])
    }

    fn profile_names(&self) -> Vec<String> {
        let rail = self.rail.model.profiles();
        if !rail.is_empty() {
            return rail.to_vec();
        }
        self.projects
            .values()
            .map(RepoView::profile_names)
            .find(|n| !n.is_empty())
            .unwrap_or_default()
    }

    fn shelve_rail(&mut self) -> Task<Message> {
        if !self.rail.model.is_loaded() {
            return Task::none();
        }
        let want = self
            .window_profile()
            .filter(|p| self.rail.model.profiles().contains(p));
        if self.rail.model.profile() == want.as_deref() {
            return Task::none();
        }
        let msg = projects::Msg::Model(projects::model::Msg::Profile(want));
        self.rail.update(msg).map(Message::Rail)
    }

    pub(crate) fn window_profile(&self) -> Option<String> {
        let names = self.profile_names();
        let known = |n: &String| names.contains(n);
        self.window_profile.clone().filter(known).or_else(|| {
            self.selected()
                .and_then(|v| v.session_page.default_profile().map(str::to_owned))
                .filter(known)
                .or_else(|| names.first().cloned())
        })
    }

    fn profile_bar(&self) -> Option<projects::profile_bar::Bar> {
        let window = self.window_profile()?;
        let live: Vec<_> = self
            .projects
            .values()
            .flat_map(RepoView::live_by_profile)
            .collect();
        Some(projects::profile_bar::Bar {
            window,
            loads: projects::profile_bar::loads(&self.profile_names(), &live),
            open: self.profile_menu,
        })
    }

    pub(crate) fn pick_profile(&mut self, name: String) -> Task<Message> {
        self.window_profile = Some(name.clone());
        let Some(db) = self.db.clone() else {
            return Task::none();
        };
        self.window_profile_seq += 1;
        let (seq, gate) = (self.window_profile_seq, self.window_profile_gate.clone());
        Task::perform(
            off_ui(move || layout::write_window_profile(&db, &name, seq, &gate)),
            |r| Message::WindowProfileSaved(r.unwrap_or(Err("profile writer died".into()))),
        )
    }

    fn window_who(&self) -> mono_core::store::profiles::Profiled {
        use mono_core::store::profiles::Profiled;
        let Some(name) = self.window_profile() else {
            return Profiled::Any;
        };
        let profile = self
            .projects
            .values()
            .find_map(|v| v.session_page.profile_named(&name));
        let who = mono_agents::harness::profiles::identity(
            profile.as_ref(),
            &crate::wiring::current().home,
        );
        Profiled::Only(who)
    }

    fn profile_pages(&mut self) -> Task<Message> {
        self.pages_profile = self.window_profile();
        let who = self.window_who();
        let dir = match &who {
            mono_core::store::profiles::Profiled::Only(d) => d.clone(),
            mono_core::store::profiles::Profiled::Any => None,
        };
        self.search.set_profile(dir);
        let reread = self.secrets.model.set_who(self.secrets_who()) && self.secrets_shown();
        self.audit.model.set_who(self.secrets_who());
        Task::batch([
            if reread {
                self.secrets.open().map(Message::Secrets)
            } else {
                Task::none()
            },
            self.memory.set_profile(who.clone()).map(Message::Memory),
            self.notes.set_profile(who.clone()).map(Message::Notes),
            self.skills.set_profile(who).map(Message::Skills),
        ])
    }

    fn sync_place(&mut self) -> Task<Message> {
        let place = (self.window_profile(), self.window_who());
        self.settings
            .sync
            .place(self.db.clone(), place)
            .map(|m| Message::Settings(views::settings::Msg::Sync(m)))
    }

    fn spread_leases(&mut self) -> Task<Message> {
        self.memory.log_locked = matches!(
            views::settings::sync::log_of(self.settings.sync.status()),
            views::settings::sync::Log::Locked(_)
        );
        let sessions: Vec<String> = self
            .settings
            .sync
            .status()
            .map(|s| s.leases.iter().map(|l| l.session.clone()).collect())
            .unwrap_or_default();
        for s in sessions {
            if !self.settings.sync.titles.contains_key(&s) {
                let t = self.session_title(&s);
                self.settings.sync.titles.insert(s, t);
            }
        }
        let lost = self.settings.sync.lost();
        if lost == self.leases_sent {
            return Task::none();
        }
        self.leases_sent.clone_from(&lost);
        Task::batch(self.projects.keys().map(|id| {
            let msg = repo::Msg::Session(views::session::Msg::LeasesLost(lost.clone()));
            Task::done(Message::Project(*id, msg))
        }))
    }

    pub(crate) fn session_title(&self, session: &str) -> String {
        self.projects
            .values()
            .find_map(|v| v.session_page.model.title_of_session(session))
            .unwrap_or_else(|| session.chars().take(8).collect())
    }

    fn spread_profile(&mut self) -> Task<Message> {
        let window = self.window_profile();
        let reads = self
            .projects
            .iter_mut()
            .map(|(id, v)| keyed(*id, v.set_window_profile(window.clone())));
        Task::batch(reads.collect::<Vec<_>>())
    }

    fn working(&self) -> Vec<projects::working::Working> {
        let mut out: Vec<projects::working::Working> = self
            .projects
            .iter()
            .flat_map(|(repo, v)| {
                let project = v.name().to_owned();
                v.session_page
                    .model
                    .live()
                    .into_iter()
                    .filter(|t| t.working && v.session_page.shows_id(t.tab))
                    .map(move |t| projects::working::Working {
                        repo: *repo,
                        tab: t.tab,
                        title: t.about.unwrap_or(t.title),
                        project: project.clone(),
                        avatar: t.avatar,
                        face: t.face,
                    })
            })
            .collect();
        out.sort_by(|a, b| (&a.project, a.tab).cmp(&(&b.project, b.tab)));
        out
    }

    fn audit_act(&mut self, act: audit::Act) -> Task<Message> {
        match act {
            audit::Act::Session { repo, id } => {
                let shown = self.show_project(repo);
                let tab = self.perform(Action::Workspace(WorkspaceTab::Sessions));
                let key = crate::views::repo::start::RowKey::Stored(id);
                let row = self.projects.get_mut(&repo).map_or_else(Task::none, |v| {
                    v.update(repo::Msg::Start(crate::views::repo::start::Msg::Row(key)))
                        .map(move |m| Message::Project(repo, m))
                });
                Task::batch([shown, tab, row])
            }
            audit::Act::Copy(text) => iced::clipboard::write(text),
        }
    }

    fn audit_why(&mut self, path: String) -> Task<Message> {
        let shown = self.perform(Action::OpenPage(Page::Audit));
        Task::batch([shown, self.audit_model(audit::model::Msg::Why(path))])
    }

    fn search_shown(&self) -> bool {
        self.active_tab() == Some(&Tab::Page(Page::Search))
    }

    fn search_known(&self) -> Vec<search::Known> {
        self.rail
            .model
            .searchable()
            .into_iter()
            .map(|(p, group)| search::Known {
                id: p.id,
                name: p.name.clone(),
                group: group.map(str::to_owned),
                root: p.path.clone(),
                generation: self.projects.get(&p.id).map_or(0, |v| v.model.latest()),
            })
            .collect()
    }

    fn search_stamp(&self) -> Option<(usize, u64)> {
        (self.search_shown() && self.search.model.has_query()).then(|| {
            let sum = self.projects.values().map(|v| v.model.latest()).sum();
            (self.projects.len(), sum)
        })
    }

    fn search_apply(&mut self, msg: search::Msg) -> Task<Message> {
        let known = self.search_known();
        let (task, acts) = self.search.update(msg, &known);
        let acts: Vec<Task<Message>> = acts.into_iter().map(|a| self.search_act(a)).collect();
        Task::batch([task.map(Message::Search), Task::batch(acts)])
    }

    fn search_model(&mut self, msg: search::model::Msg) -> Task<Message> {
        self.search_apply(search::Msg::Model(msg))
    }

    fn show_project(&mut self, id: RepoId) -> Task<Message> {
        let select = self.perform(Action::SelectProject(id));
        let open = self.open_project(id);
        Task::batch([select, open])
    }

    fn search_act(&mut self, act: search::Act) -> Task<Message> {
        match act {
            search::Act::Project(id) => {
                let shown = self.show_project(id);
                Task::batch([shown, self.close_page(Page::Search)])
            }
            search::Act::File { repo, path } => {
                let shown = self.show_project(repo);
                let file = self.projects.get_mut(&repo).map_or_else(Task::none, |v| {
                    keyed(repo, v.apply(repo_model::Msg::ShowFound(path)))
                });
                Task::batch([shown, file])
            }
            search::Act::Session { repo, .. } => {
                let shown = self.show_project(repo);
                let tab = self.perform(Action::Workspace(WorkspaceTab::Sessions));
                Task::batch([shown, tab])
            }
        }
    }

    fn calendar_shown(&self) -> bool {
        self.active_tab() == Some(&Tab::Page(Page::Calendar))
    }

    fn jump(&mut self, repo: RepoId, branch: String) -> Task<Message> {
        let shown = self
            .rail
            .model
            .project(repo)
            .is_some_and(|p| !p.meta.archived);
        if !shown {
            let why = format!("{branch}: its project is not registered or is archived");
            return self
                .board
                .apply(board::model::Msg::JumpRefused(why))
                .map(Message::Board);
        }
        let select = self.perform(Action::SelectProject(repo));
        let panes = self.show_pane(Pane::Workspace);
        let reveal = if let Some(v) = self.projects.get_mut(&repo) {
            keyed(repo, v.apply(repo_model::Msg::RevealBranch(branch)))
        } else {
            self.reveal = Some((repo, branch));
            Task::none()
        };
        Task::batch([select, panes, reveal])
    }

    fn send_to_agent(&mut self, h: calendar::model::detail::Handoff) -> Task<Message> {
        let repo = h.repo;
        let refused = match self.rail.model.project(repo) {
            None => Some(format!("{} is not a registered project", h.project)),
            Some(p) if p.meta.archived => Some(format!("{} is archived", p.name)),
            Some(_) => None,
        };
        let told = self
            .calendar
            .apply(calendar::model::Msg::Sent(
                refused.clone().map_or(Ok(()), Err),
            ))
            .map(Message::Calendar);
        if refused.is_some() {
            return told;
        }
        self.handoff = None;
        let select = self.perform(Action::SelectProject(repo));
        let start = if let Some(v) = self.projects.get_mut(&repo) {
            keyed(repo, v.send_to_agent(h.title, h.prompt, h.checkout))
        } else {
            self.handoff = Some(h);
            Task::none()
        };
        Task::batch([told, select, start])
    }

    fn close_popover(&mut self) -> Task<Message> {
        self.on_selected(|v| v.apply(repo_model::Msg::Pop(repo_model::PopMsg::Close)))
    }

    fn perform(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::OpenPalette => {
                let closed = self.close_popover();
                let repo = self
                    .rail
                    .model
                    .selected()
                    .and_then(|id| self.projects.get(&id));
                self.palette.open(|a| match a {
                    Action::Repo(r) => repo.is_some_and(|v| v.available(r)),
                    Action::Board(b) => self.board.available(b),
                    Action::Calendar(c) => self.calendar.available(c),
                    Action::Workspace(_)
                    | Action::Primary(_)
                    | Action::Group(_)
                    | Action::FocusExplorer
                    | Action::History
                    | Action::HistoryHead
                    | Action::Branches
                    | Action::OpenFile
                    | Action::FindFile
                    | Action::SearchProject
                    | Action::CloseTab => repo.is_some(),
                    _ => true,
                });
                self.overlay = Some(Overlay::Palette);
                closed.chain(iced::widget::operation::focus(palette::INPUT_ID))
            }
            Action::OpenProjects => {
                let closed = self.close_popover();
                self.palette.open_projects(self.rail.model.projects());
                self.overlay = Some(Overlay::Palette);
                closed.chain(iced::widget::operation::focus(palette::INPUT_ID))
            }
            Action::SelectProject(id) => self
                .rail
                .update(projects::model::Msg::Select(id).into())
                .map(Message::Rail),
            Action::OpenSettings => {
                let closed = self.close_popover();
                self.overlay = Some(Overlay::Settings);
                closed.chain(self.settings.open().map(Message::Settings))
            }
            Action::CloseOverlay => {
                if self.quit.is_some_and(|saving| !saving) {
                    self.quit = None;
                    return Task::none();
                }
                if self.strip_menu.take().is_some() {
                    return Task::none();
                }
                let escape = self.overlay.is_none();
                self.overlay = None;
                if self.search_shown() {
                    return if escape {
                        self.search_model(search::model::Msg::Clear)
                    } else {
                        Task::none()
                    };
                }
                if self.calendar_shown() {
                    return if escape {
                        self.calendar
                            .apply(calendar::model::Msg::Escape)
                            .map(Message::Calendar)
                    } else {
                        Task::none()
                    };
                }
                if self.board_shown() {
                    return if escape {
                        self.board
                            .apply(board::model::Msg::Escape)
                            .map(Message::Board)
                    } else {
                        Task::none()
                    };
                }
                if self.audit_shown() {
                    return if escape {
                        self.audit_model(audit::model::Msg::Escape)
                    } else {
                        Task::none()
                    };
                }
                if escape {
                    self.on_selected(|v| v.apply(repo_model::Msg::Escape))
                } else {
                    Task::none()
                }
            }
            Action::Workspace(tab) => {
                let open = self.show_pane(Pane::Workspace);
                let shown = self.on_selected(|v| v.apply(repo_model::Msg::Workspace(tab)));
                Task::batch([open, shown])
            }
            Action::FocusExplorer => self.perform(Action::Workspace(WorkspaceTab::Explorer)),
            Action::History | Action::HistoryHead => {
                let head = action == Action::HistoryHead;
                let open = repo_model::HistoryMsg::Open { head };
                self.on_selected(|v| v.apply(repo_model::Msg::History(open)))
            }
            Action::CloseTab if self.selected().is_some_and(RepoView::bottom_keys) => {
                self.on_selected(RepoView::bottom_close)
            }
            Action::CloseTab => match self.active_tab().cloned() {
                Some(Tab::Page(p)) => self.close_page(p),
                Some(Tab::Session)
                    if self
                        .selected()
                        .is_some_and(|v| !v.session_page.model.tabs.is_empty()) =>
                {
                    self.on_selected(|v| v.session_close().unwrap_or_else(Task::none))
                }
                Some(tab) => self.on_selected(|v| v.apply(repo_model::Msg::CloseTab(tab))),
                None => Task::none(),
            },
            Action::OpenPage(p) => {
                self.overlay = None;
                if !self.pages.contains(&p) {
                    self.pages.push(p);
                }
                let read = match p {
                    Page::Board => self.board.open().map(Message::Board),
                    Page::Calendar => {
                        let projects = self.rail.model.projects();
                        let current = self.rail.model.selected();
                        self.calendar.set_projects(projects, current);
                        self.calendar.open().map(Message::Calendar)
                    }
                    Page::Search => self.search_model(search::model::Msg::Opened),
                    Page::Audit => {
                        self.audit_projects();
                        self.audit_model(audit::model::Msg::Opened)
                    }
                    Page::Skills => {
                        let current = self.rail.model.selected();
                        let projects = self.rail.model.projects();
                        self.skills.set_projects(projects, current);
                        self.skills.open().map(Message::Skills)
                    }
                    Page::Memory => {
                        let current = self.rail.model.selected();
                        self.memory
                            .set_projects(self.rail.model.projects(), current);
                        self.memory.open().map(Message::Memory)
                    }
                    Page::Notes => {
                        let current = self.rail.model.selected();
                        self.notes.set_projects(self.rail.model.projects(), current);
                        self.notes.open().map(Message::Notes)
                    }
                    Page::Vault => {
                        self.secrets_projects();
                        self.secrets.open().map(Message::Secrets)
                    }
                    Page::Monos => self.monos.open().map(Message::Monos),
                    Page::Infra => {
                        let current = self.rail.model.selected();
                        self.infra.set_projects(self.rail.model.projects(), current);
                        self.infra.open().map(Message::Infra)
                    }
                };
                Task::batch([self.focus_tab(Tab::Page(p)), read])
            }
            Action::Board(a) => {
                let shown = self.perform(Action::OpenPage(Page::Board));
                Task::batch([shown, self.board.perform(a).map(Message::Board)])
            }
            Action::Calendar(a) => {
                let shown = self.perform(Action::OpenPage(Page::Calendar));
                Task::batch([shown, self.calendar.perform(a).map(Message::Calendar)])
            }
            Action::TogglePane(pane) => {
                self.panes.toggle(pane);
                self.relayout_selected()
            }
            Action::ToggleHud => {
                self.hud.toggle();
                Task::none()
            }
            Action::Repo(a) => self.on_selected(|v| v.perform(a)),
            Action::Primary(p) => self.on_selected(|v| v.primary(p)),
            Action::NewFile => {
                let shown = self.show_pane(Pane::Workspace);
                let prompt = self.on_selected(|v| v.apply(repo_model::Msg::NewFile));
                shown.chain(prompt)
            }
            Action::OpenFile | Action::FindFile => {
                self.on_selected(|v| v.apply(repo_model::Msg::Finder(repo_model::FinderMsg::Open)))
            }
            Action::SearchProject => {
                self.on_selected(|v| v.apply(repo_model::Msg::Search(repo_model::SearchMsg::Open)))
            }
            Action::Branches => {
                self.on_selected(|v| v.apply(repo_model::Msg::Pop(repo_model::PopMsg::Toggle)))
            }
            Action::Group(GroupAction::Zoom)
                if self.selected().is_some_and(RepoView::session_zoomable) =>
            {
                self.on_selected(|v| v.session_zoom().unwrap_or_else(Task::none))
            }
            Action::Group(g) => {
                let act = match g {
                    GroupAction::SplitRight => SplitAct::Split(Axis::Row),
                    GroupAction::SplitDown => SplitAct::Split(Axis::Column),
                    GroupAction::SplitLeft => SplitAct::SplitBefore(Axis::Row),
                    GroupAction::SplitUp => SplitAct::SplitBefore(Axis::Column),
                    GroupAction::Zoom => SplitAct::Zoom,
                    GroupAction::Focus(d) => SplitAct::Focus(d),
                    GroupAction::MoveTab(d) => SplitAct::MoveTab(d),
                    GroupAction::Close => SplitAct::CloseGroup,
                };
                self.on_selected(|v| v.split(act))
            }
        }
    }

    fn on_chord(&mut self, chord: Chord, status: iced::event::Status) -> Task<Message> {
        let shell = |v: &RepoView| v.bottom_keys() || (!self.page_shown() && v.terminal_keys());
        if status == iced::event::Status::Captured
            && self.overlay.is_none()
            && self.selected().is_some_and(shell)
        {
            return Task::none();
        }
        if chord == QUICK_CHORD {
            return self.show_quick(None);
        }
        if let (Some(open), Some(key)) = (&mut self.strip_menu, menu_key(&chord)) {
            let items = strip::items(open.kind);
            return match open.nav.key(key, &items) {
                menu::Outcome::Act(act) => self.strip_pick(act),
                menu::Outcome::Close => {
                    self.strip_menu = None;
                    Task::none()
                }
                menu::Outcome::Stay => Task::none(),
            };
        }
        if self.rail.takes_keys() {
            let plain = !chord.ctrl && !chord.alt && !chord.shift;
            let msg = match (plain, chord.key) {
                (true, Key::Escape) => Some(projects::model::Msg::Escape),
                _ => menu_key(&chord).map(projects::model::Msg::MenuKey),
            };
            if let Some(msg) = msg {
                return self.rail.update(msg.into()).map(Message::Rail);
            }
        }
        if let Some(key) = menu_key(&chord)
            && self.board.takes_keys()
            && self.board_shown()
        {
            return self
                .board
                .apply(board::model::Msg::MenuKey(key))
                .map(Message::Board);
        }
        if let Some(key) = menu_key(&chord)
            && self.memory.takes_keys()
            && self.memory_shown()
        {
            return self
                .memory
                .apply(memory::model::Msg::MenuKey(key))
                .map(Message::Memory);
        }
        if let Some(key) = menu_key(&chord)
            && !self.page_shown()
            && self.overlay.is_none()
            && self.selected().is_some_and(|v| v.model.takes_keys())
        {
            return self.on_selected(|v| v.apply(repo_model::Msg::MenuKey(key)));
        }
        if self.overlay == Some(Overlay::Palette) && !chord.ctrl && !chord.alt {
            match chord.key {
                Key::Up => return self.palette.move_selection(-1),
                Key::Down => return self.palette.move_selection(1),
                Key::Enter => {
                    self.overlay = None;
                    return match self.palette.selected() {
                        Some(action) => self.perform(action),
                        None => Task::none(),
                    };
                }
                _ => {}
            }
        }
        if self.search_shown() && self.overlay.is_none() {
            if let Some(mode) = keymap::search_mode_for(&chord) {
                return self.search_model(search::model::Msg::Mode(mode));
            }
            let captured = status == iced::event::Status::Captured;
            if let Some(nav) = keymap::search_page_nav(&chord, captured) {
                return self.search_model(search::model::Msg::Key(nav));
            }
        }
        if chord == Chord::ctrl(Key::Enter)
            && !self.page_shown()
            && self.selected().is_some_and(|v| v.model.finder().is_some())
        {
            let pick = repo_model::FinderMsg::PickSelected { pin: true };
            return self.on_selected(|v| v.apply(repo_model::Msg::Finder(pick)));
        }
        if self.overlay.is_none()
            && !self.page_shown()
            && self.selected().is_some_and(|v| {
                v.model.search_shown()
                    && (chord.alt || !v.model.explorer_takes_keys())
                    && !v.model.takes_keys()
                    && v.model.ask.is_none()
            })
            && let Some(msg) = keymap::search_msg(&chord, status == iced::event::Status::Captured)
        {
            return self.on_selected(|v| v.apply(repo_model::Msg::Search(msg)));
        }
        if self.overlay.is_none()
            && !self.page_shown()
            && self.selected().is_some_and(|v| {
                v.model.history_shown() && !v.model.takes_keys() && v.model.ask.is_none()
            })
            && let Some(key) = history_key(&chord, status)
        {
            let msg = repo_model::Msg::History(repo_model::HistoryMsg::Key(key));
            return self.on_selected(|v| v.apply(msg));
        }
        if let Some(key) = explorer_key(&chord)
            && status == iced::event::Status::Ignored
            && self.overlay.is_none()
            && !self.page_shown()
            && self
                .selected()
                .is_some_and(|v| v.model.explorer_takes_keys())
        {
            return self.on_selected(|v| v.apply(repo_model::Msg::ExplorerKey(key)));
        }
        if let Some(key) = changes_key(&chord)
            && status == iced::event::Status::Ignored
            && self.overlay.is_none()
            && !self.page_shown()
            && self
                .selected()
                .is_some_and(|v| v.model.changes_takes_keys())
        {
            return self.on_selected(|v| v.apply(repo_model::Msg::ChangesKey(key)));
        }
        match keymap::action_for(&chord) {
            Some(action) => self.perform(action),
            None => Task::none(),
        }
    }

    fn strip_nav(&mut self, m: menu::Msg<strip::StripAct>) -> Task<Message> {
        let Some(open) = &mut self.strip_menu else {
            return Task::none();
        };
        match m {
            menu::Msg::Act(act) => self.strip_pick(act),
            menu::Msg::Hover(path) => {
                open.nav.hover(&path);
                Task::none()
            }
            menu::Msg::Open(path) => {
                let items = strip::items(open.kind);
                open.nav.open(&path, &items);
                Task::none()
            }
            menu::Msg::Dismiss => {
                self.strip_menu = None;
                Task::none()
            }
        }
    }

    fn strip_pick(&mut self, act: strip::StripAct) -> Task<Message> {
        let Some(open) = self.strip_menu.take() else {
            return Task::none();
        };
        if self.rail.model.selected() != Some(open.project) {
            return Task::none();
        }
        let focus = keyed(
            open.project,
            self.projects
                .get_mut(&open.project)
                .map_or_else(Task::none, |v| {
                    v.apply(repo_model::Msg::Split(SplitAct::FocusGroup(open.group)))
                }),
        );
        let then = match act {
            strip::StripAct::NewFile => self.perform(Action::NewFile),
            strip::StripAct::OpenFile => self.perform(Action::OpenFile),
            strip::StripAct::SearchProject => self.perform(Action::SearchProject),
            strip::StripAct::Group(g) => self.perform(Action::Group(g)),
            strip::StripAct::NewTerminal => self.on_selected(RepoView::new_terminal),
            strip::StripAct::Close | strip::StripAct::CloseOthers | strip::StripAct::CloseAll => {
                return focus.chain(self.close_from_menu(open.project, open.group, open.kind, act));
            }
        };
        focus.chain(then)
    }

    fn close_from_menu(
        &mut self,
        project: RepoId,
        group: u32,
        kind: strip::StripKind,
        act: strip::StripAct,
    ) -> Task<Message> {
        let strip::StripKind::Tab(ix) = kind else {
            return Task::none();
        };
        let split = match act {
            strip::StripAct::Close => SplitAct::Close { group, ix },
            strip::StripAct::CloseOthers => SplitAct::CloseOthers { group, ix },
            strip::StripAct::CloseAll => SplitAct::CloseGroup,
            _ => return Task::none(),
        };
        keyed(
            project,
            self.projects
                .get_mut(&project)
                .map_or_else(Task::none, |v| v.apply(repo_model::Msg::Split(split))),
        )
    }

    fn group_items(
        &self,
        v: &RepoView,
        g: &mono_core::layout::splits::Group<Tab>,
        focused: bool,
        page: Option<Page>,
    ) -> Vec<TabItem> {
        let id = v.id();
        let project = move |m: repo_model::Msg| Message::Project(id, m.into());
        let slot = |ix| strip::TabSlot {
            group: Some(g.id),
            ix,
        };
        let mut items: Vec<TabItem> = g
            .tabs
            .iter()
            .enumerate()
            .map(|(ix, t)| {
                let group = g.id;
                TabItem {
                    tab: t.clone(),
                    slot: slot(ix),
                    icon: v.tab_icon(t),
                    hits: match t {
                        Tab::Search => v.model.search_hits(),
                        _ => None,
                    },
                    label: matches!(t, Tab::History).then(|| v.name().to_owned()),
                    dirty: match t {
                        Tab::File(rel) | Tab::Preview(rel) => v
                            .model
                            .editors
                            .model(rel)
                            .is_some_and(mono_core::editor::EditorModel::is_dirty),
                        _ => false,
                    },
                    preview: v.model.tabs.is_preview(t),
                    hovered: self.hovered(slot(ix), t),
                    on: ix == g.active && !(focused && page.is_some()),
                    press: project(repo_model::Msg::Split(SplitAct::Press { group, ix })),
                    close: project(repo_model::Msg::Split(SplitAct::Close { group, ix })),
                }
            })
            .collect();
        if focused {
            items.extend(self.page_tabs(Some(g.id), g.tabs.len()));
        }
        items
    }

    fn hovered(&self, slot: strip::TabSlot, tab: &Tab) -> bool {
        self.tab_hover
            .as_ref()
            .is_some_and(|(s, t)| *s == slot && t == tab)
    }

    fn tab_at(&self, slot: strip::TabSlot) -> Option<Tab> {
        let page = |ix: usize| self.pages.get(ix).map(|p| Tab::Page(*p));
        let Some(v) = self.selected() else {
            return slot.group.is_none().then(|| page(slot.ix)).flatten();
        };
        let layout = v.model.tabs.layout();
        let g = layout.group(slot.group?)?;
        match g.tabs.get(slot.ix) {
            Some(t) => Some(t.clone()),
            None if g.id == layout.focus() => page(slot.ix - g.tabs.len()),
            None => None,
        }
    }

    fn strip_signature(&self) -> StripSig {
        let page = match self.active_tab() {
            Some(t @ Tab::Page(_)) => Some(t.clone()),
            _ => None,
        };
        let Some(v) = self.selected() else {
            return (Vec::new(), page);
        };
        let groups = v
            .model
            .tabs
            .layout()
            .groups()
            .iter()
            .map(|g| (g.id, g.active_tab().cloned(), g.tabs.len()))
            .collect();
        (groups, page)
    }

    fn reveal_tabs(&mut self) -> Task<Message> {
        let Some(v) = self.selected() else {
            return Task::none();
        };
        let id = v.id();
        let layout = v.model.tabs.layout();
        let focus = layout.focus();
        let page = match self.active_tab() {
            Some(Tab::Page(p)) => Some(*p),
            _ => None,
        };
        let groups: Vec<(u32, Vec<TabItem>)> = layout
            .groups()
            .into_iter()
            .map(|g| (g.id, self.group_items(v, g, g.id == focus, page)))
            .collect();
        let l = self.look;
        let live: Vec<u32> = groups.iter().map(|(g, _)| *g).collect();
        self.strips.retain(|(p, g), _| *p != id || live.contains(g));
        let mut tasks = Vec::new();
        for (group, items) in groups {
            let active = items
                .iter()
                .find(|i| i.on)
                .map(|i| (i.tab.clone(), items.len()));
            let st = self.strips.entry((id, group)).or_default();
            if st.seen != active {
                st.seen = active;
                st.pending = true;
            }
            let Some(view) = st.width.filter(|_| st.pending) else {
                continue;
            };
            st.pending = false;
            if let Some(x) = strip::reveal(l, &items, st.offset, view) {
                st.offset = x;
                tasks.push(iced::widget::operation::scroll_to(
                    strip::strip_id(id, group),
                    iced::widget::scrollable::AbsoluteOffset {
                        x: Some(x),
                        y: None,
                    },
                ));
            }
        }
        Task::batch(tasks)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let was = self.overlay;
        let board_was = self.board_shown();
        let calendar_was = self.calendar_shown();
        let stamp = self.search_stamp();
        let mut task = self.dispatch(message);
        task = Task::batch([
            task,
            self.shelve_rail(),
            self.spread_profile(),
            self.sync_alerts(),
        ]);
        if self.pages_profile != self.window_profile() {
            task = Task::batch([task, self.profile_pages()]);
        }
        task = Task::batch([task, self.sync_place(), self.spread_leases()]);
        if let Some((slot, tab)) = &self.tab_hover
            && self.tab_at(*slot).as_ref() != Some(tab)
        {
            self.tab_hover = None;
        }
        if !self.secrets_shown() || self.overlay.is_some() {
            self.secrets.release();
        }
        if stamp.is_some() && self.search_stamp() != stamp {
            let again = self.search_model(search::model::Msg::Changed);
            task = Task::batch([task, again]);
        }
        let sig = self.strip_signature();
        if sig != self.strip_sig {
            self.strip_sig = sig;
            task = Task::batch([task, self.reveal_tabs()]);
        }
        if calendar_was != self.calendar_shown() {
            let seen = calendar::model::Msg::Visible(self.calendar_shown());
            task = Task::batch([task, self.calendar.apply(seen).map(Message::Calendar)]);
        }
        if board_was && !self.board_shown() {
            let blur = self.board.apply(board::model::Msg::Blur);
            task = Task::batch([task, blur.map(Message::Board)]);
        }
        if was == Some(Overlay::Settings) && self.overlay != Some(Overlay::Settings) {
            let closed = self
                .settings
                .update(views::settings::Msg::Model(
                    views::settings::model::Msg::Closed,
                ))
                .map(Message::Settings);
            return Task::batch([task, closed]);
        }
        task
    }

    fn dispatch(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Chord(chord, status) => {
                self.focused = true;
                self.on_chord(chord, status)
            }
            Message::Pressed => {
                self.focused = true;
                self.on_selected(|v| {
                    v.pressed();
                    Task::none()
                })
            }
            Message::Run(action) => {
                self.overlay = None;
                self.perform(action)
            }
            Message::Bus(event) => {
                self.page_events.dispatch(&event);
                let board = self.board.on_bus(&event).map(Message::Board);
                let skills = self.skills.on_bus(&event).map(Message::Skills);
                let audit = match event {
                    Event::Audit(_) => self.audit_model(audit::model::Msg::Arrived),
                    Event::MonoRun(id) => self.mono_run(id),
                    Event::Quick(ref text) => self.raise_quick(text.clone()),
                    Event::WeekPlan(ref p) => self
                        .calendar
                        .apply(calendar::model::Msg::Offered(p.clone()))
                        .map(Message::Calendar),
                    _ => Task::none(),
                };
                let projects = Task::batch(self.projects.iter_mut().map(|(id, v)| {
                    let id = *id;
                    v.on_bus(&event).map(move |m| Message::Project(id, m))
                }));
                Task::batch([board, skills, audit, projects])
            }
            Message::Approval(note) => {
                let selected = self.rail.model.selected();
                if let Some(note) = note.take() {
                    let pages = self.projects.iter_mut();
                    let mut pages: Vec<_> = pages
                        .map(|(id, v)| (Some(*id) == selected, &mut v.session_page.model))
                        .collect();
                    crate::views::session::gate::deliver(note, &mut pages, Instant::now());
                }
                Task::none()
            }
            Message::BusLagged(n) => {
                tracing::warn!(missed = n, "UI fell behind the event bus");
                Task::batch(
                    self.projects
                        .iter_mut()
                        .map(|(id, v)| keyed(*id, v.on_lag())),
                )
            }
            Message::Backend(info) => {
                tracing::info!("{info}");
                Task::none()
            }
            Message::Frame(at) => {
                if self.hud.visible() {
                    self.hud.frame(at);
                }
                Task::none()
            }
            Message::PaletteInput(query) => self.palette.typed(query),
            Message::Shade => {
                self.overlay = None;
                Task::none()
            }
            Message::PaletteScrolled(viewport) => {
                self.palette.scrolled(viewport);
                Task::none()
            }
            Message::Project(_, repo::Msg::Session(views::session::Msg::OpenAudit(session))) => {
                let shown = self.perform(Action::OpenPage(Page::Audit));
                Task::batch([shown, self.audit_model(audit::model::Msg::Session(session))])
            }
            Message::Project(id, repo::Msg::OpenRepoSettings)
            | Message::Rail(projects::Msg::ProjectSettings(id)) => {
                let open = self.perform(Action::OpenSettings);
                let show = self
                    .settings
                    .update(views::settings::Msg::Model(
                        views::settings::model::Msg::ShowRepository(id),
                    ))
                    .map(Message::Settings);
                Task::batch([open, show])
            }
            Message::Project(id, repo::Msg::ShowPanel) => {
                let close = self.projects.get_mut(&id).map_or_else(Task::none, |v| {
                    keyed(id, v.apply(repo_model::Msg::Pop(repo_model::PopMsg::Close)))
                });
                close.chain(self.update(Message::FocusPanel))
            }
            Message::Rail(projects::Msg::Open(id)) => self.open_project(id),
            Message::Rail(projects::Msg::Stop(id)) => self.stop_project(id),
            Message::Rail(projects::Msg::Leave(id, profile)) => {
                let task = self
                    .projects
                    .get_mut(&id)
                    .map_or_else(Task::none, |v| v.close_profile(&profile));
                keyed(id, task)
            }
            Message::Rail(projects::Msg::Guard(id, intent)) => self.guard_project(id, intent),
            Message::Rail(projects::Msg::Notifications(id)) => {
                let open = self.perform(Action::OpenSettings);
                let show = self
                    .settings
                    .update(views::settings::Msg::Model(
                        views::settings::model::Msg::ShowNotifications(id),
                    ))
                    .map(Message::Settings);
                Task::batch([open, show])
            }
            Message::Rail(projects::Msg::OpenSearch) => {
                self.perform(Action::OpenPage(Page::Search))
            }
            Message::Rail(projects::Msg::OpenMonos) => self.perform(Action::OpenPage(Page::Monos)),
            Message::Rail(projects::Msg::OpenMono(id)) => self.open_mono(id),
            Message::Rail(projects::Msg::OpenSession(repo, tab)) => {
                let shown = self.show_project(repo);
                let sessions = self.perform(Action::Workspace(WorkspaceTab::Sessions));
                let key = crate::views::repo::start::RowKey::Tab(tab);
                let row = self.projects.get_mut(&repo).map_or_else(Task::none, |v| {
                    v.update(repo::Msg::Start(crate::views::repo::start::Msg::Row(key)))
                        .map(move |m| Message::Project(repo, m))
                });
                Task::batch([shown, sessions, row])
            }
            Message::Rail(projects::Msg::OpenCalendar) => {
                self.perform(Action::OpenPage(Page::Calendar))
            }
            Message::Rail(projects::Msg::OpenAudit) => self.perform(Action::OpenPage(Page::Audit)),
            Message::Rail(projects::Msg::OpenNotes) => self.perform(Action::OpenPage(Page::Notes)),
            Message::Rail(projects::Msg::OpenMemory) => {
                self.perform(Action::OpenPage(Page::Memory))
            }
            Message::Rail(projects::Msg::ProfileMenu) => {
                self.profile_menu = !self.profile_menu;
                Task::none()
            }
            Message::Rail(projects::Msg::PickProfile(name)) => {
                self.profile_menu = false;
                self.pick_profile(name)
            }
            Message::Rail(projects::Msg::ProfileSettings) => {
                self.profile_menu = false;
                let open = self.perform(Action::OpenSettings);
                let query = views::settings::model::Msg::Query("Agents".into());
                let show = self.settings.update(views::settings::Msg::Model(query));
                Task::batch([open, show.map(Message::Settings)])
            }
            Message::Rail(projects::Msg::OpenSecrets) => {
                self.perform(Action::OpenPage(Page::Vault))
            }
            Message::Project(_, repo::Msg::Why(path)) => self.audit_why(path),
            Message::Rail(msg) => {
                let loaded = matches!(
                    &msg,
                    projects::Msg::Model(projects::model::Msg::Loaded { .. })
                );
                let task = self.rail.update(msg).map(Message::Rail);
                self.sync_names();
                if loaded {
                    Task::batch([task, self.sync_refresher()])
                } else {
                    task
                }
            }
            Message::RefreshSecs(secs) => {
                self.refresh_secs = Some(secs);
                self.sync_refresher()
            }
            Message::RefresherStarted(seq, result) => {
                match result {
                    Ok(started) => self.refresher.started(seq, started),
                    Err(why) => {
                        tracing::warn!("merge request refresher: {why}");
                        self.refresher.failed(seq);
                    }
                }
                Task::none()
            }
            Message::PipelineRefresherStarted(seq, result) => {
                match result {
                    Ok(started) => self.pipeline_refresher.started(seq, started),
                    Err(why) => {
                        tracing::warn!("pipeline refresher: {why}");
                        self.pipeline_refresher.failed(seq);
                    }
                }
                Task::none()
            }
            Message::Pipelines(found) => {
                self.pipelines = found;
                let now = self.pipelines.clone();
                let alerts = self.ci_alerts(&now);
                let shown = Task::batch(self.projects.iter_mut().map(|(id, v)| {
                    let entry = self.pipelines.get(id).cloned().map(Box::new);
                    keyed(*id, v.apply(repo_model::Msg::Pipeline(entry)))
                }));
                Task::batch([shown, alerts])
            }
            Message::Diagnostics(found) => {
                self.lints = found;
                Task::batch(self.projects.iter_mut().map(|(id, v)| {
                    let entry = self.lints.get(id).cloned().map(Box::new);
                    keyed(*id, v.apply(repo_model::Msg::Diagnostics(entry)))
                }))
            }
            Message::IgnoredLoaded(saved) => match saved {
                Some(show) => self.set_show_ignored(show),
                None => Task::none(),
            },
            Message::WindowProfileLoaded(saved) => {
                if self.window_profile.is_some() {
                    return Task::none();
                }
                self.window_profile = saved;
                Task::none()
            }
            Message::Alert(m) => self.alert_msg(m),
            Message::AlertPermission(p) => {
                self.alert_permission(p);
                Task::none()
            }
            Message::WindowProfileSaved(result) => {
                if let Err(e) = result {
                    tracing::warn!("window profile not saved: {e}");
                }
                Task::none()
            }
            Message::IgnoredSaved(result) => {
                if let Err(e) = result {
                    tracing::warn!("show-ignored choice not saved: {e}");
                }
                Task::none()
            }
            Message::Project(
                id,
                repo::Msg::Model(repo_model::Msg::DiffView(repo_model::DiffMsg::Wrap { on, top })),
            ) => {
                self.wrap_top = top.map(|t| (id, t));
                Task::done(Message::Settings(views::settings::Msg::StoreWrap(on)))
            }
            Message::Project(_, repo::Msg::Model(repo_model::Msg::ShowIgnored(show))) => {
                let apply = self.set_show_ignored(show);
                match self.db.clone() {
                    Some(db) => {
                        self.ignored_seq += 1;
                        let (seq, gate) = (self.ignored_seq, self.ignored_gate.clone());
                        Task::batch([
                            apply,
                            Task::perform(
                                off_ui(move || layout::write_show_ignored(&db, show, seq, &gate)),
                                |r| {
                                    Message::IgnoredSaved(
                                        r.unwrap_or(Err("show-ignored writer died".into())),
                                    )
                                },
                            ),
                        ])
                    }
                    None => apply,
                }
            }
            Message::Project(
                id,
                repo::Msg::Model(repo_model::Msg::Bar {
                    group,
                    act: repo_model::BarAct::Submit,
                }),
            ) => {
                let step = repo_model::Msg::Bar {
                    group,
                    act: repo_model::BarAct::Step {
                        back: self.modifiers.shift(),
                    },
                };
                self.dispatch(Message::Project(id, step.into()))
            }
            Message::Project(id, repo::Msg::Model(repo_model::Msg::Preview(press)))
                if self.modifiers.alt() && press.is_plain_toggle() =>
            {
                let split = repo_model::Msg::Preview(press.split());
                self.dispatch(Message::Project(id, split.into()))
            }
            Message::Project(id, msg) => {
                let task = match self.projects.get_mut(&id) {
                    Some(v) => v.update(msg).map(move |m| Message::Project(id, m)),
                    None => self.discard_late(msg),
                };
                Task::batch([task, self.quit_progress()])
            }
            Message::Modifiers(m) => {
                self.modifiers = m;
                Task::none()
            }
            Message::CloseRequested => self.close_requested(),
            Message::WindowDrag => window::latest().and_then(window::drag),
            Message::WindowMaximize => window::latest().and_then(window::toggle_maximize),
            Message::WindowMinimize => window::latest().and_then(|id| window::minimize(id, true)),
            Message::WindowResize(d) => {
                window::latest().and_then(move |id| window::drag_resize(id, d))
            }
            Message::QuitAnswer(a) => self.quit_answer(a),
            Message::TabHover(slot, tab, on) => {
                if on {
                    self.tab_hover = Some((slot, tab));
                } else if self.hovered(slot, &tab) {
                    self.tab_hover = None;
                }
                Task::none()
            }
            Message::StripScrolled(id, group, viewport) => {
                let st = self.strips.entry((id, group)).or_default();
                st.offset = viewport.absolute_offset().x;
                st.width = Some(viewport.bounds().width);
                self.reveal_tabs()
            }
            Message::StripMenu {
                project,
                group,
                kind,
                at,
            } => {
                self.strip_menu = Some(strip::StripMenu {
                    project,
                    group,
                    kind,
                    at,
                    nav: menu::Nav::default(),
                });
                Task::none()
            }
            Message::StripNav(m) => self.strip_nav(m),
            Message::StripZoom(id, group) => {
                if self.rail.model.selected() != Some(id) {
                    return Task::none();
                }
                let focus = keyed(
                    id,
                    self.projects.get_mut(&id).map_or_else(Task::none, |v| {
                        v.apply(repo_model::Msg::Split(SplitAct::FocusGroup(group)))
                    }),
                );
                focus.chain(self.perform(Action::Group(GroupAction::Zoom)))
            }
            Message::Settings(views::settings::Msg::PolicyChanged) => {
                Task::batch(self.projects.iter_mut().map(|(id, v)| {
                    let id = *id;
                    v.apply(repo_model::Msg::PolicyChanged)
                        .map(move |m| Message::Project(id, m))
                }))
            }
            Message::Settings(views::settings::Msg::LintChanged(scope)) => {
                Task::batch(self.projects.iter_mut().filter_map(|(id, v)| {
                    let hit = match &scope {
                        Scope::Global => true,
                        Scope::Repo(repo) => repo == id,
                    };
                    hit.then(|| keyed(*id, v.apply(repo_model::Msg::Lint(Trigger::Settings))))
                }))
            }
            Message::Settings(views::settings::Msg::AgentsChanged(scope)) => {
                Task::batch(self.projects.iter_mut().filter_map(|(id, v)| {
                    let hit = match &scope {
                        Scope::Global => true,
                        Scope::Repo(repo) => repo == id,
                    };
                    hit.then(|| keyed(*id, v.agents_changed()))
                }))
            }
            Message::Settings(views::settings::Msg::RefreshChanged) => match self.db.clone() {
                Some(db) => refresh_period(db),
                None => Task::none(),
            },
            Message::Settings(views::settings::Msg::General(g)) => {
                self.set_look(Look::of(&g));
                self.trailing = g.trailing_newline;
                let policy = g.trailing_newline;
                self.inline_blame = g.inline_blame;
                self.diff_layout = g.diff_layout;
                self.soft_wrap = g.soft_wrap.wraps();
                let mut blame = Vec::new();
                for (id, v) in &mut self.projects {
                    let _ = v.apply(repo_model::Msg::Trailing(policy));
                    let layout = repo_model::DiffMsg::Default(g.diff_layout);
                    let _ = v.apply(repo_model::Msg::DiffView(layout));
                    let _ = v.apply(repo_model::Msg::SoftWrap(g.soft_wrap.wraps()));
                    let id = *id;
                    let on = repo_model::Msg::InlineBlame(g.inline_blame);
                    blame.push(v.apply(on).map(move |m| Message::Project(id, m)));
                }
                let blame = Task::batch(blame);
                let wrap = self.follow_wrap_setting(g.diff_wrap);
                let relayout =
                    Task::batch(self.projects.values_mut().map(RepoView::relayout)).discard();
                Task::batch([relayout, blame, wrap])
            }
            Message::Settings(views::settings::Msg::GroupsChanged) => self
                .rail
                .update(projects::model::Msg::Reload.into())
                .map(Message::Rail),
            Message::Settings(views::settings::Msg::MonosChanged) => {
                self.monos_apply(views::monos::page::Msg::Opened)
            }
            Message::Settings(msg) => {
                let asks = matches!(
                    &msg,
                    views::settings::Msg::Model(views::settings::model::Msg::Set(t, v))
                        if t.setting == mono_core::settings::Setting::Banners && v == "true"
                );
                let ask = if asks {
                    alerts::ask_permission(true)
                } else {
                    Task::none()
                };
                let saved = matches!(
                    &msg,
                    views::settings::Msg::Model(views::settings::model::Msg::Saved { .. })
                );
                let flags = if saved {
                    let open = self.projects.keys().copied().collect();
                    self.refresh_flags(open)
                } else {
                    Task::none()
                };
                Task::batch([self.settings.update(msg).map(Message::Settings), ask, flags])
            }
            Message::Board(board::Msg::Jump { repo, branch }) => self.jump(repo, branch),
            Message::Board(board::Msg::SkillMade { repo, skill }) => {
                let shown = self.perform(Action::OpenPage(Page::Skills));
                let show = skills::model::Msg::Show { repo, skill };
                Task::batch([shown, self.skills.apply(show).map(Message::Skills)])
            }
            Message::Board(msg) => self.board.update(msg).map(Message::Board),
            Message::Calendar(calendar::Msg::SendToAgent(h)) => self.send_to_agent(h),
            Message::Calendar(calendar::Msg::Planner) => self.open_planner(),
            Message::PlannerReady(r) => self.planner_ready(r),
            Message::Calendar(msg) => self.calendar.update(msg).map(Message::Calendar),
            Message::Search(msg) => self.search_apply(msg),
            Message::Audit(msg) => self.audit_apply(msg),
            Message::Skills(msg) => self.skills.update(msg).map(Message::Skills),
            Message::Memory(views::memory::Msg::OpenSync) => {
                let open = self.perform(Action::OpenSettings);
                let query = views::settings::model::Msg::Query("Sync".into());
                let show = self.settings.update(views::settings::Msg::Model(query));
                Task::batch([open, show.map(Message::Settings)])
            }
            Message::Memory(msg) => self.memory.update(msg).map(Message::Memory),
            Message::Notes(msg) => self.notes_apply(msg),
            Message::Secrets(msg) => self.secrets.update(msg).map(Message::Secrets),
            Message::Monos(msg) => self.monos_apply(msg),
            Message::Infra(msg) => self.infra.update(msg).map(Message::Infra),
            Message::Quick(msg) => self.quick_apply(msg),
            Message::FocusPage(p) => self.focus_tab(Tab::Page(p)),
            Message::ClosePage(p) => self.close_page(p),
            Message::FocusPanel => {
                let open = self.show_pane(Pane::Workspace);
                Task::batch([open, self.on_selected(RepoView::focus_panel)])
            }
            Message::SplitterPressed => {
                self.splitter.press();
                Task::none()
            }
            Message::RailSplitterPressed => {
                self.rail_splitter.press();
                Task::none()
            }
            Message::SplitterMoved(x) => {
                self.splitter.moved(x);
                self.rail_splitter.moved(x);
                Task::none()
            }
            Message::SplitterReleased => {
                Task::batch([self.workspace_released(), self.rail_released()])
            }
            Message::LetGoSecret => {
                self.secrets.release();
                Task::none()
            }
            Message::Focus(on) => {
                self.focused = on;
                if on {
                    alerts::ask_permission(false)
                } else {
                    Task::none()
                }
            }
            Message::RailWidthLoaded(saved) => {
                if let Some(w) = saved {
                    self.rail_splitter.restore(w);
                }
                self.relayout_selected()
            }
            Message::RailWidthSaved(result) => {
                if let Err(e) = result {
                    tracing::warn!("rail width not saved: {e}");
                }
                Task::none()
            }
            Message::WidthLoaded(saved) => {
                if let Some(w) = saved {
                    self.splitter.restore(w);
                }
                self.relayout_selected()
            }
            Message::WidthSaved(result) => {
                if let Err(e) = result {
                    tracing::warn!("workspace width not saved: {e}");
                }
                Task::none()
            }
        }
    }

    fn editor_keys(&self) -> bool {
        self.overlay.is_none()
            && self.quit.is_none()
            && self
                .selected()
                .is_none_or(|v| v.model.ask.is_none() && !v.model.takes_keys())
    }

    fn dirty_files(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .projects
            .values()
            .flat_map(|v| {
                let name = v.name().to_owned();
                v.model
                    .dirty_files()
                    .into_iter()
                    .map(move |rel| format!("{name}/{rel}"))
            })
            .collect();
        out.sort();
        out
    }

    fn exit(&mut self) -> Task<Message> {
        let closed = self
            .settings
            .update(views::settings::Msg::Model(
                views::settings::model::Msg::Closed,
            ))
            .map(Message::Settings);
        closed.chain(self.end())
    }

    fn end(&mut self) -> Task<Message> {
        self.secrets.clear_pending();
        self.refresher.stop();
        self.pipeline_refresher.stop();
        self.lint_cancel.store(true, Ordering::SeqCst);
        let ends: Vec<_> = self
            .projects
            .values()
            .flat_map(RepoView::end_all_shells)
            .collect();
        if ends.is_empty() {
            return iced::exit();
        }
        let wait = self.pool.run(move || {
            for e in ends {
                e.wait(views::session::term::END_LIMIT);
            }
        });
        Task::perform(wait, |_| ()).discard().chain(iced::exit())
    }

    fn sync_refresher(&mut self) -> Task<Message> {
        let repos = self.rail.model.projects().into_iter().map(|(id, _)| id);
        let key = refresher::wanted(
            self.refresh_secs.unwrap_or(0),
            self.db.is_some(),
            repos.collect(),
        );
        let Some(db) = self.db.clone() else {
            return Task::none();
        };
        let mr = self.refresher.want(key.clone());
        let ci = self.pipeline_refresher.want(key);
        let (bus, runners, handle) = (
            self.bus.0.clone(),
            self.runners.clone(),
            self.pool.0.clone(),
        );
        let mut tasks = Vec::new();
        if let Some((seq, key)) = mr {
            let (db, bus, runners, handle) =
                (db.clone(), bus.clone(), runners.clone(), handle.clone());
            tasks.push(Task::perform(
                self.pool
                    .run(move || refresher::start(&db, bus, runners, &key, &handle)),
                move |r| {
                    Message::RefresherStarted(seq, r.unwrap_or(Err("the start job died".into())))
                },
            ));
        }
        if let Some((seq, key)) = ci {
            let cache = self.pipeline_cache.clone();
            tasks.push(Task::perform(
                self.pool.run(move || {
                    refresher::pipeline::start(&db, &bus, runners, cache, &key, &handle)
                }),
                move |r| {
                    let died = Err("the start job died".into());
                    Message::PipelineRefresherStarted(seq, r.unwrap_or(died))
                },
            ));
        }
        Task::batch(tasks)
    }

    fn close_requested(&mut self) -> Task<Message> {
        if self.dirty_files().is_empty() {
            return self.exit();
        }
        if self.quit.is_none() {
            self.quit = Some(false);
        }
        Task::none()
    }

    fn quit_answer(&mut self, a: repo_model::Answer) -> Task<Message> {
        match a {
            repo_model::Answer::Cancel => {
                self.quit = None;
                Task::none()
            }
            repo_model::Answer::Discard => self.exit(),
            repo_model::Answer::Save => {
                self.quit = Some(true);
                let saves = Task::batch(self.projects.iter_mut().map(|(id, v)| {
                    let id = *id;
                    v.apply(repo_model::Msg::SaveAll)
                        .map(move |m| Message::Project(id, m))
                }));
                Task::batch([saves, self.quit_progress()])
            }
        }
    }

    fn quit_progress(&mut self) -> Task<Message> {
        if self.quit != Some(true) {
            return Task::none();
        }
        if self.dirty_files().is_empty() {
            return self.exit();
        }
        if !self.projects.values().any(|v| v.model.saving_any()) {
            self.quit = Some(false);
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            iced::event::listen_with(chord_of),
            Subscription::run_with(self.bus.clone(), bus_events),
            Subscription::run(crate::wiring::approval_notes).map(Message::Approval),
            Subscription::run_with(PipelineWatch(self.pipeline_cache.clone()), pipeline_events),
            Subscription::run_with(
                DiagnosticsWatch(self.diag_cache.clone()),
                diagnostics_events,
            ),
            window::close_requests().map(|_| Message::CloseRequested),
        ];
        if self.hud.visible() {
            subs.push(window::frames().map(Message::Frame));
        }

        if self.splitter.dragging() || self.rail_splitter.dragging() {
            subs.push(iced::event::listen_with(drag_event));
        }
        if self.secrets.model.holding() {
            subs.push(iced::event::listen_with(let_go_event));
        }
        Subscription::batch(subs)
    }

    fn view(&self) -> Element<'_, Message> {
        let l = self.look;
        let mut middle = row![];
        let mut lines = Vec::new();
        let mut x = 0.0;
        let working = self.working();
        let switcher = self.profile_bar();
        if self.panes.is_open(Pane::Rail) {
            let w = self.rail_splitter.width();
            let rail = self
                .rail
                .view_working(
                    l,
                    w,
                    |id| self.projects.get(&id).and_then(RepoView::rail_counter),
                    (&working, switcher.as_ref()),
                )
                .map(Message::Rail);
            middle = middle.push(
                frame::pane(
                    frame::Part::Rail,
                    side_block(l, rail),
                    l,
                    kit::block::ground(l),
                )
                .padding(iced::Padding::new(kit::block::GAP).right(0.0))
                .width(w + kit::block::GAP)
                .height(Length::Fill),
            );
            x += w + kit::block::GAP;
            lines.push((x + grip_offset(), Message::RailSplitterPressed));
        }
        let selected = self.selected();
        if let Some(v) = selected
            && self.panes.is_open(Pane::Workspace)
        {
            let id = v.id();
            let w = self.splitter.width();
            let body = v.workspace(l).map(move |m| Message::Project(id, m));
            middle = middle.push(
                frame::pane(
                    frame::Part::Workspace,
                    side_block(l, body),
                    l,
                    kit::block::ground(l),
                )
                .padding(iced::Padding::new(kit::block::GAP).right(0.0))
                .width(w + kit::block::GAP)
                .height(Length::Fill),
            );
            lines.push((
                x + w + kit::block::GAP + grip_offset(),
                Message::SplitterPressed,
            ));
        }
        let main = match selected {
            Some(v) => with_terminal(l, v, self.main_pane(l)),
            None => self.main_pane(l),
        };
        middle = middle.push(
            frame::pane(frame::Part::Main, main, l, kit::block::ground(l))
                .width(Length::Fill)
                .height(Length::Fill),
        );
        if let Some(v) = selected
            && self.panes.is_open(Pane::Detail)
        {
            let id = v.id();
            let body = v.detail(l).map(move |m| Message::Project(id, m));
            middle = middle.push(
                frame::pane(
                    frame::Part::Detail,
                    side_block(l, column![frame::detail_header(l), body]),
                    l,
                    kit::block::ground(l),
                )
                .padding(iced::Padding::new(kit::block::GAP).left(0.0))
                .width(layout::DETAIL_W + kit::block::GAP)
                .height(Length::Fill),
            );
        }
        let middle = stack![middle.height(Length::Fill), frame::grips(lines)];
        let zoomed = selected.filter(|v| !self.page_shown() && v.session_zoomed());
        let frame = match zoomed {
            Some(v) => {
                let id = v.id();
                let page = v.session_tab(l).map(move |m| Message::Project(id, m));
                column![
                    frame::pane(frame::Part::Main, page, l, kit::block::ground(l))
                        .padding(kit::block::GAP)
                        .width(Length::Fill)
                        .height(Length::Fill)
                ]
            }
            None => column![middle.height(Length::Fill), self.status_bar(l)],
        };
        let title = selected.map_or_else(
            || "Monochrome".to_owned(),
            |v| format!("{} — Monochrome", v.name()),
        );
        let bar = titlebar::Bar {
            title,
            project: selected.map(|v| v.name().to_owned()),
            branch: selected.and_then(repo::RepoView::branch_chip),
            rail_open: self.panes.is_open(Pane::Rail),
            bell: (self.alerts.feed.unread(), self.alerts.bell),
        };
        let frame = column![titlebar::view(l, bar), frame];
        let root = container(frame)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(crate::glass::fill(l, l.bg(), crate::glass::WINDOW).into()),
                text_color: Some(color(theme::TEXT)),
                ..Default::default()
            });
        let mut layers = vec![root.into()];
        match self.overlay {
            Some(Overlay::Palette) => layers.push(opaque(self.palette.view(
                l,
                Message::PaletteInput,
                Message::Run,
                Message::PaletteScrolled,
                Message::Shade,
            ))),
            Some(Overlay::Settings) => {
                let card = self.settings.view(l).map(Message::Settings);
                layers.push(opaque(stack![kit::popover::shade(Message::Shade), card]));
            }
            Some(Overlay::Quick) => {
                let card = self.quick_card(l);
                layers.push(opaque(stack![kit::popover::shade(Message::Shade), card]));
            }
            None => {}
        }
        if let Some(b) = switcher
            .as_ref()
            .filter(|b| b.open && zoomed.is_none() && self.panes.is_open(Pane::Rail))
        {
            let origin = iced::Point::new(kit::block::GAP, titlebar::height(l) + kit::block::GAP);
            let w = self.rail_splitter.width();
            let menu = projects::profile_menu(l, b, origin, w);
            layers.push(opaque(menu.map(Message::Rail)));
        }
        let selected = selected.filter(|_| !self.page_shown());
        if let Some(v) = selected {
            let id = v.id();
            if let Some(panel) = v.ci_view(l) {
                layers.push(panel.map(move |m| Message::Project(id, m)));
            }
            if let Some(panel) = v.usage_view(l) {
                layers.push(panel.map(move |m| Message::Project(id, m)));
            }
            if let Some(panel) = v.context_view(l) {
                layers.push(panel.map(move |m| Message::Project(id, m)));
            }
            let under_chip = titlebar::chip_anchor(l, v.name());
            if let Some(pop) = v.branch_view(l, under_chip) {
                layers.push(opaque(pop.map(move |m| Message::Project(id, m))));
            }
            for layer in [
                v.finder_view(l),
                v.menu_view(l),
                v.branch_menu_view(l),
                v.attach_menu_view(l),
                v.explorer_menu_view(l),
                v.changes_menu_view(l),
                v.start_menu_view(l),
                v.session_menu_view(l),
                v.history_menu_view(l),
                v.clip_menu_view(l),
                v.ask_view(l),
            ]
            .into_iter()
            .flatten()
            {
                layers.push(opaque(layer.map(move |m| Message::Project(id, m))));
            }
        }
        if self.board_shown()
            && let Some(layer) = self.board.menu_view(l)
        {
            layers.push(opaque(layer.map(Message::Board)));
        }
        if self.memory_shown()
            && let Some(layer) = self.memory.menu_view(l)
        {
            layers.push(opaque(layer.map(Message::Memory)));
        }
        if let Some(layer) = self.rail.overlay(l) {
            layers.push(opaque(layer.map(Message::Rail)));
        }
        if let Some(open) = &self.strip_menu {
            layers.push(opaque(strip::menu_view(l, open)));
        }
        if self.overlay.is_none()
            && let Some(toasts) = self.toasts_view(l)
        {
            layers.push(toasts);
        }
        if let Some(bell) = self.bell_view(l) {
            layers.push(opaque(bell));
        }
        if let Some(saving) = self.quit {
            let files = self.dirty_files();
            layers.push(opaque(repo::chrome::ask(
                l,
                &files,
                saving,
                Message::QuitAnswer,
            )));
        }
        if self.hud.visible() {
            layers.push(self.hud.view(l));
        }
        layers.push(titlebar::edges());
        stack(layers).into()
    }

    fn page_tabs(&self, group: Option<u32>, from: usize) -> Vec<TabItem> {
        let active = self.active_tab();
        self.pages
            .iter()
            .enumerate()
            .map(|(ix, p)| {
                let tab = Tab::Page(*p);
                let slot = strip::TabSlot {
                    group,
                    ix: from + ix,
                };
                TabItem {
                    slot,
                    icon: crate::tabs::TabIcon::Glyph(crate::tabs::page_glyph(*p)),
                    hits: None,
                    label: None,
                    on: active == Some(&tab),
                    dirty: false,
                    preview: false,
                    hovered: self.hovered(slot, &tab),
                    press: Message::FocusPage(*p),
                    close: Message::ClosePage(*p),
                    tab,
                }
            })
            .collect()
    }

    fn main_pane(&self, l: Look) -> Element<'_, Message> {
        let Some(v) = self.selected() else {
            let items = self.page_tabs(None, 0);
            let bar = (!items.is_empty()).then(|| strip::strip(l, &items, None, false, None));
            return column![]
                .push(bar)
                .push(self.main_body(l))
                .spacing(kit::block::GAP)
                .padding(kit::block::GAP)
                .height(Length::Fill)
                .into();
        };
        let id = v.id();
        let tabs = &v.model.tabs;
        let layout = tabs.layout();
        let focus = layout.focus();
        let zoomed = tabs.zoomed();
        let page = match self.active_tab() {
            Some(Tab::Page(p)) => Some(*p),
            _ => None,
        };
        let project = move |m: repo_model::Msg| Message::Project(id, m.into());
        let names: Vec<String> = self
            .rail
            .model
            .projects()
            .into_iter()
            .map(|p| p.1)
            .collect();
        let backdrop = views::repo::empty::Backdrop {
            picture: self.rail.model.background(),
            projects: &names,
            focused: self.focused,
        };
        let group_view = |g: &mono_core::layout::splits::Group<Tab>| -> Element<'_, Message> {
            let focused = g.id == focus;
            let items = self.group_items(v, g, focused, page);
            let gid = g.id;
            let scroll: strip::OnScroll<'_> =
                Box::new(move |vp| Message::StripScrolled(id, gid, vp));
            let bar = (!items.is_empty()).then(|| {
                strip::strip_with_menu(
                    l,
                    &items,
                    Some(id),
                    Some((strip::strip_id(id, gid), scroll)),
                    self.strips
                        .get(&(id, gid))
                        .map_or((false, 0.0), |s| (s.offset > 0.5, s.offset)),
                    Some(strip::buttons(l, id, gid, zoomed == Some(gid))),
                )
            });
            let body = match page {
                Some(p) if focused => self.page(l, p),
                _ => v
                    .group_view(l, g.id, self.editor_keys(), &backdrop)
                    .map(move |m| Message::Project(id, m)),
            };
            let session =
                page.is_none_or(|_| !focused) && matches!(g.active_tab(), Some(Tab::Session));
            let own = page.is_some() && focused;
            let body = if session || own {
                body
            } else {
                kit::block::block(l, kit::block::Level::Body, body)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into()
            };
            column![]
                .push(bar)
                .push(body)
                .spacing(kit::block::GAP)
                .padding(kit::block::GAP)
                .height(Length::Fill)
                .into()
        };
        if let Some(g) = zoomed.and_then(|z| layout.group(z)) {
            return group_view(g);
        }
        let children = layout.groups().into_iter().map(group_view).collect();
        let mut view = splits::Splits::new(
            splits::Shape::of(layout.root()),
            children,
            move |split, first, total| {
                project(repo_model::Msg::Split(SplitAct::Resize {
                    split,
                    first,
                    total,
                }))
            },
        )
        .look(l);
        if tabs.dragging() {
            view = view.on_drop(move |zone| project(repo_model::Msg::Split(SplitAct::Drop(zone))));
        }
        view.into()
    }

    fn main_body(&self, l: Look) -> Element<'_, Message> {
        if let Some(Tab::Page(p)) = self.active_tab() {
            return self.page(l, *p);
        }
        let say: Element<'_, Message> = match self.rail.model.selected() {
            Some(_) => faint(l, "opening…"),
            None if !self.rail.model.is_loaded() => faint(l, "reading projects…"),
            None => l.text(NO_PROJECT).color(color(theme::TEXT_MUTED)).into(),
        };
        kit::block::body(l, say)
    }

    fn page(&self, l: Look, p: Page) -> Element<'_, Message> {
        if p == Page::Board {
            return self.board.view(l).map(Message::Board);
        }
        if p == Page::Calendar {
            return self.calendar.view(l).map(Message::Calendar);
        }
        if p == Page::Search {
            return self.search.view(l).map(Message::Search);
        }
        if p == Page::Skills {
            return self.skills.view(l).map(Message::Skills);
        }
        if p == Page::Audit {
            return self.audit.view(l).map(Message::Audit);
        }
        if p == Page::Vault {
            return self.secrets.view(l).map(Message::Secrets);
        }
        if p == Page::Memory {
            return self.memory.view(l).map(Message::Memory);
        }
        if p == Page::Notes {
            return self.notes.view(l).map(Message::Notes);
        }
        if p == Page::Monos {
            return self.monos.view(l).map(Message::Monos);
        }
        if p == Page::Infra {
            return self.infra.view(l).map(Message::Infra);
        }
        let col = column![
            l.text(format!(
                "{} · bus events: {}",
                p.about(),
                self.page_events.seen(p)
            ))
            .color(color(theme::TEXT_MUTED)),
        ]
        .spacing(4);
        kit::block::body(l, col)
    }

    fn vector_light<'a>(&self, l: Look) -> Element<'a, Message> {
        let p = self
            .settings
            .embed
            .vectors
            .as_ref()
            .map(mono_agents::embed::index::IndexHandle::progress);
        let state = views::settings::tools::vector_state(p.as_ref());
        let dot = l
            .text("●")
            .size(l.meta())
            .color(color(views::settings::tools::tone(&state)));
        let word = l
            .text(views::settings::tools::LIGHT)
            .size(l.meta())
            .color(color(theme::TEXT_MUTED));
        let face = kit::status::pressable_with(
            l,
            vec![
                row![
                    crate::icons::ui::bare(crate::icons::ui::Ui::Diamond, l.icon_sm())
                        .color(color(theme::TEXT_MUTED)),
                    word,
                    dot
                ]
                .spacing(4)
                .align_y(iced::alignment::Vertical::Center)
                .into(),
            ],
            Message::Run(Action::OpenSettings),
        );
        let tip = format!("Memory search: {}", state.detail());
        kit::button::with_tip(l, face, tip, iced::widget::tooltip::Position::Top)
    }

    fn status_bar<'a>(&'a self, l: Look) -> Element<'a, Message> {
        let Some(v) = self.selected() else {
            return frame::status_bar(l, Vec::new(), None, vec![self.vector_light(l)]);
        };
        let id = v.id();
        let to_app = |e: Element<'a, repo::Msg>| e.map(move |m| Message::Project(id, m));
        let left = v.status_left(l).into_iter().map(to_app).collect();
        let mut right: Vec<Element<'a, Message>> =
            v.status_right(l).into_iter().map(to_app).collect();
        let title = |s: &str| self.session_title(s);
        let trouble = self
            .settings
            .sync
            .status()
            .and_then(|s| views::settings::sync::trouble(s, &title));
        if let Some(t) = trouble {
            let part = kit::status::Part::muted(Some(crate::icons::ui::Ui::ArrowsClockwise), t)
                .all_in(theme::WARNING);
            let open = Message::Run(Action::OpenSettings);
            right.insert(0, kit::status::pressable(l, vec![part], Some(open)));
        }
        right.push(self.vector_light(l));
        frame::status_bar(l, left, v.status_notice(l).map(to_app), right)
    }
}

fn side_block<'a>(l: Look, content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    kit::block::block(l, kit::block::Level::Body, content)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn grip_offset() -> f32 {
    (kit::block::GAP - kit::line::HAIRLINE) / 2.0
}

fn with_terminal<'a>(l: Look, v: &'a RepoView, main: Element<'a, Message>) -> Element<'a, Message> {
    let id = v.id();
    let resize = move |_, first, total| Message::Project(id, repo::Msg::TermResize(first, total));
    if !v.terminal_open() {
        return splits::Splits::new(splits::Shape::Leaf(0), vec![main], resize)
            .look(l)
            .into();
    }
    let shape = splits::Shape::Split {
        id: 0,
        axis: Axis::Column,
        ratio: v.terminal_ratio(),
        first: Box::new(splits::Shape::Leaf(0)),
        second: Box::new(splits::Shape::Leaf(1)),
    };
    let pane = container(v.terminal_pane(l).map(move |m| Message::Project(id, m)))
        .padding(iced::Padding::new(kit::block::GAP).top(0.0))
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
    splits::Splits::new(shape, vec![main, pane], resize)
        .look(l)
        .into()
}

fn settings() -> iced::Settings {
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

fn window_settings(glass: bool) -> window::Settings {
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

#[allow(clippy::disallowed_methods, reason = "boot-time read")]
pub fn run(
    bus: Bus,
    paths: Vec<PathBuf>,
    offset: time::UtcOffset,
    agents: crate::wiring::AgentWiring,
) -> anyhow::Result<()> {
    crate::wiring::install(agents);
    crate::wiring::install_bus(bus.clone());
    let paths: Vec<PathBuf> = paths
        .into_iter()
        .chain(std::env::var_os("MONOCHROME_REPO").map(PathBuf::from))
        .collect();
    let db = repo::jobs::store_path();
    let glass = boot_glass(db.clone());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("mono-ui-pool")
        .enable_all()
        .build()?;
    let config = RefCell::new(Some(Config {
        paths,
        db,
        bus,
        pool: Pool(runtime.handle().clone()),
        offset,
    }));
    iced::application(
        move || {
            #[allow(clippy::expect_used, reason = "iced calls boot exactly once")]
            let config = config.borrow_mut().take().expect("booted once");
            App::boot(config)
        },
        App::update,
        App::view,
    )
    .title("Monochrome")
    .subscription(App::subscription)
    .settings(settings())
    .window(window_settings(glass))
    .theme(|app: &App| app.look.iced_theme())
    .style(|app: &App, _| crate::glass::style(app.look))
    .run()?;
    runtime.shutdown_background();
    Ok(())
}

#[cfg(test)]
mod tests;
