use std::path::PathBuf;
use std::sync::Arc;

use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{checkbox, column, container, row, text_editor};
use iced::{Element, Length, Task};
use mono_core::domain::{Mono, MonoId, RepoId};
use mono_core::settings::Settings;

use super::jobs::{self, Catalog};
use crate::kit;
use crate::kit::row::RowState;
use crate::theme::{self, Look, color};
use crate::views::repo::jobs::Pool;
use crate::widgets::virtual_list::{Port, VirtualList, px};

const LIST: &str = "settings-monos";
const PROJECTS: &str = "settings-mono-projects";
const FILES: &str = "settings-mono-files";
const LIST_ROWS: usize = 5;
const FILE_ROWS: usize = 8;
const LABEL_EM: f32 = 9.0;
const SOUL_ROWS: f32 = 10.0;
pub(crate) const NOT_SET: &str = "not set";
const NOT_OPEN: &str = "the settings database is not open";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    General,
    Soul,
    Memory,
}

impl Page {
    pub(crate) const ALL: [Page; 3] = [Page::General, Page::Soul, Page::Memory];

    pub(crate) fn title(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Soul => "Soul",
            Page::Memory => "Memory",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Opened,
    Loaded(u64, Result<Catalog, String>),
    Select(MonoId),
    Show(Page),
    NewName(String),
    Create,
    Created(Result<MonoId, String>),
    Name(String),
    Model(String),
    Effort(String),
    Profile(Option<String>),
    Project(RepoId, bool),
    MemoryDir(String),
    Soul(text_editor::Action),
    Save,
    Archive(bool),
    Saved(Result<(), String>),
    Files(PathBuf, Result<Vec<String>, String>),
    ListScrolled(Port),
    ProjectsScrolled(Port),
    FilesScrolled(Port),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    Load(u64),
    Create(String),
    Save(Mono),
    Files(PathBuf),
    Changed,
}

struct Draft {
    saved: Mono,
    name: String,
    model: String,
    effort: String,
    profile: Option<String>,
    projects: Vec<RepoId>,
    memory_dir: String,
    soul: text_editor::Content,
}

impl Draft {
    fn of(m: &Mono) -> Self {
        Self {
            saved: m.clone(),
            name: m.name.clone(),
            model: m.model.clone().unwrap_or_default(),
            effort: m.effort.clone().unwrap_or_default(),
            profile: m.profile.clone(),
            projects: m.projects.clone(),
            memory_dir: m
                .memory_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            soul: text_editor::Content::with_text(&m.soul),
        }
    }

    fn edited(&self) -> Result<Mono, String> {
        let word = |t: &str| Some(t.trim().to_owned()).filter(|t| !t.is_empty());
        let dir = word(&self.memory_dir).map(PathBuf::from);
        if dir.as_ref().is_some_and(|d| !d.is_absolute()) {
            return Err("the memory directory must be an absolute path".into());
        }
        let soul = self.soul.text();
        Ok(Mono {
            name: jobs::valid_name(&self.name)?,
            model: word(&self.model),
            effort: word(&self.effort),
            profile: self.profile.clone(),
            projects: self.projects.clone(),
            memory_dir: dir,
            soul: soul.trim_end().to_owned(),
            ..self.saved.clone()
        })
    }

    fn dirty(&self) -> bool {
        self.edited().map_or(true, |m| m != self.saved)
    }
}

pub(crate) struct Editor {
    seq: u64,
    catalog: Option<Catalog>,
    selected: Option<MonoId>,
    page: Page,
    draft: Option<Draft>,
    new_name: String,
    files: Option<(PathBuf, Result<Vec<String>, String>)>,
    notice: Option<String>,
    list: VirtualList,
    projects: VirtualList,
    file_list: VirtualList,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            seq: 0,
            catalog: None,
            selected: None,
            page: Page::General,
            draft: None,
            new_name: String::new(),
            files: None,
            notice: None,
            list: VirtualList::rows(LIST),
            projects: VirtualList::rows(PROJECTS),
            file_list: VirtualList::rows(FILES),
        }
    }
}

impl Editor {
    pub(crate) fn follow(&mut self, look: Look) {
        self.list.follow(look);
        self.projects.follow(look);
        self.file_list.follow(look);
    }

    #[cfg(test)]
    pub(crate) fn selected(&self) -> Option<MonoId> {
        self.selected
    }

    #[cfg(test)]
    pub(crate) fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    fn mono(&self, id: MonoId) -> Option<&Mono> {
        self.catalog.as_ref()?.monos.iter().find(|m| m.id == id)
    }

    fn pick(&mut self, id: Option<MonoId>) -> Vec<Effect> {
        self.selected = id;
        self.draft = id.and_then(|id| self.mono(id)).map(Draft::of);
        self.files = None;
        self.read_files()
    }

    fn read_files(&self) -> Vec<Effect> {
        let dir = self.draft.as_ref().and_then(|d| d.saved.memory_dir.clone());
        dir.map(Effect::Files).into_iter().collect()
    }

    fn load(&mut self) -> Vec<Effect> {
        self.seq += 1;
        vec![Effect::Load(self.seq)]
    }

    fn with_draft(&mut self, f: impl FnOnce(&mut Draft)) -> Vec<Effect> {
        if let Some(d) = &mut self.draft {
            f(d);
        }
        Vec::new()
    }

    fn write(&mut self, m: Result<Mono, String>) -> Vec<Effect> {
        match m {
            Ok(m) => vec![Effect::Save(m)],
            Err(why) => {
                self.notice = Some(why);
                Vec::new()
            }
        }
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Opened => self.load(),
            Msg::Loaded(seq, _) if seq != self.seq => Vec::new(),
            Msg::Loaded(_, Ok(c)) => {
                let keep = self
                    .selected
                    .filter(|id| c.monos.iter().any(|m| m.id == *id));
                let active = c.monos.iter().find(|m| !m.archived);
                let first = active.or(c.monos.first()).map(|m| m.id);
                self.catalog = Some(c);
                let id = keep.or(first);
                let clean = self.draft.as_ref().is_none_or(|d| !d.dirty());
                if id != self.selected || clean {
                    self.pick(id)
                } else {
                    Vec::new()
                }
            }
            Msg::Select(id) => {
                self.notice = None;
                self.pick(Some(id))
            }
            Msg::Show(p) => {
                self.page = p;
                Vec::new()
            }
            Msg::NewName(t) => {
                self.new_name = t;
                Vec::new()
            }
            Msg::Create => match jobs::valid_name(&self.new_name) {
                Ok(n) => vec![Effect::Create(n)],
                Err(why) => {
                    self.notice = Some(why);
                    Vec::new()
                }
            },
            Msg::Created(Ok(id)) => {
                self.notice = None;
                self.new_name.clear();
                self.selected = Some(id);
                self.draft = None;
                let mut fx = self.load();
                fx.push(Effect::Changed);
                fx
            }
            Msg::Loaded(_, Err(why)) | Msg::Created(Err(why)) | Msg::Saved(Err(why)) => {
                self.notice = Some(why);
                Vec::new()
            }
            Msg::Name(t) => self.with_draft(|d| d.name = t),
            Msg::Model(t) => self.with_draft(|d| d.model = t),
            Msg::Effort(t) => self.with_draft(|d| d.effort = t),
            Msg::Profile(p) => self.with_draft(|d| d.profile = p),
            Msg::MemoryDir(t) => self.with_draft(|d| d.memory_dir = t),
            Msg::Soul(a) => self.with_draft(|d| d.soul.perform(a)),
            Msg::Project(id, on) => self.with_draft(|d| {
                d.projects.retain(|p| *p != id);
                if on {
                    d.projects.push(id);
                }
            }),
            Msg::Save => {
                self.notice = None;
                let m = self.draft.as_ref().map(Draft::edited);
                m.map(|m| self.write(m)).unwrap_or_default()
            }
            Msg::Archive(on) => {
                self.notice = None;
                let m = self.draft.as_ref().map(|d| Mono {
                    archived: on,
                    ..d.saved.clone()
                });
                m.map(|m| self.write(Ok(m))).unwrap_or_default()
            }
            Msg::Saved(Ok(())) => {
                self.draft = None;
                let mut fx = self.load();
                fx.push(Effect::Changed);
                fx
            }
            Msg::Files(dir, r) => {
                let now = self
                    .draft
                    .as_ref()
                    .and_then(|d| d.saved.memory_dir.as_ref());
                if now == Some(&dir) {
                    self.files = Some((dir, r));
                }
                Vec::new()
            }
            Msg::ListScrolled(p) => {
                self.list.scrolled(p);
                Vec::new()
            }
            Msg::ProjectsScrolled(p) => {
                self.projects.scrolled(p);
                Vec::new()
            }
            Msg::FilesScrolled(p) => {
                self.file_list.scrolled(p);
                Vec::new()
            }
        }
    }

    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        let create = row![
            kit::input::field(l, "New mono name", &self.new_name, Msg::NewName)
                .on_submit(Msg::Create)
                .width(Length::Fill),
            kit::button::secondary(l, "Create", Some(Msg::Create)),
        ]
        .spacing(theme::MAX_PAD)
        .align_y(Vertical::Center);
        let mut col = column![create].spacing(ROW_GAP);
        if let Some(n) = &self.notice {
            col = col.push(meta(l, n.clone(), theme::REMOVED));
        }
        let Some(c) = &self.catalog else {
            return col.push(muted(l, "Reading monos…")).into();
        };
        if c.monos.is_empty() {
            return col.push(muted(l, "No monos yet.")).into();
        }
        let rows = self.list.view(
            c.monos.len(),
            |ix| self.row(l, &c.monos[ix]),
            Msg::ListScrolled,
        );
        let h = px(c.monos.len().min(LIST_ROWS), self.list.row_height());
        col = col.push(container(rows).height(h));
        if let Some(d) = &self.draft {
            col = col.push(kit::line::hline(l)).push(self.pages(l, c, d));
        }
        col.into()
    }

    fn row<'a>(&self, l: Look, m: &'a Mono) -> Element<'a, Msg> {
        let on = self.selected == Some(m.id);
        let t = kit::row::tones(on, true);
        let mut line = row![
            l.text(super::glyph(&m.name)).color(t.icon),
            l.text(m.name.as_str())
                .color(t.label)
                .wrapping(Wrapping::None),
        ]
        .spacing(kit::row::GAP)
        .align_y(Vertical::Center);
        if m.archived {
            line = line.push(meta(l, "archived", theme::TEXT_FAINT));
        }
        kit::row::list_button(
            l,
            line,
            RowState::of(on, false, false),
            Some(Msg::Select(m.id)),
        )
    }

    fn pages<'a>(&'a self, l: Look, c: &'a Catalog, d: &'a Draft) -> Element<'a, Msg> {
        let tabs = Page::ALL.map(|p| (p.title().to_owned(), p == self.page, Msg::Show(p)));
        let body = match self.page {
            Page::General => self.general(l, c, d),
            Page::Soul => soul(l, d),
            Page::Memory => self.memory(l, d),
        };
        let archive = if d.saved.archived {
            kit::button::secondary(l, "Restore", Some(Msg::Archive(false)))
        } else {
            kit::button::ghost(l, "Archive", Some(Msg::Archive(true)))
        };
        let save = kit::button::primary(l, "Save", d.dirty().then_some(Msg::Save));
        let buttons = row![save, archive].spacing(theme::MAX_PAD);
        column![kit::tabs::pill_tabs(l, tabs), body, buttons]
            .spacing(theme::MAX_PAD)
            .into()
    }

    fn general<'a>(&'a self, l: Look, c: &'a Catalog, d: &'a Draft) -> Element<'a, Msg> {
        let picked = d
            .profile
            .as_deref()
            .or(c.profiles.first().map(String::as_str));
        let stored = c.profiles.iter().map(|p| {
            let on = picked == Some(p.as_str());
            (p.clone(), on, Msg::Profile(Some(p.clone())))
        });
        let gone = d
            .profile
            .as_ref()
            .filter(|p| !c.profiles.contains(p))
            .map(|g| {
                (
                    format!("{g} (removed)"),
                    true,
                    Msg::Profile(Some(g.clone())),
                )
            });
        let field = |hint: &str, v: &str, f: fn(String) -> Msg| {
            kit::input::field(l, hint, v, f).on_submit(Msg::Save)
        };
        column![
            line(l, "Name", field("name", &d.name, Msg::Name)),
            line(
                l,
                "Profile",
                kit::tabs::pill_wrap(l, stored.chain(gone).map(|(t, on, m)| (t, on, Some(m))))
            ),
            line(l, "Model", field(NOT_SET, &d.model, Msg::Model)),
            line(l, "Effort", field(NOT_SET, &d.effort, Msg::Effort)),
            meta(
                l,
                "Not set: the project's value applies.",
                theme::TEXT_FAINT
            ),
            l.text("Projects").color(color(theme::TEXT)),
            self.project_list(l, c, d),
        ]
        .spacing(ROW_GAP)
        .into()
    }

    fn project_list<'a>(&'a self, l: Look, c: &'a Catalog, d: &'a Draft) -> Element<'a, Msg> {
        if c.repos.is_empty() {
            return muted(l, "No projects registered.").into();
        }
        let item = |ix: usize| -> Element<'a, Msg> {
            let (id, name) = (c.repos[ix].0, c.repos[ix].1.as_str());
            checkbox(d.projects.contains(&id))
                .label(name)
                .text_size(l.ui)
                .font(theme::ui_font())
                .style(move |_, status| kit::input::check_style(l, status))
                .on_toggle(move |on| Msg::Project(id, on))
                .into()
        };
        let body = self
            .projects
            .view(c.repos.len(), item, Msg::ProjectsScrolled);
        let h = px(c.repos.len().min(LIST_ROWS), self.projects.row_height());
        container(body).height(h).into()
    }

    fn memory<'a>(&'a self, l: Look, d: &'a Draft) -> Element<'a, Msg> {
        let dir = kit::input::field(l, "absolute path", &d.memory_dir, Msg::MemoryDir)
            .on_submit(Msg::Save);
        let files: Element<'a, Msg> = match &self.files {
            _ if d.saved.memory_dir.is_none() => muted(l, "No memory directory chosen.").into(),
            None => muted(l, "Reading files…").into(),
            Some((_, Err(why))) => meta(l, why.clone(), theme::REMOVED).into(),
            Some((_, Ok(names))) if names.is_empty() => muted(l, "No files yet.").into(),
            Some((_, Ok(names))) => {
                let item = |ix: usize| -> Element<'a, Msg> {
                    l.text(names[ix].as_str())
                        .font(theme::mono_font())
                        .size(l.mono)
                        .wrapping(Wrapping::None)
                        .height(self.file_list.row_height())
                        .into()
                };
                let body = self.file_list.view(names.len(), item, Msg::FilesScrolled);
                let h = px(names.len().min(FILE_ROWS), self.file_list.row_height());
                container(body).height(h).into()
            }
        };
        column![line(l, "Directory", dir), files]
            .spacing(ROW_GAP)
            .into()
    }
}

pub(crate) fn run<M: Send + 'static>(
    pool: &Pool,
    open: Option<Arc<Settings>>,
    e: Effect,
    wrap: fn(Msg) -> M,
    changed: M,
) -> Task<M> {
    fn lost<T>() -> Result<T, String> {
        Err("the monos job stopped".to_owned())
    }
    if let Effect::Changed = e {
        return Task::done(changed);
    }
    if let Effect::Files(dir) = e {
        let again = dir.clone();
        return pool.task(
            move || mono_agents::context::mono::memory_files(&dir),
            move |r| wrap(Msg::Files(again, r.unwrap_or_else(lost))),
        );
    }
    let Some(s) = open else {
        let shut = NOT_OPEN.to_owned();
        let msg = match e {
            Effect::Load(seq) => Msg::Loaded(seq, Err(shut)),
            Effect::Create(_) => Msg::Created(Err(shut)),
            _ => Msg::Saved(Err(shut)),
        };
        return Task::done(wrap(msg));
    };
    match e {
        Effect::Load(seq) => pool.task(
            move || jobs::catalog(&s),
            move |r| wrap(Msg::Loaded(seq, r.unwrap_or_else(lost))),
        ),
        Effect::Create(name) => pool.task(
            move || jobs::create(&s, &name, time::OffsetDateTime::now_utc()),
            move |r| wrap(Msg::Created(r.unwrap_or_else(lost))),
        ),
        Effect::Save(m) => pool.task(
            move || jobs::save(&s, &m),
            move |r| wrap(Msg::Saved(r.unwrap_or_else(lost))),
        ),
        Effect::Files(_) | Effect::Changed => Task::none(),
    }
}

fn soul(l: Look, d: &Draft) -> Element<'_, Msg> {
    let area = text_editor(&d.soul)
        .placeholder("Who it is, how it works, what it never does")
        .size(l.ui)
        .font(theme::ui_font())
        .height(l.row_h() * SOUL_ROWS)
        .wrapping(Wrapping::WordOrGlyph)
        .style(move |_, status| kit::input::boxed_style(l, status))
        .on_action(Msg::Soul);
    column![
        meta(
            l,
            "Opens every session this mono starts.",
            theme::TEXT_MUTED
        ),
        area,
    ]
    .spacing(ROW_GAP)
    .into()
}

const ROW_GAP: f32 = 4.0;

fn line<'a>(l: Look, label: &'a str, control: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    row![
        l.text(label)
            .color(color(theme::TEXT))
            .width((l.ui * LABEL_EM).round())
            .wrapping(Wrapping::None),
        container(control).width(Length::Fill),
    ]
    .spacing(theme::MAX_PAD)
    .align_y(Vertical::Center)
    .into()
}

fn muted(l: Look, t: &str) -> iced::widget::Text<'_> {
    l.text(t).color(color(theme::TEXT_MUTED))
}

fn meta<'a>(l: Look, t: impl Into<String>, tone: u32) -> iced::widget::Text<'a> {
    l.text(t.into()).size(l.meta()).color(color(tone))
}

#[cfg(test)]
mod tests;
