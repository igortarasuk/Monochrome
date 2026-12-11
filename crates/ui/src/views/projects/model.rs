use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use mono_core::domain::{RepoId, RepoMeta};
use mono_core::settings::{GroupMeta, Shelf};
use mono_core::store::repos::Meta;

use super::images::Logo;
use super::menu::{
    Act, COLOURS_H, FIELD_H, Field, GLYPHS_H, HEADER_H, Items, Menu, MuteFor, Slot, Target,
};
use crate::glyphs;
use crate::kit::avatar::{self, Animal, Face};
use crate::theme;
use crate::widgets::menu::{self as widget, Item, Nav};
use crate::widgets::pixmap::Pixmap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Project {
    pub id: RepoId,
    pub name: String,
    pub path: PathBuf,
    pub meta: RepoMeta,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Registry {
    pub groups: Vec<(String, Vec<Project>)>,
    pub ungrouped: Vec<Project>,
    pub group_meta: BTreeMap<String, GroupMeta>,
}

impl Registry {
    pub(crate) fn all(&self) -> impl Iterator<Item = &Project> {
        self.groups
            .iter()
            .flat_map(|(_, ps)| ps.iter())
            .chain(&self.ungrouped)
    }

    pub(crate) fn get(&self, id: RepoId) -> Option<&Project> {
        self.all().find(|p| p.id == id)
    }

    fn group_of(&self, id: RepoId) -> &str {
        self.groups
            .iter()
            .find(|(_, ps)| ps.iter().any(|p| p.id == id))
            .map_or("", |(name, _)| name)
    }

    pub(crate) fn shelved(projects: &[Project], holds: &Shelf) -> Registry {
        let mut held: Vec<(&String, &Project)> = projects
            .iter()
            .filter_map(|p| Some((holds.members.get(&p.id)?, p)))
            .collect();
        held.sort_by(|a, b| a.1.name.cmp(&b.1.name));
        let mut out = Registry {
            group_meta: holds.groups.clone(),
            ..Registry::default()
        };
        for (group, p) in held {
            if group.is_empty() {
                out.ungrouped.push(p.clone());
            } else if let Some((_, members)) = out.groups.iter_mut().find(|(g, _)| g == group) {
                members.push(p.clone());
            } else {
                out.groups.push((group.clone(), vec![p.clone()]));
            }
        }
        out.groups.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Loaded {
    pub projects: Vec<Project>,
    pub shelves: BTreeMap<String, Shelf>,
    pub profiles: Vec<String>,
    pub registered: Vec<RepoId>,
    pub errors: Vec<String>,
    pub editors: Vec<String>,
    pub now: i64,
}

#[cfg(test)]
impl Loaded {
    #[allow(clippy::needless_pass_by_value, reason = "tests hand a registry over")]
    pub(crate) fn of(reg: Registry) -> Self {
        let mut shelf = Shelf {
            groups: reg.group_meta.clone(),
            ..Shelf::default()
        };
        for (group, members) in &reg.groups {
            for p in members {
                shelf.members.insert(p.id, group.clone());
            }
        }
        for p in &reg.ungrouped {
            shelf.members.insert(p.id, String::new());
        }
        Self {
            projects: reg.all().cloned().collect(),
            shelves: BTreeMap::from([(String::new(), shelf)]),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectRow {
    pub id: RepoId,
    pub name: String,
    pub indent: bool,
    pub colour: Option<String>,
    pub pinned: bool,
    pub muted: bool,
    pub archived: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    Group {
        name: String,
        count: usize,
        folded: bool,
        colour: Option<String>,
    },
    Heading,
    Project(ProjectRow),
    Archived {
        count: usize,
        open: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Intent {
    Archive,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Image {
    Logo,
    Background,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Img<T> {
    Loading,
    Ready(T),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Write {
    Meta(RepoId, Meta),
    Rename(RepoId, String),
    Mute(RepoId, MuteFor),
    OpenFolder(PathBuf),
    OpenEditor { path: PathBuf, command: String },
    Shelf(String, ShelfEdit),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ShelfEdit {
    Group(RepoId, String),
    Colour(String, Option<String>),
    Glyph(String, Option<String>),
    Collapsed(Vec<String>, bool),
    Rename(String, String),
    Delete(String),
    Member(RepoId, bool),
    Leave(RepoId, Vec<String>),
    LeaveWithSessions(RepoId, Vec<String>),
}

impl Write {
    pub(crate) fn reloads(&self) -> bool {
        !matches!(
            self,
            Write::OpenFolder(_)
                | Write::OpenEditor { .. }
                | Write::Shelf(_, ShelfEdit::Collapsed(..))
        )
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    ToggleGroup(String),
    ToggleArchived,
    Select(RepoId),
    Loaded {
        job: u64,
        result: Result<Loaded, String>,
    },
    Add,
    Picked(Option<PathBuf>),
    Added(Result<RepoId, String>),
    Reload,
    Hover(Target, bool),
    OpenMenu {
        target: Target,
        at: (f32, f32),
    },
    Menu(widget::Msg<Act>),
    MenuKey(widget::Key),
    Escape,
    ImagePicked {
        id: RepoId,
        image: Image,
        path: Option<PathBuf>,
    },
    LogoRead {
        id: RepoId,
        path: PathBuf,
        result: Result<Logo, String>,
    },
    BackgroundRead {
        id: RepoId,
        path: PathBuf,
        result: Result<Arc<Pixmap>, String>,
    },
    Editors {
        job: u64,
        result: Result<Vec<String>, String>,
    },
    Done {
        result: Result<(), String>,
        reload: bool,
    },
    Proceed(RepoId, Intent),
    Refuse(String),
    DeleteAnswer(bool),
    DeleteSessions(bool),
    DeleteGroupAnswer(bool),
    Profile(Option<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    Load {
        job: u64,
        register: Vec<PathBuf>,
        shelf: Option<String>,
    },
    PickFolder,
    Register(PathBuf, Option<String>),
    Open(RepoId),
    PickImage {
        id: RepoId,
        image: Image,
    },
    LoadLogo {
        id: RepoId,
        path: PathBuf,
    },
    LoadBackground {
        id: RepoId,
        path: PathBuf,
    },
    ReadEditors {
        job: u64,
    },
    Wake {
        after: u64,
    },
    Write(Write),
    Stop(RepoId),
    Leave(RepoId, String),
    Guard(RepoId, Intent),
    Notifications(RepoId),
    ProjectSettings(RepoId),
}

#[derive(Debug, Default)]
pub(crate) struct RailModel {
    registry: Option<Registry>,
    every: Option<Vec<Project>>,
    shelves: BTreeMap<String, Shelf>,
    profiles: Vec<String>,
    profile: Option<String>,
    last: HashMap<String, RepoId>,
    folded: HashSet<String>,
    archived_open: bool,
    selected: Option<RepoId>,
    job: u64,
    want: Option<RepoId>,
    busy: bool,
    notice: Option<String>,
    pub(crate) monos: Vec<super::monos::MonoRow>,
    hover: Option<Target>,
    menu: Option<Menu>,
    confirm: Option<RepoId>,
    purge: bool,
    confirm_group: Option<String>,
    editors: Vec<String>,
    editors_job: u64,
    now: i64,
    wake: Option<i64>,
    logos: Vec<(RepoId, PathBuf, Img<Logo>)>,
    background: Option<(RepoId, PathBuf, Img<Arc<Pixmap>>)>,
}

fn colour_cells() -> Vec<Act> {
    theme::PROJECT_COLOURS
        .iter()
        .map(|name| Act::Colour(Some(name)))
        .chain([Act::Colour(None)])
        .collect()
}

fn glyph_cells() -> Vec<Act> {
    std::iter::once(Act::Glyph(None))
        .chain(avatar::NAMES.into_iter().map(|name| Act::Glyph(Some(name))))
        .collect()
}

fn auto_name(p: &Project) -> String {
    p.path
        .file_name()
        .map_or_else(|| p.name.clone(), |n| n.to_string_lossy().into_owned())
}

pub(crate) fn project_animal(p: &Project) -> Animal {
    avatar::animal_of(p.meta.glyph.as_deref(), &auto_name(p))
}

pub(crate) fn project_face(p: &Project) -> Face {
    Face {
        animal: project_animal(p),
        plate: p.meta.colour.as_deref().and_then(theme::project_colour),
    }
}

fn group_animal(name: &str, meta: Option<&GroupMeta>) -> Animal {
    avatar::animal_of(meta.and_then(|g| g.glyph.as_deref()), name)
}

fn auto_of(name: &str) -> &'static str {
    avatar::auto_pick(name).name()
}

fn section(members: &[Project]) -> Vec<&Project> {
    let mut shown: Vec<&Project> = members.iter().filter(|p| !p.meta.archived).collect();
    shown.sort_by_key(|p| !p.meta.pinned);
    shown
}

fn editor_label(command: &str) -> String {
    let program = mono_core::settings::split_argv(command)
        .ok()
        .and_then(|w| w.into_iter().next())
        .unwrap_or_else(|| command.to_owned());
    program.rsplit('/').next().unwrap_or(&program).to_owned()
}

fn valid_name(text: &str, max: usize) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() {
        Err("the name cannot be empty".into())
    } else if t.chars().count() > max || t.chars().any(char::is_control) {
        Err(format!("at most {max} characters, no control characters"))
    } else {
        Ok(t.to_owned())
    }
}

impl RailModel {
    pub(crate) fn boot(&mut self, register: Vec<PathBuf>) -> Vec<Effect> {
        self.load(register)
    }

    fn load(&mut self, register: Vec<PathBuf>) -> Vec<Effect> {
        self.job += 1;
        vec![Effect::Load {
            job: self.job,
            register,
            shelf: self.shelf_key(),
        }]
    }

    fn shelf_key(&self) -> Option<String> {
        self.every.as_ref()?;
        match &self.profile {
            Some(p) => Some(p.clone()),
            None if self.profiles.is_empty() => Some(String::new()),
            None => None,
        }
    }

    fn shelf(&self, edit: ShelfEdit) -> Write {
        Write::Shelf(self.shelf_key().unwrap_or_default(), edit)
    }

    fn leave(&self, id: RepoId) -> Write {
        let here = self.shelf_key().unwrap_or_default();
        let others = self
            .profiles
            .iter()
            .filter(|p| **p != here)
            .cloned()
            .collect();
        if self.purge {
            return self.shelf(ShelfEdit::LeaveWithSessions(id, others));
        }
        self.shelf(ShelfEdit::Leave(id, others))
    }

    pub(crate) fn profile(&self) -> Option<&str> {
        self.profile.as_deref()
    }

    pub(crate) fn profiles(&self) -> &[String] {
        &self.profiles
    }

    fn shown_registry(&self) -> Option<Registry> {
        let every = self.every.as_ref()?;
        let holds = self
            .shelf_key()
            .and_then(|k| self.shelves.get(&k).cloned())
            .unwrap_or_default();
        Some(Registry::shelved(every, &holds))
    }

    fn fold_from(&mut self, registry: &Registry) {
        self.folded = registry
            .group_meta
            .iter()
            .filter(|(_, g)| g.collapsed)
            .map(|(n, _)| n.clone())
            .collect();
    }

    fn set_profile(&mut self, profile: Option<String>) -> Vec<Effect> {
        if self.profile == profile {
            return Vec::new();
        }
        if let (Some(old), Some(id)) = (self.profile.take(), self.selected) {
            self.last.insert(old, id);
        }
        self.profile = profile;
        self.menu = None;
        let arrived = self.want.take().filter(|id| {
            self.every
                .as_ref()
                .is_some_and(|e| e.iter().any(|p| p.id == *id))
        });
        let mut fx = arrived.map(|id| self.adopt(id)).unwrap_or_default();
        let Some(registry) = self.shown_registry() else {
            return fx;
        };
        self.fold_from(&registry);
        let shown = |id: &RepoId| registry.get(*id).is_some_and(|p| !p.meta.archived);
        let target = arrived
            .or_else(|| {
                self.profile
                    .as_ref()
                    .and_then(|p| self.last.get(p).copied())
            })
            .filter(shown)
            .or_else(|| registry.all().find(|p| !p.meta.archived).map(|p| p.id));
        self.registry = Some(registry);
        match target {
            Some(id) => fx.extend(self.select(id)),
            None => self.selected = None,
        }
        fx.extend(self.sync_images());
        fx
    }

    fn adopt(&mut self, id: RepoId) -> Vec<Effect> {
        let Some(key) = self.shelf_key() else {
            return Vec::new();
        };
        if self.shelved_in(&key, id) {
            return Vec::new();
        }
        self.shelves
            .entry(key.clone())
            .or_default()
            .members
            .insert(id, String::new());
        vec![Effect::Write(Write::Shelf(
            key,
            ShelfEdit::Member(id, true),
        ))]
    }

    fn shelved_in(&self, profile: &str, id: RepoId) -> bool {
        self.shelves
            .get(profile)
            .is_some_and(|s| s.members.contains_key(&id))
    }

    fn select(&mut self, id: RepoId) -> Vec<Effect> {
        if self.selected == Some(id) {
            return Vec::new();
        }
        self.selected = Some(id);
        let mut fx = vec![Effect::Open(id)];
        fx.extend(self.sync_images());
        fx
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Vec<Effect> {
        let hover = matches!(msg, Msg::Hover(..));
        let at = self.hover.as_ref().and_then(|t| self.slot(t));
        let fx = self.dispatch(msg);
        if !hover && self.hover.as_ref().and_then(|t| self.slot(t)) != at {
            self.hover = None;
        }
        fx
    }

    fn dispatch(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::ToggleGroup(name) => {
                let folded = self.folded.insert(name.clone());
                if !folded {
                    self.folded.remove(&name);
                }
                vec![Effect::Write(
                    self.shelf(ShelfEdit::Collapsed(vec![name], folded)),
                )]
            }
            Msg::ToggleArchived => {
                self.archived_open = !self.archived_open;
                Vec::new()
            }
            Msg::Select(id) => {
                if self.project(id).is_some_and(|p| !p.meta.archived) {
                    self.select(id)
                } else {
                    Vec::new()
                }
            }
            Msg::Loaded { job, result } => {
                if job != self.job {
                    return Vec::new();
                }
                match result {
                    Ok(loaded) => self.loaded(loaded),
                    Err(e) => {
                        self.notice = Some(e);
                        Vec::new()
                    }
                }
            }
            Msg::Add => {
                if self.busy {
                    return Vec::new();
                }
                self.busy = true;
                vec![Effect::PickFolder]
            }
            Msg::Picked(None) => {
                self.busy = false;
                Vec::new()
            }
            Msg::Picked(Some(path)) => vec![Effect::Register(path, self.shelf_key())],
            Msg::Profile(p) => self.set_profile(p),
            Msg::Added(Ok(id)) => {
                self.busy = false;
                self.notice = None;
                self.want = Some(id);
                self.load(Vec::new())
            }
            Msg::Added(Err(e)) => {
                self.busy = false;
                self.notice = Some(e);
                Vec::new()
            }
            Msg::Reload => self.load(Vec::new()),
            Msg::Hover(t, on) => {
                if on {
                    self.hover = Some(t);
                } else if self.hover.as_ref() == Some(&t) {
                    self.hover = None;
                }
                Vec::new()
            }
            Msg::OpenMenu { target, at } => {
                let Some(name) = self.target_name(&target) else {
                    return Vec::new();
                };
                let fx = match target {
                    Target::Project(_) => {
                        self.editors_job += 1;
                        vec![Effect::ReadEditors {
                            job: self.editors_job,
                        }]
                    }
                    Target::Group(_) => Vec::new(),
                };
                self.menu = Some(Menu::new(target, at, name));
                fx
            }
            Msg::Editors { job, result } if job == self.editors_job => {
                match result {
                    Ok(list) => self.editors = list,
                    Err(e) => self.notice = Some(format!("editors: {e}")),
                }
                Vec::new()
            }
            Msg::Editors { .. } => Vec::new(),
            Msg::Menu(m) => self.menu_msg(m),
            Msg::MenuKey(key) => self.menu_key(key),
            Msg::Escape => {
                if self.confirm.take().is_some() || self.confirm_group.take().is_some() {
                    return Vec::new();
                }
                self.menu_key(widget::Key::Esc)
            }
            Msg::ImagePicked { id, image, path } => match path {
                Some(p) => vec![Effect::Write(Write::Meta(
                    id,
                    match image {
                        Image::Logo => Meta::LogoPath(Some(p)),
                        Image::Background => Meta::BackgroundPath(Some(p)),
                    },
                ))],
                None => Vec::new(),
            },
            Msg::LogoRead { id, path, result } => {
                if let Some(slot) = self
                    .logos
                    .iter_mut()
                    .find(|(i, p, _)| *i == id && *p == path)
                {
                    slot.2 = result.map_or_else(Img::Failed, Img::Ready);
                }
                Vec::new()
            }
            Msg::BackgroundRead { id, path, result } => {
                if let Some((i, p, state)) = &mut self.background
                    && *i == id
                    && *p == path
                {
                    *state = result.map_or_else(Img::Failed, Img::Ready);
                }
                Vec::new()
            }
            Msg::Done { result, reload } => match result {
                Ok(()) if reload => self.load(Vec::new()),
                Ok(()) => Vec::new(),
                Err(e) => {
                    self.notice = Some(e);
                    Vec::new()
                }
            },
            Msg::Proceed(id, Intent::Archive) => self.archive(id),
            Msg::Proceed(id, Intent::Delete) => {
                if self.project(id).is_some() {
                    self.confirm = Some(id);
                    self.purge = false;
                }
                Vec::new()
            }
            Msg::DeleteSessions(on) => {
                self.purge = on;
                Vec::new()
            }
            Msg::Refuse(why) => {
                self.notice = Some(why);
                Vec::new()
            }
            Msg::DeleteAnswer(yes) => self.delete(yes),
            Msg::DeleteGroupAnswer(yes) => {
                let Some(group) = self.confirm_group.take().filter(|_| yes) else {
                    return Vec::new();
                };
                self.folded.remove(&group);
                vec![Effect::Write(self.shelf(ShelfEdit::Delete(group)))]
            }
        }
    }

    fn archive(&mut self, id: RepoId) -> Vec<Effect> {
        if self.project(id).is_none_or(|p| p.meta.archived) {
            return Vec::new();
        }
        let mut fx = vec![
            Effect::Stop(id),
            Effect::Write(Write::Meta(id, Meta::Archived(true))),
        ];
        if self.selected == Some(id) {
            self.selected = None;
            let next = self
                .registry
                .iter()
                .flat_map(Registry::all)
                .find(|p| p.id != id && !p.meta.archived)
                .map(|p| p.id);
            if let Some(next) = next {
                fx.extend(self.select(next));
            }
        }
        fx
    }

    fn delete(&mut self, yes: bool) -> Vec<Effect> {
        let Some(id) = self.confirm.take() else {
            return Vec::new();
        };
        if !yes {
            return Vec::new();
        }
        self.logos.retain(|(i, ..)| *i != id);
        if self.selected == Some(id) {
            self.selected = None;
        }
        if self.background.as_ref().is_some_and(|(i, ..)| *i == id) {
            self.background = None;
        }
        let here = self.shelf_key().unwrap_or_default();
        let held = self.profiles.iter().filter(|p| **p != here).any(|p| {
            self.shelves
                .get(p)
                .is_some_and(|s| s.members.contains_key(&id))
        });
        let stop = if held {
            Effect::Leave(id, here)
        } else {
            Effect::Stop(id)
        };
        vec![stop, Effect::Write(self.leave(id))]
    }

    fn loaded(&mut self, loaded: Loaded) -> Vec<Effect> {
        self.notice = (!loaded.errors.is_empty()).then(|| loaded.errors.join("; "));
        let first = self.registry.is_none();
        self.every = Some(loaded.projects);
        self.shelves = loaded.shelves;
        self.profiles = loaded.profiles;
        let wanted = loaded.registered.first().copied().or(self.want.take());
        let mut fx = Vec::new();
        for id in loaded.registered.iter().copied().chain(wanted) {
            fx.extend(self.adopt(id));
        }
        let registry = self.shown_registry().unwrap_or_default();
        let shown = |id: &RepoId| registry.get(*id).is_some_and(|p| !p.meta.archived);
        let target = wanted
            .filter(shown)
            .or(self.selected.filter(shown))
            .or_else(|| registry.all().find(|p| !p.meta.archived).map(|p| p.id));
        if self.shelf_key().is_none() {
            self.want = wanted;
        }
        if first {
            self.fold_from(&registry);
        }
        self.registry = Some(registry);
        self.editors = loaded.editors;
        self.now = loaded.now;
        if self
            .menu
            .as_ref()
            .is_some_and(|m| self.target_name(&m.target).is_none())
        {
            self.menu = None;
        }
        if let Some(id) = target {
            let picked = self.select(id);
            if picked.is_empty() {
                fx.extend(self.sync_images());
            } else {
                fx.extend(picked);
            }
        } else {
            self.selected = None;
            fx.extend(self.sync_images());
        }
        fx.extend(self.schedule_wake());
        fx
    }

    fn schedule_wake(&mut self) -> Option<Effect> {
        let earliest = self
            .registry
            .iter()
            .flat_map(Registry::all)
            .filter_map(|p| p.meta.mute_expires(self.now))
            .min();
        if earliest == self.wake {
            return None;
        }
        self.wake = earliest;
        let end = earliest?;
        let after = u64::try_from(end - self.now).unwrap_or(0).max(1);
        Some(Effect::Wake { after })
    }

    fn sync_images(&mut self) -> Vec<Effect> {
        let mut fx = Vec::new();
        let Some(reg) = &self.registry else {
            return fx;
        };
        let wanted: Vec<(RepoId, PathBuf)> = reg
            .all()
            .filter_map(|p| Some((p.id, p.meta.logo_path.clone()?)))
            .collect();
        self.logos
            .retain(|(id, path, _)| wanted.iter().any(|(i, p)| i == id && p == path));
        for (id, path) in wanted {
            if !self.logos.iter().any(|(i, p, _)| *i == id && *p == path) {
                self.logos.push((id, path.clone(), Img::Loading));
                fx.push(Effect::LoadLogo { id, path });
            }
        }
        let background = self
            .selected
            .and_then(|id| Some((id, reg.get(id)?.meta.background_path.clone()?)));
        match background {
            Some((id, path)) => {
                let same = self
                    .background
                    .as_ref()
                    .is_some_and(|(i, p, _)| *i == id && *p == path);
                if !same {
                    self.background = Some((id, path.clone(), Img::Loading));
                    fx.push(Effect::LoadBackground { id, path });
                }
            }
            None => self.background = None,
        }
        fx
    }

    fn slot(&self, target: &Target) -> Option<usize> {
        self.rows().iter().position(|r| match (r, target) {
            (Row::Project(p), Target::Project(id)) => p.id == *id,
            (Row::Group { name, .. }, Target::Group(g)) => name == g,
            _ => false,
        })
    }

    fn target_name(&self, target: &Target) -> Option<String> {
        let reg = self.registry.as_ref()?;
        match target {
            Target::Project(id) => reg.get(*id).map(|p| p.name.clone()),
            Target::Group(name) => reg
                .groups
                .iter()
                .any(|(g, _)| g == name)
                .then(|| name.clone()),
        }
    }

    fn menu_msg(&mut self, m: widget::Msg<Act>) -> Vec<Effect> {
        match m {
            widget::Msg::Act(act) => self.act(act),
            widget::Msg::Hover(path) => {
                if let Some(menu) = &mut self.menu {
                    menu.nav.hover(&path);
                }
                Vec::new()
            }
            widget::Msg::Open(path) => {
                let items = self.menu_items();
                if let Some(menu) = &mut self.menu {
                    menu.nav.open(&path, &items);
                }
                Vec::new()
            }
            widget::Msg::Dismiss => {
                self.menu = None;
                Vec::new()
            }
        }
    }

    fn menu_key(&mut self, key: widget::Key) -> Vec<Effect> {
        let items = self.menu_items();
        let Some(menu) = &mut self.menu else {
            return Vec::new();
        };
        match menu.nav.key(key, &items) {
            widget::Outcome::Act(act) => self.act(act),
            widget::Outcome::Close => {
                self.menu = None;
                Vec::new()
            }
            widget::Outcome::Stay => Vec::new(),
        }
    }

    fn act(&mut self, act: Act) -> Vec<Effect> {
        let Some(menu) = &mut self.menu else {
            return Vec::new();
        };
        match act {
            Act::Edit(Field::Name, text) => {
                menu.name = text;
                menu.nav = Nav::default();
                return Vec::new();
            }
            Act::Edit(Field::NewGroup, text) => {
                menu.new_group = text;
                return Vec::new();
            }
            _ => {}
        }
        let (target, name, new_group) = (
            menu.target.clone(),
            menu.name.clone(),
            menu.new_group.clone(),
        );
        let done = match target {
            Target::Project(id) => self.project_act(id, act, &name, &new_group),
            Target::Group(g) => self.group_act(&g, &act, &name),
        };
        match done {
            Ok(fx) => {
                self.menu = None;
                fx
            }
            Err(why) => {
                self.notice = Some(why);
                Vec::new()
            }
        }
    }

    fn project_act(
        &mut self,
        id: RepoId,
        act: Act,
        name: &str,
        new_group: &str,
    ) -> Result<Vec<Effect>, String> {
        let Some(p) = self.project(id).cloned() else {
            return Ok(Vec::new());
        };
        let meta = |m: Meta| Ok(vec![Effect::Write(Write::Meta(id, m))]);
        let write = |w: Write| Ok(vec![Effect::Write(w)]);
        match act {
            Act::Submit(Field::Name) => write(Write::Rename(id, valid_name(name, 80)?)),
            Act::Submit(Field::NewGroup) => {
                write(self.shelf(ShelfEdit::Group(id, valid_name(new_group, 40)?)))
            }
            Act::PickLogo => Ok(vec![Effect::PickImage {
                id,
                image: Image::Logo,
            }]),
            Act::PickBackground => Ok(vec![Effect::PickImage {
                id,
                image: Image::Background,
            }]),
            Act::ClearLogo => meta(Meta::LogoPath(None)),
            Act::ClearBackground => meta(Meta::BackgroundPath(None)),
            Act::Colour(c) => meta(Meta::Colour(c.map(str::to_owned))),
            Act::Glyph(g) => meta(Meta::Glyph(g.map(str::to_owned))),
            Act::MoveTo(group) => write(self.shelf(ShelfEdit::Group(id, group))),
            Act::Shelve(profile) => {
                let on = !self.shelved_in(&profile, id);
                write(Write::Shelf(profile, ShelfEdit::Member(id, on)))
            }
            Act::Pin => meta(Meta::Pinned(!p.meta.pinned)),
            Act::OpenFolder => write(Write::OpenFolder(p.path)),
            Act::OpenEditor(ix) => match self.editors.get(ix) {
                Some(command) => write(Write::OpenEditor {
                    path: p.path,
                    command: command.clone(),
                }),
                None => Ok(Vec::new()),
            },
            Act::Mute(how) => write(Write::Mute(id, how)),
            Act::Notifications => Ok(vec![Effect::Notifications(id)]),
            Act::ProjectSettings => Ok(vec![Effect::ProjectSettings(id)]),
            Act::Archive => Ok(vec![Effect::Guard(id, Intent::Archive)]),
            Act::Unarchive => {
                self.want = Some(id);
                meta(Meta::Archived(false))
            }
            Act::Delete => Ok(vec![Effect::Guard(id, Intent::Delete)]),
            Act::Edit(..) | Act::CollapseAll | Act::ExpandAll | Act::DeleteGroup => Ok(Vec::new()),
        }
    }

    fn group_act(&mut self, group: &str, act: &Act, name: &str) -> Result<Vec<Effect>, String> {
        let names = || -> Vec<String> {
            self.registry
                .iter()
                .flat_map(|r| r.groups.iter().map(|(n, _)| n.clone()))
                .collect()
        };
        let write = |w: Write| Ok(vec![Effect::Write(w)]);
        match act {
            Act::Submit(Field::Name) => {
                let new = valid_name(name, 40)?;
                if self.folded.remove(group) {
                    self.folded.insert(new.clone());
                }
                write(self.shelf(ShelfEdit::Rename(group.to_owned(), new)))
            }
            Act::Colour(c) => {
                write(self.shelf(ShelfEdit::Colour(group.to_owned(), (*c).map(str::to_owned))))
            }
            Act::Glyph(g) => {
                write(self.shelf(ShelfEdit::Glyph(group.to_owned(), (*g).map(str::to_owned))))
            }
            Act::CollapseAll => {
                let all = names();
                self.folded.extend(all.iter().cloned());
                write(self.shelf(ShelfEdit::Collapsed(all, true)))
            }
            Act::ExpandAll => {
                let all = names();
                self.folded.clear();
                write(self.shelf(ShelfEdit::Collapsed(all, false)))
            }
            Act::DeleteGroup => {
                self.confirm_group = Some(group.to_owned());
                Ok(Vec::new())
            }
            _ => Ok(Vec::new()),
        }
    }

    pub(crate) fn menu_items(&self) -> Items {
        let (Some(menu), Some(reg)) = (&self.menu, &self.registry) else {
            return Vec::new();
        };
        match &menu.target {
            Target::Project(id) => reg
                .get(*id)
                .map(|p| self.project_items(menu, reg, p))
                .unwrap_or_default(),
            Target::Group(name) => {
                let meta = reg.group_meta.get(name);
                let colour = meta.and_then(|g| g.colour.clone());
                let plate = colour.as_deref().and_then(theme::project_colour);
                vec![
                    Item::custom(
                        Slot::Header {
                            draft: menu.name.clone(),
                            picture: None,
                        },
                        HEADER_H,
                    ),
                    Item::keyed(Slot::Colours { current: colour }, COLOURS_H, colour_cells()),
                    Item::keyed(
                        Slot::Glyphs {
                            current: meta
                                .and_then(|g| g.glyph.clone())
                                .filter(|g| avatar::animal_for(g).is_some()),
                            colour: plate,
                            auto: auto_of(name),
                        },
                        GLYPHS_H,
                        glyph_cells(),
                    ),
                    Item::Sep,
                    Item::act("Collapse all", Act::CollapseAll),
                    Item::act("Expand all", Act::ExpandAll),
                    Item::Sep,
                    Item::act("Delete group", Act::DeleteGroup).danger(),
                ]
            }
        }
    }

    fn project_items(&self, menu: &Menu, reg: &Registry, p: &Project) -> Items {
        let m = &p.meta;
        let plate = m.colour.as_deref().and_then(theme::project_colour);
        let here = reg.group_of(p.id);
        let mut groups: Items =
            vec![Item::act("No group", Act::MoveTo(String::new())).checked(here.is_empty())];
        groups.extend(
            reg.groups
                .iter()
                .map(|(g, _)| Item::act(g.clone(), Act::MoveTo(g.clone())).checked(here == g)),
        );
        groups.push(Item::Sep);
        groups.push(Item::custom(
            Slot::NewGroup {
                draft: menu.new_group.clone(),
            },
            FIELD_H,
        ));
        let editors = if self.editors.is_empty() {
            Item::act("Open in editor", Act::OpenEditor(0)).disabled("none set")
        } else {
            Item::sub(
                "Open in editor",
                self.editors
                    .iter()
                    .enumerate()
                    .map(|(i, c)| Item::act(editor_label(c), Act::OpenEditor(i)))
                    .collect(),
            )
        };
        let unmute = Item::act("Unmute", Act::Mute(MuteFor::Off));
        let mut items: Items = vec![
            Item::custom(
                Slot::Header {
                    draft: menu.name.clone(),
                    picture: Some(self.picture(p, false).pixmap),
                },
                HEADER_H,
            ),
            Item::act("Choose logo…", Act::PickLogo),
        ];
        if m.logo_path.is_some() {
            items.push(Item::act("Remove logo", Act::ClearLogo));
        }
        items.push(Item::keyed(
            Slot::Colours {
                current: m.colour.clone(),
            },
            COLOURS_H,
            colour_cells(),
        ));
        items.push(Item::keyed(
            Slot::Glyphs {
                current: m.glyph.clone().filter(|g| avatar::animal_for(g).is_some()),
                colour: plate,
                auto: auto_of(&auto_name(p)),
            },
            GLYPHS_H,
            glyph_cells(),
        ));
        items.push(Item::act("Choose background image…", Act::PickBackground));
        if m.background_path.is_some() {
            items.push(Item::act("Remove background", Act::ClearBackground));
        }
        items.extend([Item::Sep, Item::sub("Move to group", groups)]);
        if !self.profiles.is_empty() {
            let profiles = self
                .profiles
                .iter()
                .map(|n| {
                    Item::act(n.clone(), Act::Shelve(n.clone())).checked(self.shelved_in(n, p.id))
                })
                .collect();
            items.push(Item::sub("Profiles", profiles));
        }
        items.extend([
            Item::act(
                if m.pinned {
                    "Unpin project"
                } else {
                    "Pin project"
                },
                Act::Pin,
            ),
            Item::Sep,
            Item::act("Open containing folder", Act::OpenFolder),
            editors,
            Item::Sep,
            Item::sub(
                "Mute notifications",
                vec![
                    Item::act("For 1 hour", Act::Mute(MuteFor::Hour)),
                    Item::act("Until tomorrow", Act::Mute(MuteFor::Tomorrow)),
                    Item::act("Forever", Act::Mute(MuteFor::Forever)),
                    Item::Sep,
                    if m.muted_at(self.now) {
                        unmute
                    } else {
                        unmute.disabled("not muted")
                    },
                ],
            ),
            Item::act("Notification settings", Act::Notifications),
            Item::act("Project settings", Act::ProjectSettings),
            Item::Sep,
            if m.archived {
                Item::act("Unarchive", Act::Unarchive)
            } else {
                Item::act("Archive", Act::Archive)
            },
            Item::act("Delete…", Act::Delete).danger(),
        ]);
        items
    }

    pub(crate) fn picture(&self, p: &Project, small: bool) -> Picture {
        let mut note = None;
        if let Some((_, _, state)) = self
            .logos
            .iter()
            .find(|(i, path, _)| *i == p.id && Some(path) == p.meta.logo_path.as_ref())
        {
            match state {
                Img::Ready(logo) => {
                    let pixmap = if small { &logo.small } else { &logo.big };
                    return Picture {
                        pixmap: Arc::clone(pixmap),
                        note: None,
                        avatar: false,
                        face: None,
                    };
                }
                Img::Failed(why) => note = Some(format!("logo not shown: {why}")),
                Img::Loading => {}
            }
        }
        let plate = p.meta.colour.as_deref().and_then(theme::project_colour);
        Picture {
            pixmap: glyphs::avatar(project_animal(p), plate, if small { 1 } else { 2 }),
            note,
            avatar: true,
            face: small.then_some(Face {
                animal: project_animal(p),
                plate,
            }),
        }
    }

    pub(crate) fn group_picture(&self, name: &str, plate: Option<u32>) -> Arc<Pixmap> {
        let meta = self.registry.as_ref().and_then(|r| r.group_meta.get(name));
        glyphs::avatar(group_animal(name, meta), plate, 1)
    }

    pub(crate) fn rows(&self) -> Vec<Row> {
        let Some(reg) = &self.registry else {
            return Vec::new();
        };
        let row = |p: &Project, indent: bool| {
            Row::Project(ProjectRow {
                id: p.id,
                name: p.name.clone(),
                indent,
                colour: p.meta.colour.clone(),
                pinned: p.meta.pinned,
                muted: p.meta.muted_at(self.now),
                archived: p.meta.archived,
            })
        };
        let mut out = Vec::new();
        for (name, members) in &reg.groups {
            let shown = section(members);
            if shown.is_empty() {
                continue;
            }
            let folded = self.folded.contains(name);
            out.push(Row::Group {
                name: name.clone(),
                count: shown.len(),
                folded,
                colour: reg.group_meta.get(name).and_then(|g| g.colour.clone()),
            });
            if !folded {
                out.extend(shown.into_iter().map(|p| row(p, true)));
            }
        }
        let loose = section(&reg.ungrouped);
        if !out.is_empty() && !loose.is_empty() {
            out.push(Row::Heading);
        }
        out.extend(loose.into_iter().map(|p| row(p, false)));
        let archived: Vec<&Project> = reg.all().filter(|p| p.meta.archived).collect();
        if !archived.is_empty() {
            let open = self.archived_open;
            out.push(Row::Archived {
                count: archived.len(),
                open,
            });
            if open {
                out.extend(archived.into_iter().map(|p| row(p, false)));
            }
        }
        out
    }

    pub(crate) fn selected(&self) -> Option<RepoId> {
        self.selected
    }

    pub(crate) fn project(&self, id: RepoId) -> Option<&Project> {
        self.registry.as_ref()?.get(id)
    }

    pub(crate) fn projects(&self) -> Vec<(RepoId, String)> {
        self.registry
            .iter()
            .flat_map(Registry::all)
            .filter(|p| !p.meta.archived)
            .map(|p| (p.id, p.name.clone()))
            .collect()
    }

    pub(crate) fn is_loaded(&self) -> bool {
        self.registry.is_some()
    }

    pub(crate) fn searchable(&self) -> Vec<(&Project, Option<&str>)> {
        let Some(reg) = &self.registry else {
            return Vec::new();
        };
        let grouped = reg
            .groups
            .iter()
            .flat_map(|(g, ps)| ps.iter().map(move |p| (p, Some(g.as_str()))));
        let loose = reg.ungrouped.iter().map(|p| (p, None));
        grouped
            .chain(loose)
            .filter(|(p, _)| !p.meta.archived)
            .collect()
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.busy
    }

    pub(crate) fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub(crate) fn hovered(&self) -> Option<&Target> {
        self.hover.as_ref()
    }

    pub(crate) fn menu(&self) -> Option<&Menu> {
        self.menu.as_ref()
    }

    pub(crate) fn confirming(&self) -> Option<&Project> {
        self.project(self.confirm?)
    }

    pub(crate) fn purging(&self) -> bool {
        self.purge
    }

    pub(crate) fn confirming_group(&self) -> Option<&str> {
        self.confirm_group.as_deref()
    }

    pub(crate) fn background(&self) -> Option<&Arc<Pixmap>> {
        match &self.background {
            Some((id, _, Img::Ready(pix))) if Some(*id) == self.selected => Some(pix),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Picture {
    pub pixmap: Arc<Pixmap>,
    pub note: Option<String>,
    pub avatar: bool,
    pub face: Option<Face>,
}

#[cfg(test)]
pub(crate) mod tests;
