use std::sync::Arc;

use mono_core::domain::RepoId;
use mono_core::memory::{Kind, RecordId, Source};

use crate::views::repo::model::Gen;
use crate::widgets::menu::{self, Item, Key as MenuKey, Nav, Outcome};

pub(crate) const STALE: &str = "the memory changed underneath, look again";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MemoryRow {
    pub(crate) id: RecordId,
    pub(crate) kind: Kind,
    pub(crate) text: String,
    pub(crate) paths: Vec<String>,
    pub(crate) stale: bool,
    pub(crate) pinned: bool,
    pub(crate) source: Source,
    pub(crate) created: String,
    pub(crate) mark: crate::views::share::Mark,
    pub(crate) audience: Option<mono_core::memory::Audience>,
}

impl MemoryRow {
    pub(crate) fn meta(&self) -> Vec<String> {
        let first = self
            .mark
            .origin
            .clone()
            .unwrap_or_else(|| source_word(self.source).to_owned());
        let mut parts = vec![first];
        if self.stale {
            parts.push("stale".into());
        }
        if self.pinned {
            parts.push("pinned".into());
        }
        parts.push(self.created.clone());
        parts.push(if self.paths.is_empty() {
            "no files".into()
        } else {
            self.paths.join(", ")
        });
        parts
    }

    pub(crate) fn ops(&self) -> Vec<Op> {
        let pin = if self.pinned { Op::Unpin } else { Op::Pin };
        let mut ops = Vec::new();
        if !self.mark.foreign() {
            ops.push(match self.audience {
                None => Op::ShareTo,
                Some(mono_core::memory::Audience::Team) => Op::KeepPersonal,
                Some(mono_core::memory::Audience::Personal) => Op::PublishTeam,
            });
        }
        ops.extend([pin, Op::Delete]);
        ops
    }
}

pub(crate) fn source_word(s: Source) -> &'static str {
    match s {
        Source::Reducer => "observed",
        Source::Agent => "agent",
        Source::Engineer => "engineer",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MemoryDoc {
    pub(crate) repo: RepoId,
    pub(crate) query: String,
    pub(crate) rows: Vec<MemoryRow>,
    pub(crate) passes: Vec<PassRow>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PassRow {
    pub(crate) id: i64,
    pub(crate) when: String,
    pub(crate) added: Vec<(Kind, String)>,
    pub(crate) replaced: Vec<(Kind, String, String)>,
    pub(crate) removed: Vec<(Kind, String)>,
    pub(crate) share: Vec<PassShare>,
}

pub(crate) type PassAdded = (Option<PassShare>, (Kind, String, Option<String>));

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PassShare {
    pub(crate) id: RecordId,
    pub(crate) badge: Option<crate::views::share::Badge>,
}

impl PassRow {
    #[cfg(test)]
    pub(crate) fn of(
        id: i64,
        when: String,
        added: Vec<(Kind, String, Option<String>)>,
        gone: Vec<(String, Kind, String)>,
    ) -> Self {
        Self::with_ids(
            id,
            when,
            added.into_iter().map(|a| (None, a)).collect(),
            gone,
        )
    }

    pub(crate) fn with_ids(
        id: i64,
        when: String,
        added: Vec<PassAdded>,
        gone: Vec<(String, Kind, String)>,
    ) -> Self {
        let mut replaced = Vec::new();
        let mut rest = Vec::new();
        let (mut new_ids, mut swap_ids) = (Vec::new(), Vec::new());
        let mut taken = vec![false; gone.len()];
        for (share, (kind, text, parent)) in added {
            let old = parent.and_then(|p| {
                gone.iter()
                    .enumerate()
                    .position(|(i, g)| !taken[i] && !g.0.is_empty() && g.0 == p)
            });
            if let Some(i) = old {
                taken[i] = true;
                replaced.push((kind, gone[i].2.clone(), text));
                swap_ids.push(share);
            } else {
                rest.push((kind, text));
                new_ids.push(share);
            }
        }
        let share = new_ids.into_iter().chain(swap_ids).flatten().collect();
        let removed = gone
            .into_iter()
            .zip(taken)
            .filter(|(_, t)| !t)
            .map(|((_, k, t), _)| (k, t))
            .collect();
        Self {
            id,
            when,
            added: rest,
            replaced,
            removed,
            share,
        }
    }

    pub(crate) fn line_share(&self, ix: usize) -> Option<&PassShare> {
        let shown = self.added.len() + self.replaced.len();
        if ix >= shown || self.share.len() != shown {
            return None;
        }
        self.share.get(ix)
    }

    pub(crate) fn shareable(&self) -> impl Iterator<Item = &RecordId> {
        self.share.iter().map(|s| &s.id)
    }
}

impl MemoryDoc {
    pub(crate) fn row(&self, id: &RecordId) -> Option<&MemoryRow> {
        self.rows.iter().find(|r| &r.id == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Pin,
    Unpin,
    ShareTo,
    KeepPersonal,
    PublishTeam,
    Delete,
}

impl Op {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Op::Pin => "Pin",
            Op::Unpin => "Unpin",
            Op::ShareTo => crate::views::share::TITLE,
            Op::KeepPersonal => "Keep personal",
            Op::PublishTeam => "Publish to team",
            Op::Delete => "Delete",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Project {
    pub(crate) id: RepoId,
    pub(crate) name: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Records,
    Passes,
}

impl Tab {
    pub(crate) const ALL: [Tab; 2] = [Tab::Records, Tab::Passes];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Tab::Records => "Records",
            Tab::Passes => "Passes",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuAct {
    Restructure,
}

pub(crate) const RESTRUCTURE: &str = "Restructure memory";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MenuOpen {
    pub(crate) at: (f32, f32),
    pub(crate) nav: Nav,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Notice {
    pub(crate) text: String,
    pub(crate) error: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Opened,
    Reload,
    Pick(RepoId),
    Query(String),
    Loaded {
        generation: u64,
        repo: RepoId,
        result: Result<Arc<MemoryDoc>, String>,
    },
    Select(RecordId),
    Act {
        generation: u64,
        id: RecordId,
        op: Op,
    },
    Restructure,
    Undo {
        generation: u64,
        pass: i64,
    },
    Done(Result<String, String>),
    Dismiss,
    SharePass {
        generation: u64,
        id: RecordId,
    },
    SyncPreviewed(RecordId, Result<Arc<crate::views::share::Loaded>, String>),
    Card(crate::views::share::CardMsg),
    Tab(Tab),
    OpenMenu {
        at: (f32, f32),
    },
    Menu(menu::Msg<MenuAct>),
    MenuKey(MenuKey),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    Load {
        generation: u64,
        repo: RepoId,
        query: String,
    },
    Run {
        repo: RepoId,
        id: RecordId,
        op: Op,
    },
    SyncPreview {
        repo: RepoId,
        id: RecordId,
    },
    ShareTo(crate::views::share::Send),
    Restructure {
        repo: RepoId,
    },
    Undo {
        repo: RepoId,
        pass: i64,
    },
}

#[derive(Debug, Default)]
pub(crate) struct MemoryModel {
    projects: Vec<Project>,
    repo: Option<RepoId>,
    pub(crate) query: String,
    pub(crate) doc: Gen<MemoryDoc>,
    latest: u64,
    pub(crate) selected: Option<RecordId>,
    pub(crate) notice: Option<Notice>,
    pub(crate) busy: bool,
    pub(crate) confirm: Option<RecordId>,
    pub(crate) sync: Option<crate::views::share::Card>,
    pub(crate) tab: Tab,
    pub(crate) menu: Option<MenuOpen>,
    started: bool,
}

impl MemoryModel {
    pub(crate) fn projects(&self) -> &[Project] {
        &self.projects
    }

    pub(crate) fn repo(&self) -> Option<RepoId> {
        self.repo
    }

    pub(crate) fn set_projects(&mut self, mut list: Vec<Project>, current: Option<RepoId>) {
        list.sort_by_key(|p| p.name.to_lowercase());
        let has = |id: Option<RepoId>| id.filter(|i| list.iter().any(|p| p.id == *i));
        self.repo = has(self.repo)
            .or_else(|| has(current))
            .or_else(|| list.first().map(|p| p.id));
        self.projects = list;
    }

    pub(crate) fn menu_items(&self) -> Vec<Item<MenuAct, ()>> {
        let item = Item::act(RESTRUCTURE, MenuAct::Restructure);
        let item = match (self.repo, self.busy) {
            (None, _) => item.disabled("pick a project first"),
            (Some(_), true) => item.disabled("busy"),
            (Some(_), false) => item,
        };
        vec![item]
    }

    fn on_menu(&mut self, m: menu::Msg<MenuAct>) -> Vec<Effect> {
        let items = self.menu_items();
        let Some(open) = &mut self.menu else {
            return Vec::new();
        };
        match m {
            menu::Msg::Act(act) => self.menu_act(act),
            menu::Msg::Hover(path) => {
                open.nav.hover(&path);
                Vec::new()
            }
            menu::Msg::Open(path) => {
                open.nav.open(&path, &items);
                Vec::new()
            }
            menu::Msg::Dismiss => {
                self.menu = None;
                Vec::new()
            }
        }
    }

    fn menu_key(&mut self, key: MenuKey) -> Vec<Effect> {
        let items = self.menu_items();
        let Some(open) = &mut self.menu else {
            return Vec::new();
        };
        match open.nav.key(key, &items) {
            Outcome::Stay => Vec::new(),
            Outcome::Close => {
                self.menu = None;
                Vec::new()
            }
            Outcome::Act(act) => self.menu_act(act),
        }
    }

    fn menu_act(&mut self, act: MenuAct) -> Vec<Effect> {
        self.menu = None;
        match act {
            MenuAct::Restructure => self.update(Msg::Restructure),
        }
    }

    pub(crate) fn selected_row(&self) -> Option<&MemoryRow> {
        self.doc.get()?.row(self.selected.as_ref()?)
    }

    fn say(&mut self, text: impl Into<String>, error: bool) {
        self.notice = Some(Notice {
            text: text.into(),
            error,
        });
    }

    fn load(&mut self) -> Vec<Effect> {
        let Some(repo) = self.repo else {
            return Vec::new();
        };
        self.latest += 1;
        vec![Effect::Load {
            generation: self.latest,
            repo,
            query: self.query.clone(),
        }]
    }

    fn act(&mut self, generation: u64, id: RecordId, op: Op) -> Vec<Effect> {
        if self.busy {
            return Vec::new();
        }
        let live = self
            .doc
            .live(self.latest)
            .filter(|d| self.doc.generation() == generation && Some(d.repo) == self.repo);
        let Some((repo, ops)) = live.and_then(|d| Some((d.repo, d.row(&id)?.ops()))) else {
            self.say(STALE, true);
            return self.load();
        };
        if !ops.contains(&op) {
            return Vec::new();
        }
        if op == Op::ShareTo {
            return self.open_sync(repo, id);
        }
        if op == Op::Delete && self.confirm.as_ref() != Some(&id) {
            self.confirm = Some(id);
            return Vec::new();
        }
        self.confirm = None;
        self.busy = true;
        vec![Effect::Run { repo, id, op }]
    }

    fn open_sync(&mut self, repo: RepoId, id: RecordId) -> Vec<Effect> {
        let item = mono_sync::share::Item::Record(id.clone());
        self.sync = Some(crate::views::share::Card::new(item, repo));
        vec![Effect::SyncPreview { repo, id }]
    }

    pub(crate) fn sync_of(&self) -> Option<&RecordId> {
        match &self.sync.as_ref()?.item {
            mono_sync::share::Item::Record(id) => Some(id),
            _ => None,
        }
    }

    fn share_pass(&mut self, generation: u64, id: RecordId) -> Vec<Effect> {
        if self.busy {
            return Vec::new();
        }
        let live = self
            .doc
            .live(self.latest)
            .filter(|d| self.doc.generation() == generation && Some(d.repo) == self.repo);
        let found = live.and_then(|d| {
            let ok = d.passes.iter().any(|p| p.shareable().any(|x| x == &id));
            ok.then_some(d.repo)
        });
        let Some(repo) = found else {
            self.say(STALE, true);
            return self.load();
        };
        self.selected = None;
        self.open_sync(repo, id)
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Opened => {
                if self.started {
                    return Vec::new();
                }
                self.started = true;
                self.load()
            }
            Msg::Reload => self.load(),
            Msg::Pick(repo) => {
                if self.repo == Some(repo) {
                    return Vec::new();
                }
                self.repo = Some(repo);
                self.selected = None;
                self.confirm = None;
                self.sync = None;
                self.doc.clear();
                self.load()
            }
            Msg::Query(text) => {
                self.query = text;
                self.load()
            }
            Msg::Loaded {
                generation,
                repo,
                result,
            } => {
                if Some(repo) != self.repo {
                    return Vec::new();
                }
                match result {
                    Ok(doc) => {
                        self.doc.offer(generation, self.latest, doc);
                    }
                    Err(e) if generation == self.latest => self.say(e, true),
                    Err(_) => {}
                }
                Vec::new()
            }
            Msg::Select(id) => {
                if self.confirm.as_ref() != Some(&id) {
                    self.confirm = None;
                }
                if self.sync_of().is_some_and(|s| *s != id) {
                    self.sync = None;
                }
                self.selected = Some(id);
                Vec::new()
            }
            Msg::Act { generation, id, op } => self.act(generation, id, op),
            Msg::Restructure => match self.repo {
                Some(repo) if !self.busy => {
                    self.busy = true;
                    vec![Effect::Restructure { repo }]
                }
                _ => Vec::new(),
            },
            Msg::Undo { generation, pass } => {
                let live = self
                    .doc
                    .live(self.latest)
                    .filter(|d| self.doc.generation() == generation && Some(d.repo) == self.repo)
                    .filter(|d| d.passes.iter().any(|p| p.id == pass));
                match live.map(|d| d.repo) {
                    Some(repo) if !self.busy => {
                        self.busy = true;
                        vec![Effect::Undo { repo, pass }]
                    }
                    Some(_) => Vec::new(),
                    None => {
                        self.say(STALE, true);
                        self.load()
                    }
                }
            }
            Msg::Done(result) => {
                self.busy = false;
                self.sync = None;
                match result {
                    Ok(text) => self.say(text, false),
                    Err(e) => self.say(e, true),
                }
                self.load()
            }
            Msg::Dismiss => {
                self.notice = None;
                Vec::new()
            }
            Msg::SharePass { generation, id } => self.share_pass(generation, id),
            Msg::SyncPreviewed(id, r) => {
                crate::views::share::previewed(
                    &mut self.sync,
                    &mono_sync::share::Item::Record(id),
                    r,
                );
                Vec::new()
            }
            Msg::Card(m) => crate::views::share::step(&mut self.sync, &mut self.busy, m)
                .map(Effect::ShareTo)
                .into_iter()
                .collect(),
            Msg::Tab(tab) => {
                self.tab = tab;
                Vec::new()
            }
            Msg::OpenMenu { at } => {
                self.menu = Some(MenuOpen {
                    at,
                    nav: Nav::default(),
                });
                Vec::new()
            }
            Msg::Menu(m) => self.on_menu(m),
            Msg::MenuKey(k) => self.menu_key(k),
        }
    }
}
