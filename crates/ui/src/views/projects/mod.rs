pub(crate) mod images;
pub(crate) mod jobs;
pub(crate) mod menu;
pub(crate) mod model;
pub(crate) mod monos;
pub(crate) mod profile_bar;
pub(crate) mod working;

use std::path::PathBuf;

use crate::widgets::virtual_list::Port;
use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, mouse_area, row, space, text_input, tooltip};
use iced::{Border, Element, Length, Point, Task};
use mono_core::domain::RepoId;
use mono_core::zone::LocalZone;

use self::menu::{Act, Field, Slot, Target};
use self::model::{Effect, Intent, Picture, ProjectRow, RailModel, Row};
use crate::glyphs;
use crate::icons::ui::{self, Ui};
use crate::keymap::{self, Action};
use crate::kit;
use crate::kit::avatar::{self, Animal};
use crate::pages::Page;
use crate::pool::Pool;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::ui_width;
use crate::widgets::menu as widget;
use crate::widgets::menu::Trigger;
use crate::widgets::pixmap::Pixmap;
use crate::widgets::virtual_list::VirtualList;

const LIST: &str = "projects-list";
const MONOS_LIST: &str = "projects-monos";
const WORKING_LIST: &str = "projects-working";

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Model(model::Msg),
    Scrolled(Port),
    Open(RepoId),
    OpenSearch,
    OpenCalendar,
    OpenAudit,
    OpenNotes,
    OpenMemory,
    OpenSecrets,
    OpenMonos,
    OpenMono(mono_core::domain::MonoId),
    MonosScrolled(Port),
    OpenSession(RepoId, crate::views::session::model::TabId),
    WorkingScrolled(Port),
    Stop(RepoId),
    Leave(RepoId, String),
    Guard(RepoId, Intent),
    Notifications(RepoId),
    ProjectSettings(RepoId),
    ProfileMenu,
    PickProfile(String),
    ProfileSettings,
}

impl From<model::Msg> for Msg {
    fn from(m: model::Msg) -> Self {
        Msg::Model(m)
    }
}

pub(crate) type Picker = fn() -> Option<PathBuf>;

pub(crate) struct ProjectsView {
    pool: Pool,
    db: Option<PathBuf>,
    picker: Picker,
    image_picker: Picker,
    pub(crate) model: RailModel,
    list: VirtualList,
    monos_list: VirtualList,
    working_list: VirtualList,
    search_path: Option<std::ffi::OsString>,
    zone: LocalZone,
}

impl ProjectsView {
    pub(crate) fn new(pool: Pool, db: Option<PathBuf>, zone: LocalZone) -> Self {
        Self::with_picker(pool, db, zone, jobs::pick_folder)
    }

    pub(crate) fn with_picker(
        pool: Pool,
        db: Option<PathBuf>,
        zone: LocalZone,
        picker: Picker,
    ) -> Self {
        Self {
            pool,
            db,
            picker,
            image_picker: jobs::pick_image,
            model: RailModel::default(),
            list: VirtualList::token(LIST, Look::ctrl),
            monos_list: VirtualList::token(MONOS_LIST, Look::ctrl),
            working_list: VirtualList::token(WORKING_LIST, Look::ctrl),
            search_path: None,
            zone,
        }
    }

    pub(crate) fn with_search_path(mut self, path: std::ffi::OsString) -> Self {
        self.search_path = Some(path);
        self
    }

    #[cfg(test)]
    fn with_image_picker(mut self, picker: Picker) -> Self {
        self.image_picker = picker;
        self
    }

    pub(crate) fn follow(&mut self, look: Look) {
        self.list.follow(look);
        self.monos_list.follow(look);
        self.working_list.follow(look);
    }

    pub(crate) fn boot(&mut self, paths: Vec<PathBuf>) -> Task<Msg> {
        let fx = self.model.boot(paths);
        self.effects(fx)
    }

    fn effects(&self, fx: Vec<Effect>) -> Task<Msg> {
        Task::batch(fx.into_iter().map(|e| self.effect(e)))
    }

    fn effect(&self, e: Effect) -> Task<Msg> {
        Task::perform(
            run(
                self.pool.clone(),
                self.db.clone(),
                (self.picker, self.image_picker),
                self.search_path.clone(),
                self.zone.clone(),
                e,
            ),
            |m| m,
        )
    }

    pub(crate) fn takes_keys(&self) -> bool {
        self.model.menu().is_some()
            || self.model.confirming().is_some()
            || self.model.confirming_group().is_some()
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Model(m) => {
                let fx = self.model.update(m);
                self.effects(fx)
            }
            Msg::Scrolled(v) => {
                self.list.scrolled(v);
                Task::none()
            }
            Msg::WorkingScrolled(v) => {
                self.working_list.scrolled(v);
                Task::none()
            }
            Msg::MonosScrolled(v) => {
                self.monos_list.scrolled(v);
                Task::none()
            }
            Msg::Open(_)
            | Msg::OpenSearch
            | Msg::OpenCalendar
            | Msg::OpenAudit
            | Msg::OpenNotes
            | Msg::OpenMemory
            | Msg::OpenSecrets
            | Msg::OpenMonos
            | Msg::OpenMono(_)
            | Msg::OpenSession(..)
            | Msg::Stop(_)
            | Msg::Leave(..)
            | Msg::Guard(..)
            | Msg::Notifications(_)
            | Msg::ProjectSettings(_)
            | Msg::ProfileMenu
            | Msg::PickProfile(_)
            | Msg::ProfileSettings => Task::none(),
        }
    }

    #[cfg(test)]
    pub(crate) fn view(
        &self,
        l: Look,
        width: f32,
        dirty: impl Fn(RepoId) -> Option<Counter>,
    ) -> Element<'_, Msg> {
        self.view_working(l, width, dirty, (&[], None))
    }

    pub(crate) fn view_working<'a>(
        &'a self,
        l: Look,
        width: f32,
        dirty: impl Fn(RepoId) -> Option<Counter>,
        (working, bar): (&[working::Working], Option<&profile_bar::Bar>),
    ) -> Element<'a, Msg> {
        let m = &self.model;
        let room = line_room(width);
        let rows = m.rows();
        let selected = m.selected();
        let h = self.list.row_height();
        let body: Element<'_, Msg> = if !m.is_loaded() {
            faint(l, "reading projects…")
        } else if rows.is_empty() {
            faint(l, "no projects yet")
        } else {
            self.list.view(
                rows.len(),
                |ix| row_view(l, (room, h), m, &rows[ix], selected, &dirty),
                Msg::Scrolled,
            )
        };
        let mut col = column![].padding([0.0, SIDE]);
        if let Some(bar) = bar {
            col = col.push(container(profile_bar::view(l, bar)).padding(SEARCH_MARGIN));
        }
        col = col.push(search_row(l, width));
        for (icon, label, press) in nav_rows() {
            col = col.push(kit::row::nav_item(l, icon, label, false, press));
        }
        col = col.push(monos::section(l, &m.monos, &self.monos_list));
        let add = kit::section::plus(l, (!m.is_busy()).then(|| model::Msg::Add.into()));
        let trailing: Element<'_, Msg> = if m.is_busy() {
            row![
                l.text("adding…")
                    .size(l.meta())
                    .color(color(theme::TEXT_FAINT)),
                add
            ]
            .spacing(kit::section::GAP)
            .align_y(iced::alignment::Vertical::Center)
            .into()
        } else {
            add
        };
        col = col.push(kit::section::section_label(l, "Projects", Some(trailing)));
        col = col.push(container(body).height(Length::Fill));
        if let Some(w) = working::section(l, working, &self.working_list) {
            col = col.push(w);
        }
        if let Some(n) = m.notice() {
            col = col.push(
                container(
                    l.text(n.to_owned())
                        .size(l.meta())
                        .color(color(theme::ACCENT)),
                )
                .padding([4.0, kit::row::PAD]),
            );
        }
        col.height(Length::Fill).into()
    }

    pub(crate) fn overlay(&self, l: Look) -> Option<Element<'_, Msg>> {
        if let Some(p) = self.model.confirming() {
            let path = p.path.display().to_string();
            return Some(delete_question(l, &p.name, &path, self.model.purging()));
        }
        if let Some(g) = self.model.confirming_group() {
            return Some(delete_group_question(l, g));
        }
        let menu = self.model.menu()?;
        let (x, y) = menu.at;
        Some(
            widget::view(
                l,
                self.model.menu_items(),
                menu.nav.clone(),
                widget::Placement::At(Point::new(x, y)),
                move |slot, focus| slot_view(l, slot, focus),
            )
            .map(|m| model::Msg::Menu(m).into()),
        )
    }
}

pub(crate) const DELETE_SESSIONS: &str = "Also delete its sessions and their worktrees";

fn delete_question<'a>(l: Look, name: &str, path: &str, purge: bool) -> Element<'a, Msg> {
    let sessions = kit::input::check(l, purge)
        .label(DELETE_SESSIONS)
        .on_toggle(|on| model::Msg::DeleteSessions(on).into());
    question(
        l,
        format!("Delete {name}?"),
        [
            l.text(path.to_owned())
                .size(l.mono)
                .font(theme::mono_font())
                .color(color(theme::TEXT_MUTED))
                .into(),
            l.text(
                "The project leaves Monochrome with its settings. The directory is not touched.",
            )
            .size(l.mono)
            .color(color(theme::TEXT_MUTED))
            .into(),
            sessions.into(),
        ],
        model::Msg::DeleteAnswer,
    )
}

fn delete_group_question<'a>(l: Look, name: &str) -> Element<'a, Msg> {
    question(
        l,
        format!("Delete group {name}?"),
        [l.text("Its projects move to ungrouped; none is removed.")
            .size(l.mono)
            .color(color(theme::TEXT_MUTED))
            .into()],
        model::Msg::DeleteGroupAnswer,
    )
}

fn question<const N: usize>(
    l: Look,
    title: String,
    lines: [Element<'_, Msg>; N],
    answer: fn(bool) -> model::Msg,
) -> Element<'_, Msg> {
    let mut col = column![l.text(title).color(color(theme::TEXT_STRONG))].spacing(6);
    for line in lines {
        col = col.push(line);
    }
    let card = container(
        col.push(
            row![
                button(l.text("Delete"))
                    .style(button::danger)
                    .on_press(answer(true).into()),
                button(l.text("Cancel"))
                    .style(button::text)
                    .on_press(answer(false).into()),
            ]
            .spacing(6),
        ),
    )
    .padding(12)
    .max_width(480)
    .style(widget::card_style(l));
    iced::widget::opaque(
        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .center(Length::Fill),
    )
}

fn slot_view<'a>(l: Look, slot: &Slot, focus: Option<usize>) -> Element<'a, widget::Msg<Act>> {
    let act = |a: Act| widget::Msg::Act(a);
    let field = |hint: &str, draft: &str, which: Field| {
        text_input(hint, draft)
            .size(l.ui)
            .padding([2, 6])
            .on_input(move |t| act(Act::Edit(which, t)))
            .on_submit(act(Act::Submit(which)))
    };
    match slot {
        Slot::Header { draft, picture } => {
            let mut r = row![].spacing(6).align_y(iced::alignment::Vertical::Center);
            if let Some(p) = picture {
                r = r.push(p.view(cells(p.size().0), 1.0));
            }
            container(r.push(field("Name", draft, Field::Name)))
                .padding([4, 6])
                .into()
        }
        Slot::NewGroup { draft } => container(field("New group…", draft, Field::NewGroup))
            .padding([2, 6])
            .into(),
        Slot::Colours { current } => {
            let mut r = row![].spacing(3).align_y(iced::alignment::Vertical::Center);
            for (ix, name) in theme::PROJECT_COLOURS.into_iter().enumerate() {
                let on = current.as_deref() == Some(name);
                r = r.push(swatch(
                    l,
                    format!("colour-{name}"),
                    theme::project_colour(name),
                    (on, focus == Some(ix)),
                    act(Act::Colour(Some(name))),
                ));
            }
            r = r.push(swatch(
                l,
                "colour-none".to_owned(),
                None,
                (
                    current.is_none(),
                    focus == Some(theme::PROJECT_COLOURS.len()),
                ),
                act(Act::Colour(None)),
            ));
            container(r).padding([6, 6]).into()
        }
        Slot::Glyphs {
            current,
            colour,
            auto,
        } => {
            let shown = avatar::animal_for(auto).unwrap_or(Animal::Cat);
            let mut picks: Vec<Element<'a, widget::Msg<Act>>> = vec![glyph_cell(
                l,
                "glyph-none".to_owned(),
                &glyphs::avatar(shown, *colour, 1),
                theme::DIM_ALPHA,
                (current.is_none(), focus == Some(0)),
                act(Act::Glyph(None)),
            )];
            for (ix, name) in avatar::NAMES.into_iter().enumerate() {
                let animal = avatar::animal_for(name).unwrap_or(Animal::Cat);
                picks.push(glyph_cell(
                    l,
                    format!("glyph-{name}"),
                    &glyphs::avatar(animal, *colour, 1),
                    1.0,
                    (current.as_deref() == Some(name), focus == Some(ix + 1)),
                    act(Act::Glyph(Some(name))),
                ));
            }
            let mut col = column![].spacing(2);
            let mut it = picks.into_iter();
            loop {
                let line: Vec<_> = it.by_ref().take(7).collect();
                if line.is_empty() {
                    break;
                }
                col = col.push(row(line).spacing(2));
            }
            container(col).padding([4, 6]).into()
        }
    }
}

fn border_tone(l: Look, on: bool, focused: bool) -> u32 {
    if focused {
        theme::ACCENT
    } else if on {
        theme::TEXT_STRONG
    } else {
        l.border()
    }
}

fn swatch<'a, M: Clone + 'a>(
    l: Look,
    id: String,
    colour: Option<u32>,
    (on, focused): (bool, bool),
    press: M,
) -> Element<'a, M> {
    let content: Element<'a, M> = match colour {
        Some(_) => space().into(),
        None => iced::widget::text("×")
            .size(l.meta())
            .color(color(theme::TEXT_MUTED))
            .center()
            .into(),
    };
    let b = button(content)
        .width(17)
        .height(17)
        .padding(0)
        .style(move |_, _| button::Style {
            background: colour.map(|c| color(c).into()),
            border: Border {
                color: color(border_tone(l, on, focused)),
                width: if on || focused { 2.0 } else { 1.0 },
                radius: 0.0.into(),
            },
            ..Default::default()
        })
        .on_press(press);
    container(b).id(id).into()
}

fn glyph_cell<'a, M: Clone + 'a>(
    l: Look,
    id: String,
    pix: &std::sync::Arc<Pixmap>,
    alpha: f32,
    (on, focused): (bool, bool),
    press: M,
) -> Element<'a, M> {
    let b = button(
        container(pix.view(cells(pix.size().0), alpha))
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(30)
    .height(30)
    .padding(0)
    .style(move |_, _| button::Style {
        border: Border {
            color: color(border_tone(l, on, focused)),
            width: if on || focused { 2.0 } else { 1.0 },
            radius: 0.0.into(),
        },
        ..Default::default()
    })
    .on_press(press);
    container(b).id(id).into()
}

async fn run(
    pool: Pool,
    db: Option<PathBuf>,
    pickers: (Picker, Picker),
    search_path: Option<std::ffi::OsString>,
    zone: LocalZone,
    e: Effect,
) -> Msg {
    let (folder, image) = pickers;
    match e {
        Effect::Load {
            job,
            register,
            shelf,
        } => {
            let search = search_path.unwrap_or_default();
            let r = pool
                .run(move || jobs::load(db.as_deref(), &search, &register, shelf.as_deref()))
                .await;
            model::Msg::Loaded {
                job,
                result: r.unwrap_or(Err("the registry job died".into())),
            }
            .into()
        }
        Effect::PickFolder => model::Msg::Picked(pool.run(folder).await.flatten()).into(),
        Effect::Register(path, shelf) => {
            let search = search_path.unwrap_or_default();
            let r = pool
                .run(move || jobs::register(db.as_deref(), &search, &path, shelf.as_deref()))
                .await;
            model::Msg::Added(r.unwrap_or(Err("the register job died".into()))).into()
        }
        Effect::PickImage { id, image: kind } => model::Msg::ImagePicked {
            id,
            image: kind,
            path: pool.run(image).await.flatten(),
        }
        .into(),
        Effect::LoadLogo { id, path } => {
            let p = path.clone();
            let r = pool.run(move || images::load_logo(&p)).await;
            model::Msg::LogoRead {
                id,
                path,
                result: r.unwrap_or(Err("the image job died".into())),
            }
            .into()
        }
        Effect::LoadBackground { id, path } => {
            let p = path.clone();
            let r = pool.run(move || images::load_background(&p)).await;
            model::Msg::BackgroundRead {
                id,
                path,
                result: r.unwrap_or(Err("the image job died".into())),
            }
            .into()
        }
        Effect::Wake { after } => {
            pool.sleep(std::time::Duration::from_secs(after)).await;
            model::Msg::Reload.into()
        }
        Effect::ReadEditors { job } => {
            let r = pool.run(move || jobs::editors(db.as_deref())).await;
            model::Msg::Editors {
                job,
                result: r.unwrap_or(Err("the settings job died".into())),
            }
            .into()
        }
        Effect::Write(w) => {
            let reload = w.reloads();
            let r = pool
                .run(move || jobs::write(db.as_deref(), &w, search_path.as_deref(), &zone))
                .await;
            model::Msg::Done {
                result: r.unwrap_or(Err("the write job died".into())),
                reload,
            }
            .into()
        }
        Effect::Open(id) => Msg::Open(id),
        Effect::Stop(id) => Msg::Stop(id),
        Effect::Leave(id, profile) => Msg::Leave(id, profile),
        Effect::Guard(id, intent) => Msg::Guard(id, intent),
        Effect::Notifications(id) => Msg::Notifications(id),
        Effect::ProjectSettings(id) => Msg::ProjectSettings(id),
    }
}

fn dots_room(l: Look) -> f32 {
    l.icon_sm() + 2.0 * DOTS_PAD
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Counter {
    pub(crate) added: u64,
    pub(crate) removed: u64,
    pub(crate) parallel: bool,
}

impl Counter {
    pub(crate) fn lines((added, removed): (u64, u64)) -> Self {
        Self {
            added,
            removed,
            parallel: false,
        }
    }

    fn words(self) -> String {
        format!("+{}-{}", abbrev(self.added), abbrev(self.removed))
    }
}

pub(crate) const PARALLEL: Ui = Ui::Columns;
pub(crate) const PARALLEL_TIP: &str = "parallel sessions: the main checkout's changes";

fn badge_room(l: Look, counts: Option<Counter>) -> f32 {
    counts.map_or(0.0, |c| {
        let chars = c.words().chars().count();
        let note = if c.parallel {
            l.icon_sm() + COUNT_GAP
        } else {
            0.0
        };
        f32::from(u16::try_from(chars).unwrap_or(u16::MAX)) * l.meta() * 0.6 + COUNT_GAP + note
    })
}

fn faint<'a>(l: Look, s: &str) -> Element<'a, Msg> {
    container(
        l.text(s.to_owned())
            .size(l.meta())
            .color(color(theme::TEXT_FAINT)),
    )
    .padding([0.0, kit::row::PAD])
    .height(l.row_h())
    .center_y(l.row_h())
    .into()
}

pub(crate) fn abbrev(n: u64) -> String {
    let short = |n: u64, unit: u64, suffix: &str| {
        let tenths = n * 10 / unit;
        if tenths < 100 {
            format!("{}.{}{suffix}", tenths / 10, tenths % 10)
        } else {
            format!("{}{suffix}", n / unit)
        }
    };
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => short(n, 1_000, "k"),
        _ => short(n, 1_000_000, "M"),
    }
}

fn nav_rows() -> [(Ui, &'static str, Option<Msg>); 6] {
    [
        (Ui::Notepad, "Notes", Some(Msg::OpenNotes)),
        (Ui::Diamond, "Memory", Some(Msg::OpenMemory)),
        (Ui::Robot, "Assistants", Some(Msg::OpenMonos)),
        (Ui::CalendarBlank, "Calendar", Some(Msg::OpenCalendar)),
        (Ui::ShieldCheck, "Audit", Some(Msg::OpenAudit)),
        (Ui::Vault, "Secrets", Some(Msg::OpenSecrets)),
    ]
}

fn search_row<'a>(l: Look, width: f32) -> Element<'a, Msg> {
    let key =
        keymap::chord_for(Action::OpenPage(Page::Search)).map_or_else(String::new, |c| c.label());
    let inner = (width - 2.0 * (SIDE + SEARCH_MARGIN)).max(0.0);
    container(kit::input::launcher(
        l,
        Ui::MagnifyingGlass,
        "Search",
        &key,
        inner,
        Msg::OpenSearch,
    ))
    .padding(SEARCH_MARGIN)
    .into()
}

pub(crate) fn profile_menu_place(l: Look, origin: Point, width: f32) -> (Point, f32) {
    let inset = kit::block::inset(l);
    let at = Point::new(
        origin.x + inset + SIDE + SEARCH_MARGIN,
        origin.y + inset + SEARCH_MARGIN + l.ctrl() + profile_bar::MENU_GAP,
    );
    (at, (width - 2.0 * (inset + SIDE + SEARCH_MARGIN)).max(0.0))
}

pub(crate) fn profile_menu<'a>(
    l: Look,
    bar: &profile_bar::Bar,
    origin: Point,
    width: f32,
) -> Element<'a, Msg> {
    let (at, w) = profile_menu_place(l, origin, width);
    let (bar, room) = (bar.clone(), bar_room(width));
    kit::popover::anchored(at, w, Msg::ProfileMenu, move |_| {
        container(profile_bar::menu(l, &bar, room)).width(w).into()
    })
}

fn bar_room(width: f32) -> f32 {
    (width - 2.0 * (SIDE + SEARCH_MARGIN + 1.0)).max(0.0)
}

fn line_room(width: f32) -> f32 {
    (width - 2.0 * (SIDE + kit::row::PAD)).max(0.0)
}

const SIDE: f32 = 4.0;
const SEARCH_MARGIN: f32 = theme::MAX_PAD;
const GAP: f32 = 4.0;
const COUNT_GAP: f32 = 4.0;
const CHIP_W: f32 = 3.0;
const INDENT: f32 = 12.0;
const DOTS_PAD: f32 = 4.0;

fn cut_name(name: &str, suffix: &str, room: f32, width: &dyn Fn(&str) -> f32) -> String {
    let left = (room - width(suffix)).max(0.0);
    format!("{}{suffix}", crate::layout::elide_to(name, left, width))
}

fn name_label<'a>(
    l: Look,
    name: &str,
    suffix: &str,
    room: f32,
    text: impl Fn(String) -> iced::widget::Text<'a>,
) -> Element<'a, Msg> {
    let width = |t: &str| ui_width(t, l.ui);
    let shown = cut_name(name, suffix, room, &width);
    let full = format!("{name}{suffix}");
    let label = text(shown.clone()).wrapping(Wrapping::None);
    if shown == full {
        return label.into();
    }
    tooltip(
        label,
        container(l.text(full).size(l.meta()).wrapping(Wrapping::None))
            .padding(4)
            .style(widget::card_style(l)),
        tooltip::Position::Bottom,
    )
    .into()
}

fn chip<'a>(l: Look, colour: Option<&str>) -> Element<'a, Msg> {
    let c = colour.and_then(theme::project_colour);
    container(space())
        .width(CHIP_W)
        .height(l.row_h())
        .style(move |_| container::Style {
            background: c.map(|c| color(c).into()),
            ..Default::default()
        })
        .into()
}

fn mark<'a>(l: Look, glyph: Ui, tip: &str) -> Element<'a, Msg> {
    tooltip(
        ui::view(glyph, l.icon_sm()),
        container(l.text(tip.to_owned()).size(l.meta()))
            .padding(4)
            .style(widget::card_style(l)),
        tooltip::Position::Bottom,
    )
    .into()
}

fn picture_side(l: Look, pic: &Picture) -> f32 {
    if pic.face.is_some() {
        avatar::side(l)
    } else if pic.avatar {
        cells(pic.pixmap.size().0)
    } else {
        l.icon()
    }
}

fn cells(n: usize) -> f32 {
    f32::from(u16::try_from(n).unwrap_or(0))
}

fn icon<'a>(l: Look, pic: Picture) -> Element<'a, Msg> {
    let view = match pic.face {
        Some(face) => avatar::view(l, face, avatar::State::Idle),
        None => pic.pixmap.view(picture_side(l, &pic), 1.0),
    };
    match pic.note {
        Some(note) => tooltip(
            view,
            container(l.text(note).size(l.meta()))
                .padding(4)
                .style(widget::card_style(l)),
            tooltip::Position::Right,
        )
        .into(),
        None => view,
    }
}

fn dots<'a>(l: Look, target: Target) -> Element<'a, Msg> {
    Trigger::on_left(
        container(ui::view(Ui::DotsThree, l.icon_sm()))
            .padding([0.0, DOTS_PAD])
            .align_y(iced::alignment::Vertical::Center),
        move |p: Point| {
            model::Msg::OpenMenu {
                target: target.clone(),
                at: (p.x, p.y),
            }
            .into()
        },
    )
    .into()
}

fn row_view<'a>(
    l: Look,
    (room, h): (f32, f32),
    m: &RailModel,
    r: &Row,
    selected: Option<RepoId>,
    dirty: &impl Fn(RepoId) -> Option<Counter>,
) -> Element<'a, Msg> {
    let menu_on = |t: &Target| m.menu().is_some_and(|menu| &menu.target == t);
    let over = |t: &Target| m.hovered() == Some(t) || menu_on(t);
    let (body, target): (Element<'a, Msg>, Option<Target>) = match r {
        Row::Group {
            name,
            count,
            folded,
            colour,
        } => {
            let target = Target::Group(name.clone());
            let pic = m.group_picture(name, colour.as_deref().and_then(theme::project_colour));
            let side = cells(pic.size().0);
            let taken = l.icon_sm() + side + dots_room(l) + 3.0 * kit::section::GAP;
            let label = row![
                pic.view(side, 1.0),
                name_label(l, name, &format!(" ({count})"), room - taken, |t| {
                    kit::section::label_text(l, t)
                }),
            ]
            .spacing(kit::section::GAP)
            .align_y(iced::alignment::Vertical::Center);
            let trailing = over(&target).then(|| dots(l, target.clone()));
            (
                kit::section::fold_label(
                    l,
                    !folded,
                    label.into(),
                    trailing,
                    h,
                    model::Msg::ToggleGroup(name.clone()).into(),
                ),
                Some(target),
            )
        }
        Row::Heading => (
            container(kit::section::label_text(l, "Ungrouped"))
                .padding(
                    iced::Padding::from([0.0, kit::section::PAD]).top((h - l.row_h()).max(0.0)),
                )
                .height(h)
                .center_y(h)
                .into(),
            None,
        ),
        Row::Archived { count, open } => (
            kit::section::fold_label(
                l,
                *open,
                kit::section::label_text(l, format!("Archived ({count})")).into(),
                None,
                h,
                model::Msg::ToggleArchived.into(),
            ),
            None,
        ),
        Row::Project(p) => {
            let target = Target::Project(p.id);
            let on = selected == Some(p.id);
            let (lead, label, trailing) =
                project_line(l, room, m, p, (on, over(&target)), dirty, &target);
            (
                kit::row::nav_row(
                    l,
                    lead,
                    label,
                    trailing,
                    on,
                    (!p.archived).then(|| model::Msg::Select(p.id).into()),
                ),
                Some(target),
            )
        }
    };
    let Some(target) = target else {
        return body;
    };
    let (open, enter, exit) = (target.clone(), target.clone(), target);
    mouse_area(Trigger::new(body, move |p: Point| {
        model::Msg::OpenMenu {
            target: open.clone(),
            at: (p.x, p.y),
        }
        .into()
    }))
    .on_enter(model::Msg::Hover(enter, true).into())
    .on_exit(model::Msg::Hover(exit, false).into())
    .into()
}

fn project_line<'a>(
    l: Look,
    room: f32,
    m: &RailModel,
    p: &ProjectRow,
    (on, over): (bool, bool),
    dirty: &impl Fn(RepoId) -> Option<Counter>,
    target: &Target,
) -> (Element<'a, Msg>, Element<'a, Msg>, Option<Element<'a, Msg>>) {
    let tones = kit::row::tones(on, true);
    let mut lead = row![]
        .spacing(GAP)
        .align_y(iced::alignment::Vertical::Center);
    let mut taken = CHIP_W;
    if p.indent {
        lead = lead.push(space().width(INDENT));
        taken += INDENT + GAP;
    }
    lead = lead.push(chip(l, p.colour.as_deref()));
    if let Some(project) = m.project(p.id) {
        let pic = m.picture(project, true);
        taken += GAP + picture_side(l, &pic);
        lead = lead.push(icon(l, pic));
    }
    taken += 2.0 * kit::row::GAP + dots_room(l).max(badge_room(l, dirty(p.id)));
    let marks = [
        (p.pinned, Ui::Star, "pinned"),
        (p.muted, Ui::BellSlash, "notifications muted"),
    ];
    for (shown, _, _) in marks {
        if shown {
            taken += GAP + l.icon_sm();
        }
    }
    let mut label = row![name_label(l, &p.name, "", room - taken, |t| {
        l.text(t).color(tones.label)
    })]
    .spacing(GAP)
    .align_y(iced::alignment::Vertical::Center);
    for (shown, glyph, tip) in marks {
        if shown {
            label = label.push(mark(l, glyph, tip));
        }
    }
    let trailing = if over {
        Some(dots(l, target.clone()))
    } else {
        dirty(p.id).map(|c| {
            let count = |s: String, tone: u32| {
                l.text(s)
                    .font(theme::mono_font())
                    .size(l.meta())
                    .color(color(tone))
                    .wrapping(Wrapping::None)
            };
            let counts = row![
                count(format!("+{}", abbrev(c.added)), theme::ADDED),
                count(format!("-{}", abbrev(c.removed)), theme::REMOVED),
            ]
            .spacing(COUNT_GAP);
            if !c.parallel {
                return counts.into();
            }
            counts.push(mark(l, PARALLEL, PARALLEL_TIP)).into()
        })
    };
    (lead.into(), label.into(), trailing)
}

#[cfg(test)]
mod tests {
    use super::model::tests::registry;
    use super::model::{Loaded, Registry};
    use super::*;
    use crate::testing::simulator;
    use crate::views::projects::model::ShelfEdit;

    fn rail(registry: Registry) -> (ProjectsView, tokio::runtime::Runtime) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut v = ProjectsView::new(Pool::new(rt.handle().clone()), None, LocalZone::utc())
            .with_search_path(std::ffi::OsString::new());
        let _ = v.boot(Vec::new());
        let _ = v.update(
            model::Msg::Loaded {
                job: 1,
                result: Ok(Loaded::of(registry)),
            }
            .into(),
        );
        (v, rt)
    }

    fn pickers(v: &ProjectsView) -> (Picker, Picker) {
        (v.picker, v.image_picker)
    }

    fn clicked(v: &ProjectsView, label: &str) -> Vec<Msg> {
        let mut ui = simulator(v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |_| None));
        if let Err(e) = ui.click(label) {
            panic!("{label}: {e}");
        }
        ui.into_messages().collect()
    }

    #[test]
    fn counts_abbreviate_to_four_characters() {
        for (n, want) in [
            (0, "0"),
            (999, "999"),
            (1_000, "1.0k"),
            (2_264, "2.2k"),
            (9_999, "9.9k"),
            (22_640, "22k"),
            (999_999, "999k"),
            (1_200_000, "1.2M"),
            (45_000_000, "45M"),
        ] {
            assert_eq!(abbrev(n), want, "{n}");
        }
    }

    #[test]
    fn parallel_sessions_put_a_note_beside_the_main_counts() {
        let reg = registry();
        let trowel = reg.groups[1].1[1].id;
        let (v, _rt) = rail(reg);
        let both = Counter {
            parallel: true,
            ..Counter::lines((7, 1))
        };
        let mut ui = simulator(v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |id| {
            (id == trowel).then_some(both)
        }));
        let note = crate::testing::ph(PARALLEL);
        for label in ["trowel", "+7", "-1", note.as_str()] {
            assert!(ui.find(label).is_ok(), "{label}");
        }
        let mut ui = simulator(v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |id| {
            (id == trowel).then_some(Counter::lines((7, 1)))
        }));
        assert!(ui.find(note.as_str()).is_err(), "one session, no note");
    }

    #[test]
    fn rows_show_groups_projects_and_dirty_counts() {
        let reg = registry();
        let trowel = reg.groups[1].1[1].id;
        let (v, _rt) = rail(reg);
        let mut ui = simulator(v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |id| {
            (id == trowel).then_some(Counter::lines((12, 3)))
        }));
        for label in [
            "Wombat (2)",
            "trowel",
            "Projects",
            "sprout",
            "Ungrouped",
            "+12",
            "-3",
        ] {
            assert!(ui.find(label).is_ok(), "{label}");
        }
        assert!(ui.find("+ Add project").is_err(), "the + on the label adds");
        assert!(ui.snapshot(&theme::Look::DEFAULT.iced_theme()).is_ok());
    }

    #[test]
    fn the_rail_stacks_search_nav_rows_monos_and_projects_inside_its_side_padding() {
        use crate::testing::ph;
        let (v, _rt) = rail(registry());
        let w = crate::layout::PROJECTS_W;
        let l = Look::DEFAULT;
        let el: Element<'_, Msg> = container(v.view(l, w, |_| None))
            .width(w)
            .height(800)
            .into();
        let mut ui = simulator(el);
        let mut at = |t: &str| ui.find(t).unwrap().bounds();
        let order = [
            ph(Ui::MagnifyingGlass),
            "Notes".to_owned(),
            "Memory".to_owned(),
            "Assistants".to_owned(),
            "Calendar".to_owned(),
            "Audit".to_owned(),
            "Secrets".to_owned(),
            "Monos".to_owned(),
            "No monos yet".to_owned(),
            "Projects".to_owned(),
            "Wombat (2)".to_owned(),
        ];
        let rects: Vec<_> = order.iter().map(|t| at(t)).collect();
        for pair in rects.windows(2) {
            assert!(
                pair[0].y + pair[0].height <= pair[1].y + 0.5,
                "{order:?}: {rects:?}"
            );
        }
        assert!((rects[0].x - 24.0).abs() < 0.5, "{:?}", rects[0]);
        let notes = at(&ph(Ui::Notepad));
        assert!((notes.x - 12.0).abs() < 0.5, "{notes:?}");
        let step = rects[2].y - rects[1].y;
        assert!((step - l.ctrl()).abs() < 0.5, "{step}");
        let monos = rects[7];
        assert!((monos.x - 12.0).abs() < 0.5, "{monos:?}");
        assert!(
            monos.y - (rects[6].y + rects[6].height) >= kit::section::TOP,
            "{monos:?}"
        );
    }

    #[test]
    fn the_unbuilt_nav_rows_are_drawn_and_send_nothing_and_calendar_audit_and_secrets_open_pages() {
        let (v, _rt) = rail(registry());
        let monos = clicked(&v, "Assistants");
        assert!(matches!(monos.as_slice(), [Msg::OpenMonos]));
        assert!(matches!(
            clicked(&v, "Calendar").as_slice(),
            [Msg::OpenCalendar]
        ));
        assert!(matches!(clicked(&v, "Audit").as_slice(), [Msg::OpenAudit]));
        assert!(matches!(clicked(&v, "Notes").as_slice(), [Msg::OpenNotes]));
        assert!(matches!(
            clicked(&v, "Memory").as_slice(),
            [Msg::OpenMemory]
        ));
        assert!(matches!(
            clicked(&v, "Secrets").as_slice(),
            [Msg::OpenSecrets]
        ));
        let tones = nav_rows().map(|(_, label, press)| (label, press.is_some()));
        assert_eq!(
            tones,
            [
                ("Notes", true),
                ("Memory", true),
                ("Assistants", true),
                ("Calendar", true),
                ("Audit", true),
                ("Secrets", true),
            ]
        );
    }

    #[test]
    fn presses_send_select_toggle_add_and_search_and_settings_is_not_here() {
        let reg = registry();
        let sprout = reg.ungrouped[1].id;
        let (v, _rt) = rail(reg);
        assert!(matches!(
            clicked(&v, "sprout").as_slice(),
            [Msg::Model(model::Msg::Select(id))] if *id == sprout
        ));
        assert!(matches!(
            clicked(&v, "Wombat (2)").as_slice(),
            [Msg::Model(model::Msg::ToggleGroup(g))] if g == "Wombat"
        ));
        let l = Look::DEFAULT;
        let w = crate::layout::PROJECTS_W;
        let mut ui = simulator(container(v.view(l, w, |_| None)).width(w));
        let label = ui.find("Projects").unwrap().bounds();
        let x = crate::layout::PROJECTS_W - SIDE - kit::section::PAD - l.chip() / 2.0;
        ui.point_at(Point::new(x, label.center_y()));
        ui.simulate(iced_test::simulator::click());
        assert!(matches!(
            ui.into_messages().collect::<Vec<_>>().as_slice(),
            [Msg::Model(model::Msg::Add)]
        ));
        assert!(
            simulator(v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |_| None))
                .find("Settings")
                .is_err(),
            "Settings lives in the title bar, not the rail"
        );
        assert!(matches!(
            clicked(&v, "Search").as_slice(),
            [Msg::OpenSearch]
        ));
    }

    #[test]
    fn the_search_row_shows_its_key_and_cuts_it_first_in_a_narrow_rail() {
        let (v, _rt) = rail(registry());
        let wide = |w| simulator(v.view(Look::DEFAULT, w, |_| None));
        assert!(
            wide(crate::layout::PROJECTS_W)
                .find(crate::keymap::keys("Ctrl+K"))
                .is_ok()
        );
        let mut at_min = wide(crate::layout::RAIL_MIN);
        assert!(at_min.find("Search").is_ok(), "the label stays whole");
        assert!(
            at_min.find(crate::keymap::keys("Ctrl+K")).is_err(),
            "the key is cut first"
        );
    }

    #[test]
    fn empty_and_loading_say_so() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let v = ProjectsView::new(Pool::new(rt.handle().clone()), None, LocalZone::utc())
            .with_search_path(std::ffi::OsString::new());
        assert!(
            simulator(v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |_| None))
                .find("reading projects…")
                .is_ok()
        );
        let (v, _rt) = rail(Registry::default());
        assert!(
            simulator(v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |_| None))
                .find("no projects yet")
                .is_ok()
        );
    }

    #[test]
    fn a_busy_add_cannot_be_pressed_and_effects_become_tasks() {
        let (mut v, _rt) = rail(registry());
        let _ = v.update(model::Msg::Add.into());
        let l = Look::DEFAULT;
        let w = crate::layout::PROJECTS_W;
        let mut ui = simulator(container(v.view(l, w, |_| None)).width(w));
        let label = ui.find("Projects").unwrap().bounds();
        let busy = ui.find("adding…").unwrap().bounds();
        assert!(busy.x > label.x + label.width, "the word sits before the +");
        let x = crate::layout::PROJECTS_W - SIDE - kit::section::PAD - l.chip() / 2.0;
        ui.point_at(Point::new(x, label.center_y()));
        ui.simulate(iced_test::simulator::click());
        assert_eq!(ui.into_messages().count(), 0, "the + waits for the add");
        let _ = v.update(model::Msg::Picked(Some("/nonexistent".into())).into());
        let _ = v.update(model::Msg::Added(Err("no".into())).into());
        assert!(
            simulator(v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |_| None))
                .find("no")
                .is_ok()
        );
        let _ = v.update(Msg::Open(mono_core::domain::RepoId::new()));
    }

    #[test]
    fn add_project_runs_picker_register_and_reload_in_the_pool() {
        use iced::futures::executor::block_on;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        let pool = Pool::new(rt.handle().clone());
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("m.db");
        let work = tmp.path().join("acme");
        std::fs::create_dir(&work).unwrap();
        mono_git::run::Git::locate()
            .unwrap()
            .raw(&work, &["init", "-q"], std::time::Duration::from_secs(10))
            .unwrap();
        let mut v =
            ProjectsView::with_picker(pool.clone(), Some(db.clone()), LocalZone::utc(), || {
                Some(PathBuf::from("/placeholder"))
            });
        let fx = v.model.update(model::Msg::Add);
        let msg = block_on(run(
            pool.clone(),
            Some(db.clone()),
            pickers(&v),
            Some(crate::testing::git_search()),
            LocalZone::utc(),
            fx[0].clone(),
        ));
        assert!(
            matches!(&msg, Msg::Model(model::Msg::Picked(Some(p))) if p.as_path() == std::path::Path::new("/placeholder")),
            "{msg:?}"
        );
        let none = block_on(run(
            pool.clone(),
            None,
            (|| None, || None),
            None,
            LocalZone::utc(),
            Effect::PickFolder,
        ));
        assert!(matches!(none, Msg::Model(model::Msg::Picked(None))));
        let fx = v.model.update(model::Msg::Picked(Some(work)));
        let added = block_on(run(
            pool.clone(),
            Some(db.clone()),
            pickers(&v),
            Some(crate::testing::git_search()),
            LocalZone::utc(),
            fx[0].clone(),
        ));
        let Msg::Model(added) = added else {
            panic!("{added:?}")
        };
        let fx = v.model.update(added);
        let loaded = block_on(run(
            pool.clone(),
            Some(db),
            pickers(&v),
            Some(crate::testing::git_search()),
            LocalZone::utc(),
            fx[0].clone(),
        ));
        let Msg::Model(loaded) = loaded else {
            panic!("{loaded:?}")
        };
        let fx = v.model.update(loaded);
        let [
            Effect::Write(model::Write::Shelf(_, ShelfEdit::Member(_, true))),
            Effect::Open(id),
        ] = fx.as_slice()
        else {
            panic!("{fx:?}")
        };
        assert_eq!(v.model.project(*id).map(|p| p.name.as_str()), Some("acme"));
        assert!(matches!(
            block_on(run(
                pool,
                None,
                pickers(&v),
                None,
                LocalZone::utc(),
                Effect::Open(*id)
            )),
            Msg::Open(_)
        ));
        let _ = v.effect(Effect::Open(*id));
    }

    use super::menu::MuteFor;
    use super::model::{Img, Write};
    use iced::advanced::mouse;
    use mono_core::domain::RepoMeta;
    use mono_core::store::repos::Meta;

    fn big(rail: &ProjectsView) -> iced_test::Simulator<'_, Msg> {
        iced_test::Simulator::with_size(
            crate::testing::settings(),
            iced::Size::new(1000.0, 900.0),
            rail.overlay(Look::DEFAULT).expect("a menu is open"),
        )
    }

    fn msgs(rail: &ProjectsView, label: &str) -> Vec<model::Msg> {
        let mut ui = big(rail);
        if let Err(e) = ui.click(label) {
            panic!("{label}: {e}");
        }
        ui.into_messages()
            .filter_map(|m| match m {
                Msg::Model(m) => Some(m),
                _ => None,
            })
            .filter(|m| !matches!(m, model::Msg::Menu(crate::widgets::menu::Msg::Hover(_))))
            .collect()
    }

    fn open_on(rail: &mut ProjectsView, target: Target) {
        let _ = rail.update(
            model::Msg::OpenMenu {
                target,
                at: (20.0, 30.0),
            }
            .into(),
        );
    }

    fn names_of(rail: &ProjectsView) -> Vec<String> {
        rail.model
            .rows()
            .iter()
            .map(|r| match r {
                model::Row::Project(p) => p.name.clone(),
                model::Row::Group { name, .. } => format!("[{name}]"),
                model::Row::Archived { count, .. } => format!("Archived {count}"),
                model::Row::Heading => "--".into(),
            })
            .collect()
    }

    fn id(rail: &ProjectsView, name: &str) -> RepoId {
        rail.model
            .rows()
            .iter()
            .find_map(|r| match r {
                model::Row::Project(p) if p.name == name => Some(p.id),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn a_right_press_on_a_row_opens_its_menu_where_the_pointer_is() {
        let (v, _rt) = rail(registry());
        for (label, want) in [("sprout", "project"), ("Wombat (2)", "group")] {
            let mut ui = simulator(v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |_| None));
            let at = ui.find(label).unwrap().visible_bounds().unwrap().center();
            ui.point_at(at);
            ui.simulate([iced::Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Right,
            ))]);
            let opened: Vec<Msg> = ui.into_messages().collect();
            let hit = opened.iter().find_map(|m| match m {
                Msg::Model(model::Msg::OpenMenu { target, at: p }) => Some((target.clone(), *p)),
                _ => None,
            });
            let Some((target, p)) = hit else {
                panic!("{label}: {opened:?}");
            };
            assert_eq!(p, (at.x, at.y), "at the pointer");
            assert_eq!(matches!(target, Target::Project(_)), want == "project");
        }
    }

    #[test]
    fn the_dots_show_on_the_row_the_pointer_is_over_and_open_its_menu() {
        let (mut v, _rt) = rail(registry());
        assert!(
            simulator(v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |_| None))
                .find(crate::testing::ph(Ui::DotsThree).as_str())
                .is_err()
        );
        let sprout = id(&v, "sprout");
        let _ = v.update(model::Msg::Hover(Target::Project(sprout), true).into());
        let mut ui = simulator(v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |_| None));
        ui.click(crate::testing::ph(Ui::DotsThree).as_str())
            .unwrap();
        let got: Vec<Msg> = ui.into_messages().collect();
        assert!(
            got.iter().any(|m| matches!(
                m,
                Msg::Model(model::Msg::OpenMenu { target: Target::Project(i), .. }) if *i == sprout
            )),
            "{got:?}"
        );
        let _ = v.update(model::Msg::Hover(Target::Group("Wombat".into()), true).into());
        assert!(
            simulator(v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |_| None))
                .find(crate::testing::ph(Ui::DotsThree).as_str())
                .is_ok()
        );
    }

    #[test]
    fn pinning_through_the_menu_reorders_the_rows_and_marks_the_row() {
        let reg = registry();
        let sprout = reg.ungrouped[1].id;
        let (mut v, _rt) = rail(reg.clone());
        open_on(&mut v, Target::Project(sprout));
        let pressed = msgs(&v, "Pin project");
        assert!(
            matches!(
                pressed.as_slice(),
                [model::Msg::Menu(crate::widgets::menu::Msg::Act(Act::Pin))]
            ),
            "{pressed:?}"
        );
        let fx = v.model.update(pressed.into_iter().next().unwrap());
        assert_eq!(fx, [Effect::Write(Write::Meta(sprout, Meta::Pinned(true)))]);
        let mut pinned = reg;
        pinned.ungrouped[1].meta.pinned = true;
        let Effect::Load { job, .. } = v.model.update(model::Msg::Reload).remove(0) else {
            panic!()
        };
        let _ = v.update(
            model::Msg::Loaded {
                job,
                result: Ok(model::Loaded {
                    ..model::Loaded::of(pinned)
                }),
            }
            .into(),
        );
        assert_eq!(names_of(&v)[5..], ["--", "sprout", "ansible"]);
        assert!(
            simulator(v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |_| None))
                .find(crate::testing::ph(Ui::Star).as_str())
                .is_ok()
        );
    }

    #[test]
    fn archiving_through_the_menu_moves_the_row_under_a_collapsed_archived_section() {
        let reg = registry();
        let sprout = reg.ungrouped[1].id;
        let (mut v, _rt) = rail(reg.clone());
        open_on(&mut v, Target::Project(sprout));
        let pressed = msgs(&v, "Archive");
        let fx = v.model.update(pressed.into_iter().next().unwrap());
        assert_eq!(fx, [Effect::Guard(sprout, model::Intent::Archive)]);
        let fx = v
            .model
            .update(model::Msg::Proceed(sprout, model::Intent::Archive));
        assert!(fx.contains(&Effect::Stop(sprout)));
        let mut archived = reg;
        archived.ungrouped[1].meta.archived = true;
        let Effect::Load { job, .. } = v.model.update(model::Msg::Reload).remove(0) else {
            panic!()
        };
        let _ = v.update(
            model::Msg::Loaded {
                job,
                result: Ok(model::Loaded {
                    ..model::Loaded::of(archived)
                }),
            }
            .into(),
        );
        assert_eq!(
            names_of(&v),
            [
                "[Gadgetry]",
                "rock",
                "[Wombat]",
                "proxy",
                "trowel",
                "--",
                "ansible",
                "Archived 1"
            ]
        );
        let got = clicked(&v, "Archived (1)");
        assert!(matches!(
            got.as_slice(),
            [Msg::Model(model::Msg::ToggleArchived)]
        ));
        let _ = v.update(model::Msg::ToggleArchived.into());
        assert_eq!(names_of(&v).last().map(String::as_str), Some("sprout"));
        let before = v.model.selected();
        let _ = v.update(model::Msg::Select(sprout).into());
        assert_eq!(v.model.selected(), before);
        let mut ui = simulator(v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |_| None));
        ui.click("sprout").unwrap();
        assert!(
            !ui.into_messages()
                .any(|m| matches!(m, Msg::Model(model::Msg::Select(_)))),
            "an archived row has no press"
        );
    }

    #[test]
    fn the_menu_shows_its_rows_and_every_visible_row_presses() {
        let mut reg = registry();
        reg.ungrouped[0].meta = RepoMeta {
            logo_path: Some("/img/a.png".into()),
            background_path: Some("/img/b.png".into()),
            muted_until: Some("forever".into()),
            ..RepoMeta::default()
        };
        let ansible = reg.ungrouped[0].id;
        let (mut v, _rt) = rail(reg);
        open_on(&mut v, Target::Project(ansible));
        {
            let mut ui = big(&v);
            for label in [
                "Choose logo…",
                "Remove logo",
                "Choose background image…",
                "Remove background",
                "Move to group",
                "Pin project",
                "Open containing folder",
                "Open in editor",
                "Mute notifications",
                "Notification settings",
                "Archive",
                "Delete…",
            ] {
                assert!(ui.find(label).is_ok(), "{label}");
            }
            assert!(ui.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
        }
        for (label, want) in [
            ("Open containing folder", Act::OpenFolder),
            ("Notification settings", Act::Notifications),
            ("Delete…", Act::Delete),
        ] {
            let m = msgs(&v, label);
            assert!(
                matches!(m.as_slice(), [model::Msg::Menu(crate::widgets::menu::Msg::Act(a))] if *a == want),
                "{label}: {m:?}"
            );
        }
        let mut ui = big(&v);
        ui.point_at(Point::new(900.0, 800.0));
        ui.simulate(iced_test::simulator::click());
        let got: Vec<Msg> = ui.into_messages().collect();
        assert!(got.iter().any(|m| matches!(
            m,
            Msg::Model(model::Msg::Menu(crate::widgets::menu::Msg::Dismiss))
        )));
        let _ = v.update(model::Msg::Menu(crate::widgets::menu::Msg::Dismiss).into());
        assert!(v.overlay(Look::DEFAULT).is_none() && !v.takes_keys());
    }

    #[test]
    fn colour_swatches_and_avatars_send_their_stored_names() {
        let reg = registry();
        let sprout = reg.ungrouped[1].id;
        let (mut v, _rt) = rail(reg);
        for (id, want) in [
            ("colour-lane3", Act::Colour(Some("lane3"))),
            ("colour-untracked", Act::Colour(Some("untracked"))),
            ("colour-none", Act::Colour(None)),
            ("glyph-fox", Act::Glyph(Some("fox"))),
            ("glyph-hedgehog", Act::Glyph(Some("hedgehog"))),
            ("glyph-none", Act::Glyph(None)),
        ] {
            open_on(&mut v, Target::Project(sprout));
            let mut ui = big(&v);
            ui.click(iced::widget::Id::from(id)).unwrap();
            let got: Vec<Msg> = ui.into_messages().collect();
            assert!(
                got.iter().any(|m| matches!(
                    m,
                    Msg::Model(model::Msg::Menu(crate::widgets::menu::Msg::Act(a))) if *a == want
                )),
                "{id}: {got:?}"
            );
        }
        open_on(&mut v, Target::Project(sprout));
        let mut ui = big(&v);
        for name in theme::PROJECT_COLOURS {
            assert!(
                ui.find(iced::widget::Id::from(format!("colour-{name}")))
                    .is_ok(),
                "{name}"
            );
        }
        for name in avatar::NAMES {
            assert!(
                ui.find(iced::widget::Id::from(format!("glyph-{name}")))
                    .is_ok(),
                "{name}"
            );
        }
    }

    #[test]
    fn the_name_field_and_the_new_group_field_send_what_is_typed() {
        let reg = registry();
        let sprout = reg.ungrouped[1].id;
        let (mut v, _rt) = rail(reg);
        open_on(&mut v, Target::Project(sprout));
        let mut ui = big(&v);
        ui.click("sprout").unwrap();
        ui.typewrite("X");
        ui.tap_key(iced::keyboard::key::Named::Enter);
        let got: Vec<Msg> = ui.into_messages().collect();
        assert!(got.iter().any(|m| matches!(
            m,
            Msg::Model(model::Msg::Menu(crate::widgets::menu::Msg::Act(Act::Edit(Field::Name, t)))) if t.ends_with('X')
        )), "{got:?}");
        assert!(got.iter().any(|m| matches!(
            m,
            Msg::Model(model::Msg::Menu(crate::widgets::menu::Msg::Act(
                Act::Submit(Field::Name)
            )))
        )));
        let items = v.model.menu_items();
        let ix = items
            .iter()
            .position(|i| matches!(i, crate::widgets::menu::Item::Sub { label, .. } if label == "Move to group"))
            .unwrap();
        let _ = v.update(model::Msg::Menu(crate::widgets::menu::Msg::Open(vec![ix])).into());
        let mut ui = big(&v);
        ui.click("New group…").unwrap();
        ui.typewrite("P");
        let got: Vec<Msg> = ui.into_messages().collect();
        assert!(
            got.iter().any(|m| matches!(
                m,
                Msg::Model(model::Msg::Menu(crate::widgets::menu::Msg::Act(Act::Edit(
                    Field::NewGroup,
                    _
                ))))
            )),
            "{got:?}"
        );
    }

    #[test]
    fn a_group_menu_has_its_own_rows() {
        let (mut v, _rt) = rail(registry());
        open_on(&mut v, Target::Group("Wombat".into()));
        let mut ui = big(&v);
        for label in ["Wombat", "Collapse all", "Expand all", "Delete group"] {
            assert!(ui.find(label).is_ok(), "{label}");
        }
        assert!(ui.find("Pin project").is_err());
        let m = msgs(&v, "Delete group");
        assert!(matches!(
            m.as_slice(),
            [model::Msg::Menu(crate::widgets::menu::Msg::Act(
                Act::DeleteGroup
            ))]
        ));
    }

    #[test]
    fn the_delete_question_names_the_path_and_says_the_directory_is_not_touched() {
        let reg = registry();
        let sprout = reg.ungrouped[1].id;
        let (mut v, _rt) = rail(reg);
        let _ = v.update(model::Msg::Proceed(sprout, model::Intent::Delete).into());
        assert!(v.takes_keys());
        let mut ui = big(&v);
        for text in [
            "Delete sprout?",
            "/src/sprout",
            "The project leaves Monochrome with its settings. The directory is not touched.",
        ] {
            assert!(ui.find(text).is_ok(), "{text}");
        }
        assert!(ui.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
        let m = msgs(&v, "Cancel");
        assert!(matches!(m.as_slice(), [model::Msg::DeleteAnswer(false)]));
        let m = msgs(&v, "Delete");
        assert!(matches!(m.as_slice(), [model::Msg::DeleteAnswer(true)]));
    }

    #[test]
    fn the_delete_question_offers_to_delete_the_sessions_and_says_so_in_the_write() {
        let reg = registry();
        let sprout = reg.ungrouped[1].id;
        let (mut v, _rt) = rail(reg);
        let _ = v.update(model::Msg::Proceed(sprout, model::Intent::Delete).into());
        let m = msgs(&v, DELETE_SESSIONS);
        assert!(
            matches!(m.as_slice(), [model::Msg::DeleteSessions(true)]),
            "{m:?}"
        );
        let _ = v.update(model::Msg::DeleteSessions(true).into());
        let fx = v.model.update(model::Msg::DeleteAnswer(true));
        let purged = fx.iter().any(|e| {
            matches!(e, model::Effect::Write(model::Write::Shelf(_, model::ShelfEdit::LeaveWithSessions(id, _))) if *id == sprout)
        });
        assert!(purged, "{fx:?}");
        let _ = v.update(model::Msg::Proceed(sprout, model::Intent::Delete).into());
        let fx = v.model.update(model::Msg::DeleteAnswer(true));
        let kept = fx.iter().any(|e| {
            matches!(
                e,
                model::Effect::Write(model::Write::Shelf(_, model::ShelfEdit::Leave(..)))
            )
        });
        assert!(kept, "the box starts unticked on each question: {fx:?}");
    }

    fn cut_label(ui: &mut iced_test::Simulator<'_, Msg>, name: &str, suffix: &str) -> bool {
        (1..name.chars().count()).any(|n| {
            let prefix: String = name.chars().take(n).collect();
            ui.find(format!("{prefix}…{suffix}").as_str()).is_ok()
        })
    }

    #[test]
    fn a_name_is_cut_before_its_suffix_and_never_when_it_fits() {
        let eight = |s: &str| f32::from(u16::try_from(s.chars().count()).unwrap()) * 8.0;
        assert_eq!(cut_name("trowel", " (2)", 200.0, &eight), "trowel (2)");
        assert_eq!(
            cut_name("trowel-proxies", " (12)", 100.0, &eight),
            "trowel… (12)"
        );
        assert_eq!(cut_name("trowel", "", 16.0, &eight), "t…");
        assert_eq!(cut_name("trowel", " (2)", 0.0, &eight), "… (2)", "no room");
        assert!((line_room(180.0) - 156.0).abs() < f32::EPSILON);
        assert!(line_room(0.0).abs() < f32::EPSILON, "never negative");
    }

    #[test]
    fn long_names_are_cut_at_the_minimum_rail_width_and_keep_the_star_and_the_badge() {
        let long = "an-exceptionally-long-project-name-for-the-rail";
        let mut reg = registry();
        reg.groups[1].0 = long.into();
        reg.ungrouped[0].name = "pinned-and-".to_owned() + long;
        reg.ungrouped[1].name = long.into();
        reg.ungrouped[0].meta = RepoMeta {
            pinned: true,
            muted_until: Some("forever".into()),
            ..RepoMeta::default()
        };
        let id = reg.ungrouped[0].id;
        let (v, _rt) = rail(reg);
        for size in [13.0, 16.0] {
            let l = Look {
                ui: size,
                mono: size + 1.0,
                ..Look::DEFAULT
            };
            let pane = crate::layout::RAIL_MIN;
            let mut ui = iced_test::Simulator::with_size(
                crate::testing::settings(),
                iced::Size::new(pane, 800.0),
                v.view(l, pane, |i| (i == id).then_some(Counter::lines((12, 3)))),
            );
            assert!(ui.find(long).is_err(), "{size}: the row is not drawn whole");
            assert!(
                cut_label(&mut ui, long, ""),
                "{size}: row cut with an ellipsis"
            );
            assert!(
                cut_label(&mut ui, long, " (2)") || ui.find("… (2)").is_ok(),
                "{size}: group header cut"
            );
            assert!(ui.find("…").is_ok(), "{size}: nothing left for the name");
            let (star, muted) = (
                crate::testing::ph(Ui::Star),
                crate::testing::ph(Ui::BellSlash),
            );
            for kept in [star.as_str(), muted.as_str(), "+12", "-3"] {
                assert!(ui.find(kept).is_ok(), "{size}: {kept:?} keeps its room");
            }
            assert!(ui.snapshot(&l.iced_theme()).is_ok());
        }
        let mut ui = simulator(v.view(Look::DEFAULT, 900.0, |_| None));
        assert!(ui.find(long).is_ok());
    }

    #[test]
    fn marks_and_icons_are_drawn_for_pinned_muted_and_coloured_rows() {
        let mut reg = registry();
        reg.ungrouped[0].meta = RepoMeta {
            pinned: true,
            muted_until: Some("forever".into()),
            colour: Some("lane2".into()),
            glyph: Some("cat".into()),
            logo_path: Some("/img/gone.png".into()),
            ..RepoMeta::default()
        };
        let ansible = reg.ungrouped[0].id;
        let (mut v, _rt) = rail(reg);
        let _ = v.update(
            model::Msg::LogoRead {
                id: ansible,
                path: "/img/gone.png".into(),
                result: Err("no such file".into()),
            }
            .into(),
        );
        let mut ui = simulator(v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |_| None));
        assert!(
            ui.find(crate::testing::ph(Ui::Star).as_str()).is_ok()
                && ui.find(crate::testing::ph(Ui::BellSlash).as_str()).is_ok()
        );
        assert!(ui.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
        drop(ui);
        let _ = v.update(model::Msg::Hover(Target::Project(ansible), true).into());
        assert!(
            simulator(v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |_| None))
                .find(crate::testing::ph(Ui::DotsThree).as_str())
                .is_ok()
        );
        let _ = Img::<()>::Loading;
    }

    #[test]
    fn effects_read_images_write_the_registry_and_pick_files_in_the_pool() {
        use iced::futures::executor::block_on;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_time()
            .build()
            .unwrap();
        let pool = Pool::new(rt.handle().clone());
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("m.db");
        let settings = mono_core::settings::Settings::open_at(&db).unwrap();
        let id = mono_core::settings::RepositorySettings::register(
            &settings,
            std::path::Path::new("/src/acme"),
            "acme",
        )
        .unwrap()
        .id;
        let png = images::tests::solid(tmp.path(), "l.png", 40, 40, [1, 2, 3, 255]);
        let pickers: (Picker, Picker) = (|| None, || Some(PathBuf::from("/picked.png")));
        let go = |e: Effect| {
            block_on(run(
                pool.clone(),
                Some(db.clone()),
                pickers,
                None,
                LocalZone::utc(),
                e,
            ))
        };
        let msg = go(Effect::PickImage {
            id,
            image: model::Image::Logo,
        });
        assert!(matches!(
            msg,
            Msg::Model(model::Msg::ImagePicked { path: Some(p), .. }) if p == std::path::Path::new("/picked.png")
        ));
        let msg = go(Effect::LoadLogo {
            id,
            path: png.clone(),
        });
        assert!(
            matches!(
                &msg,
                Msg::Model(model::Msg::LogoRead { result: Ok(l), path, .. })
                    if l.small.size() == (16, 16) && *path == png
            ),
            "{msg:?}"
        );
        let msg = go(Effect::LoadBackground {
            id,
            path: tmp.path().join("none.png"),
        });
        assert!(matches!(
            msg,
            Msg::Model(model::Msg::BackgroundRead { result: Err(_), .. })
        ));
        let msg = go(Effect::LoadBackground { id, path: png });
        assert!(matches!(
            msg,
            Msg::Model(model::Msg::BackgroundRead { result: Ok(_), .. })
        ));
        let slept = block_on(rt.spawn(run(
            pool.clone(),
            None,
            pickers,
            None,
            LocalZone::utc(),
            Effect::Wake { after: 0 },
        )))
        .unwrap();
        assert!(matches!(slept, Msg::Model(model::Msg::Reload)));
        let msg = go(Effect::ReadEditors { job: 4 });
        assert!(matches!(
            msg,
            Msg::Model(model::Msg::Editors { job: 4, result: Ok(e) }) if e.is_empty()
        ));
        let msg = run(
            pool.clone(),
            None,
            pickers,
            None,
            LocalZone::utc(),
            Effect::ReadEditors { job: 5 },
        );
        assert!(matches!(
            block_on(msg),
            Msg::Model(model::Msg::Editors {
                job: 5,
                result: Err(_)
            })
        ));
        let msg = go(Effect::Write(Write::Meta(id, Meta::Pinned(true))));
        assert!(matches!(
            msg,
            Msg::Model(model::Msg::Done {
                result: Ok(()),
                reload: true
            })
        ));
        let msg = go(Effect::Write(Write::Mute(id, MuteFor::Off)));
        assert!(matches!(
            msg,
            Msg::Model(model::Msg::Done { result: Ok(()), .. })
        ));
        let msg = go(Effect::Write(Write::Shelf(
            String::new(),
            ShelfEdit::Collapsed(vec!["G".into()], true),
        )));
        assert!(matches!(
            msg,
            Msg::Model(model::Msg::Done {
                result: Ok(()),
                reload: false
            })
        ));
        let msg = go(Effect::Write(Write::Rename(id, " ".into())));
        assert!(matches!(
            msg,
            Msg::Model(model::Msg::Done { result: Err(_), .. })
        ));
        assert!(matches!(go(Effect::Stop(id)), Msg::Stop(i) if i == id));
        assert!(matches!(
            go(Effect::Guard(id, model::Intent::Delete)),
            Msg::Guard(i, model::Intent::Delete) if i == id
        ));
        assert!(matches!(go(Effect::Notifications(id)), Msg::Notifications(i) if i == id));
    }

    #[test]
    fn the_shell_messages_and_the_image_picker_are_the_apps_to_handle() {
        let (v, _rt) = rail(registry());
        let id = RepoId::new();
        let mut v = v.with_image_picker(|| None);
        for m in [
            Msg::Stop(id),
            Msg::Guard(id, model::Intent::Archive),
            Msg::Notifications(id),
        ] {
            let _ = v.update(m);
        }
        let _ = v.effect(Effect::Stop(id));
    }

    #[test]
    fn deleting_a_group_asks_and_says_its_projects_stay() {
        let (mut v, _rt) = rail(registry());
        open_on(&mut v, Target::Group("Wombat".into()));
        let m = msgs(&v, "Delete group");
        for x in m {
            let _ = v.update(x.into());
        }
        assert!(v.takes_keys());
        {
            let mut ui = big(&v);
            for text in [
                "Delete group Wombat?",
                "Its projects move to ungrouped; none is removed.",
            ] {
                assert!(ui.find(text).is_ok(), "{text}");
            }
        }
        let m = msgs(&v, "Cancel");
        assert!(matches!(
            m.as_slice(),
            [model::Msg::DeleteGroupAnswer(false)]
        ));
        let m = msgs(&v, "Delete");
        assert!(matches!(
            m.as_slice(),
            [model::Msg::DeleteGroupAnswer(true)]
        ));
    }

    #[test]
    fn the_cell_the_keyboard_is_on_is_drawn_in_the_swatch_row() {
        let reg = registry();
        let sprout = reg.ungrouped[1].id;
        let (mut v, _rt) = rail(reg);
        open_on(&mut v, Target::Project(sprout));
        for k in [
            crate::widgets::menu::Key::Down,
            crate::widgets::menu::Key::Down,
        ] {
            let _ = v.update(model::Msg::MenuKey(k).into());
        }
        let mut ui = big(&v);
        assert!(ui.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
        assert!(ui.find(iced::widget::Id::from("colour-lane0")).is_ok());
    }

    #[test]
    fn a_right_press_in_a_scrolled_rail_opens_the_menu_at_the_pointer() {
        let reg = model::Registry {
            ungrouped: (0..60)
                .map(|i| model::tests::project(&format!("p{i:02}")))
                .collect(),
            ..model::Registry::default()
        };
        let (v, _rt) = rail(reg);
        let mut ui = iced_test::Simulator::with_size(
            crate::testing::settings(),
            iced::Size::new(180.0, 800.0),
            v.view(Look::DEFAULT, crate::layout::PROJECTS_W, |_| None),
        );
        let at = Point::new(60.0, 600.0);
        ui.point_at(at);
        ui.simulate([iced::Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -500.0 },
        })]);
        ui.simulate([
            iced::Event::Mouse(mouse::Event::CursorMoved { position: at }),
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
        ]);
        let got: Vec<Msg> = ui.into_messages().collect();
        assert!(
            got.iter().any(|m| matches!(
                m,
                Msg::Model(model::Msg::OpenMenu { at: p, .. }) if *p == (at.x, at.y)
            )),
            "{got:?}"
        );
    }
}
