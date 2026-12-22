use std::collections::HashSet;
use std::sync::Arc;

use mono_core::domain::TaskId;
use mono_git::ops::OpRequest;
use mono_git::state::{Op, Snapshot};

use super::branches::BranchDoc;
use super::orphans::{AttachMenu, attach_refusal};
use super::panels::{OpEnd, Pending, STALE};
use super::primary::BUSY;
use super::stashes::{StashDoc, StashEnd, StashVerb};
use super::words::head_words;
use super::{BranchState, Effect, ErrorCard, Focus, RepoModel};
use crate::palette;
use crate::widgets::menu::{Item, Key, Nav, Outcome};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PopTab {
    #[default]
    Branches,
    Stashes,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    Local(String),
    Remote(String),
    CreateTask(String),
    CreateOrphan(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PopRow {
    Head(&'static str),
    Local(usize),
    Remote(usize),
    CreateTask(String),
    CreateOrphan(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowAct {
    Attach,
    Delete,
    Copy,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RowMenu {
    pub generation: u64,
    pub name: String,
    pub remote: bool,
    pub at: (f32, f32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PopNotice {
    pub(super) at: Option<u64>,
    pub text: String,
    pub neutral: bool,
}

fn is_neutral(text: &str) -> bool {
    text == STALE || text == "nothing to stash"
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Popover {
    pub tab: PopTab,
    pub query: String,
    pub rows: Vec<PopRow>,
    pub cursor: usize,
    pub row_menu: Option<RowMenu>,
    pub notice: Option<PopNotice>,
    pub message: String,
    pub untracked: bool,
    pub expanded: HashSet<String>,
    pub drop_armed: Option<(u32, String)>,
    pub from: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) enum PopMsg {
    Toggle,
    Close,
    Tab(PopTab),
    Query(String),
    Pick {
        generation: u64,
        pick: Pick,
        at: Option<(f32, f32)>,
    },
    RowMenu {
        generation: u64,
        name: String,
        remote: bool,
        at: (f32, f32),
    },
    RowAct(RowAct),
    Stashes(u64, Result<Arc<StashDoc>, ErrorCard>),
    StashOpen(String),
    Stat(String, Result<String, ErrorCard>),
    StashAct {
        generation: u64,
        index: u32,
        oid: String,
        verb: StashVerb,
    },
    StashMessage(String),
    StashUntracked(bool),
    StashPush {
        generation: u64,
    },
    StashDone(StashVerb, StashEnd),
}

pub(crate) fn valid_new_name(name: &str) -> bool {
    !name.is_empty()
        && name != "@"
        && !name.starts_with(['-', '/', '.'])
        && !name.ends_with(['/', '.'])
        && !std::path::Path::new(name)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lock"))
        && !name.contains("..")
        && !name.contains("//")
        && !name.contains("@{")
        && !name
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(c))
}

pub(crate) fn new_name(doc: &BranchDoc, query: &str) -> Option<String> {
    let q = query.trim();
    let taken = doc.cards.iter().any(|c| c.name == q)
        || doc.remotes.iter().any(|r| r.local == q || r.name == q);
    (valid_new_name(q) && !taken).then(|| q.to_owned())
}

pub(crate) fn pop_rows(doc: &BranchDoc, query: &str) -> Vec<PopRow> {
    let q = query.trim();
    let locals: Vec<String> = doc.cards.iter().map(|c| c.name.clone()).collect();
    let remotes: Vec<String> = doc.remotes.iter().map(|r| r.name.clone()).collect();
    let (local, remote) = if q.is_empty() {
        let mut all: Vec<usize> = (0..locals.len()).collect();
        all.sort_by_key(|i| !doc.cards[*i].current);
        (all, (0..remotes.len()).collect())
    } else {
        (palette::filter(q, &locals), palette::filter(q, &remotes))
    };
    let mut rows = Vec::new();
    if !local.is_empty() {
        rows.push(PopRow::Head("Local branches"));
        rows.extend(local.into_iter().map(PopRow::Local));
    }
    if !remote.is_empty() {
        rows.push(PopRow::Head("Remote branches"));
        rows.extend(remote.into_iter().map(PopRow::Remote));
    }
    if let Some(name) = new_name(doc, q) {
        rows.push(PopRow::CreateTask(name.clone()));
        rows.push(PopRow::CreateOrphan(name));
    }
    rows
}

fn selectable(rows: &[PopRow]) -> Vec<usize> {
    let on = |r: &PopRow| !matches!(r, PopRow::Head(_));
    (0..rows.len()).filter(|i| on(&rows[*i])).collect()
}

pub(super) fn settle(rows: &[PopRow], from: usize) -> Option<usize> {
    let sel = selectable(rows);
    sel.iter()
        .copied()
        .find(|i| *i >= from)
        .or(sel.last().copied())
}

pub(super) fn moved(rows: &[PopRow], from: usize, down: bool) -> Option<usize> {
    let sel = selectable(rows);
    let at = sel.iter().position(|i| Some(*i) == settle(rows, from))?;
    let n = sel.len();
    let next = if down { (at + 1) % n } else { (at + n - 1) % n };
    sel.get(next).copied()
}

pub(super) fn branch_refusal(
    what: &str,
    snapshot: &Snapshot,
    allowed: &[Op],
    ops: &[Op],
) -> Option<String> {
    if ops.iter().any(|o| allowed.contains(o)) {
        return None;
    }
    let state = head_words(&snapshot.head, |_| None);
    Some(format!(
        "{what}: not while {state}; finish or abort it first"
    ))
}

fn on_branch(snapshot: &Snapshot, name: &str) -> bool {
    matches!(&snapshot.head, mono_git::state::HeadState::OnBranch { name: n } if n == name)
}

fn first_line(card: &ErrorCard) -> String {
    let line = card.detail.lines().next().unwrap_or_default();
    format!("{}: {line}", card.title)
}

impl RepoModel {
    pub(crate) fn above_status_open(&self) -> bool {
        let x = &self.explorer;
        self.ask.is_some()
            || self.finding.finder.is_some()
            || self.menu.is_some()
            || self.branch_state.attach_menu.is_some()
            || self.history.menu.is_some()
            || self.changes.changes_menu.is_some()
            || self.branch_state.pop.is_some()
            || self.remote.confirm_mr.is_some()
            || x.menu.is_some()
            || x.prompt.is_some()
            || x.confirm_delete.is_some()
    }

    fn pop_notice(&mut self, text: impl Into<String>) {
        let at = Some(self.latest());
        if let Some(p) = &mut self.branch_state.pop {
            let text = text.into();
            p.notice = Some(PopNotice {
                at,
                neutral: is_neutral(&text),
                text,
            });
        }
    }

    pub(super) fn pop_open_from(&mut self, from: String) -> Vec<Effect> {
        let fx = self.pop_open();
        if let Some(p) = &mut self.branch_state.pop {
            p.from = Some(from);
        }
        fx
    }

    fn pop_open(&mut self) -> Vec<Effect> {
        let Some(g) = self.snapshot.as_ref().map(|s| s.generation) else {
            return Vec::new();
        };
        if self.no_repo() {
            return Vec::new();
        }
        self.menu = None;
        self.explorer.menu = None;
        self.explorer.prompt = None;
        self.explorer.confirm_delete = None;
        self.branch_state.attach_menu = None;
        self.menu_nav = Nav::default();
        self.remote.ci_open = false;
        self.finding.finder = None;
        self.branch_state.pop = Some(Popover::default());
        self.branch_state.pop_rebuild();
        vec![Effect::Focus(Focus::Popover), Effect::LoadStashes(g)]
    }

    pub(super) fn pop_close(&mut self) {
        self.branch_state.pop = None;
        self.remote.ci_open = false;
        if self.branch_state.attach_menu.is_none() {
            self.menu_nav = Nav::default();
        }
    }

    pub(super) fn pop_escape(&mut self) -> bool {
        match &mut self.branch_state.pop {
            Some(p) if p.row_menu.is_some() => {
                p.row_menu = None;
                self.menu_nav = Nav::default();
                true
            }
            Some(_) => {
                self.pop_close();
                true
            }
            None => false,
        }
    }

    pub(super) fn pop_snapshot(&mut self, g: u64) -> Vec<Effect> {
        if self.no_repo() {
            return Vec::new();
        }
        let Some(p) = &mut self.branch_state.pop else {
            return Vec::new();
        };
        if p.notice
            .as_ref()
            .is_some_and(|n| n.at.is_some_and(|at| g > at))
        {
            p.notice = None;
        }
        if p.row_menu.as_ref().is_some_and(|m| g > m.generation) {
            p.row_menu = None;
            self.menu_nav = Nav::default();
        }
        vec![Effect::LoadStashes(g)]
    }

    pub(super) fn pop_msg(&mut self, msg: PopMsg) -> Vec<Effect> {
        match msg {
            PopMsg::Toggle if self.branch_state.pop.is_some() => {
                self.pop_close();
                Vec::new()
            }
            PopMsg::Toggle => self.pop_open(),
            PopMsg::Close => {
                self.pop_close();
                Vec::new()
            }
            PopMsg::Tab(tab) => {
                if let Some(p) = &mut self.branch_state.pop {
                    p.tab = tab;
                    p.notice = None;
                    p.row_menu = None;
                    p.drop_armed = None;
                }
                self.menu_nav = Nav::default();
                Vec::new()
            }
            PopMsg::Query(text) => {
                if let Some(p) = &mut self.branch_state.pop {
                    p.query = text;
                    p.cursor = 0;
                    p.notice = None;
                    p.row_menu = None;
                }
                self.branch_state.pop_rebuild();
                Vec::new()
            }
            PopMsg::Pick {
                generation,
                pick,
                at,
            } => self.pop_pick(generation, pick, at),
            PopMsg::RowMenu {
                generation,
                name,
                remote,
                at,
            } => self.row_menu(generation, name, remote, at),
            PopMsg::RowAct(act) => self.row_act(act),
            PopMsg::Stashes(g, r) => self.stashes_read(g, r),
            PopMsg::StashOpen(oid) => self.branch_state.stash_open(&oid),
            PopMsg::Stat(oid, r) => {
                self.branch_state.stat_read(oid, r);
                Vec::new()
            }
            PopMsg::StashAct {
                generation,
                index,
                oid,
                verb,
            } => self.stash_act(generation, index, oid, verb),
            PopMsg::StashMessage(text) => {
                if let Some(p) = &mut self.branch_state.pop {
                    p.message = text;
                }
                Vec::new()
            }
            PopMsg::StashUntracked(on) => {
                if let Some(p) = &mut self.branch_state.pop {
                    p.untracked = on;
                }
                Vec::new()
            }
            PopMsg::StashPush { generation } => self.stash_push(generation),
            PopMsg::StashDone(verb, end) => self.stash_done(verb, end),
        }
    }

    pub(super) fn pop_key(&mut self, key: Key) -> Vec<Effect> {
        if self
            .branch_state
            .pop
            .as_ref()
            .is_some_and(|p| p.row_menu.is_some())
        {
            let items = self.branch_state.row_menu_items();
            return match self.menu_nav.key(key, &items) {
                Outcome::Act(act) => self.row_act(act),
                Outcome::Close => {
                    self.pop_escape();
                    Vec::new()
                }
                Outcome::Stay => Vec::new(),
            };
        }
        let (Some(p), Some(doc)) = (
            &mut self.branch_state.pop,
            self.branch_state.branches.get().cloned(),
        ) else {
            return Vec::new();
        };
        if p.tab != PopTab::Branches {
            return Vec::new();
        }
        match key {
            Key::Up | Key::Down => {
                if let Some(ix) = moved(&p.rows, p.cursor, key == Key::Down) {
                    p.cursor = ix;
                }
                Vec::new()
            }
            Key::Enter => {
                let Some(row) = settle(&p.rows, p.cursor).map(|ix| p.rows[ix].clone()) else {
                    return Vec::new();
                };
                let pick = match row {
                    PopRow::Local(i) => doc.cards.get(i).map(|c| Pick::Local(c.name.clone())),
                    PopRow::Remote(i) => doc.remotes.get(i).map(|r| Pick::Remote(r.name.clone())),
                    PopRow::CreateTask(n) => Some(Pick::CreateTask(n)),
                    PopRow::CreateOrphan(n) => Some(Pick::CreateOrphan(n)),
                    PopRow::Head(_) => None,
                };
                let Some(pick) = pick else {
                    return Vec::new();
                };
                let latest = self.latest();
                self.pop_pick(latest, pick, None)
            }
            _ => Vec::new(),
        }
    }

    fn pop_pick(&mut self, generation: u64, pick: Pick, at: Option<(f32, f32)>) -> Vec<Effect> {
        if let Some(p) = &mut self.branch_state.pop {
            p.notice = None;
        }
        let latest = self.latest();
        let fresh = generation == latest && self.branch_state.branches.live(latest).is_some();
        let by_name = matches!(pick, Pick::Local(_) | Pick::Remote(_));
        let doc = self
            .branch_state
            .branches
            .get()
            .cloned()
            .filter(|_| fresh || by_name);
        let (Some(doc), Some(snap)) = (doc, self.snapshot.clone()) else {
            self.pop_notice(STALE);
            return Vec::new();
        };
        let generation = latest;
        if self.pending.is_some() {
            self.pop_notice(BUSY);
            return Vec::new();
        }
        let allowed = self.policy().allowed(&snap);
        match pick {
            Pick::Local(name) => {
                if !doc.cards.iter().any(|c| c.name == name) {
                    self.pop_notice(STALE);
                    return Vec::new();
                }
                let current = on_branch(&snap, &name);
                self.switch(generation, &snap, &allowed, name, current)
            }
            Pick::Remote(name) => {
                let Some(remote) = doc.remotes.iter().find(|r| r.name == name) else {
                    self.pop_notice(STALE);
                    return Vec::new();
                };
                let local = doc.cards.iter().find(|c| c.name == remote.local);
                if let Some(card) = local {
                    let current = on_branch(&snap, &card.name);
                    return self.switch(generation, &snap, &allowed, card.name.clone(), current);
                }
                let what = "Check out";
                if let Some(why) = branch_refusal(what, &snap, &allowed, &[Op::CreateBranchForTask])
                {
                    self.pop_notice(why);
                    return Vec::new();
                }
                let req = OpRequest::CreateBranchForTask {
                    name: remote.local.clone(),
                    from: Some(remote.name.clone()),
                };
                self.run_primary(generation, req)
            }
            Pick::CreateOrphan(name) => {
                if new_name(&doc, &name).is_none() {
                    self.pop_notice(format!("{name} is not a new branch name"));
                    return Vec::new();
                }
                if let Some(why) =
                    branch_refusal("Create", &snap, &allowed, &[Op::CreateBranchForTask])
                {
                    self.pop_notice(why);
                    return Vec::new();
                }
                let from = self.branch_state.pop.as_ref().and_then(|p| p.from.clone());
                let req = OpRequest::CreateBranchForTask { name, from };
                self.run_primary(generation, req)
            }
            Pick::CreateTask(name) => {
                if new_name(&doc, &name).is_none() {
                    self.pop_notice(format!("{name} is not a new branch name"));
                    return Vec::new();
                }
                if let Some(why) = attach_refusal(&doc) {
                    self.pop_notice(why);
                    return Vec::new();
                }
                if let Some(why) =
                    branch_refusal("Create", &snap, &allowed, &[Op::CreateBranchForTask])
                {
                    self.pop_notice(why);
                    return Vec::new();
                }
                self.menu = None;
                self.menu_nav = Nav::default();
                self.branch_state.attach_menu = Some(AttachMenu {
                    generation,
                    branch: name,
                    at,
                    create: true,
                    from: self.branch_state.pop.as_ref().and_then(|p| p.from.clone()),
                });
                Vec::new()
            }
        }
    }

    fn switch(
        &mut self,
        generation: u64,
        snap: &Snapshot,
        allowed: &[Op],
        name: String,
        current: bool,
    ) -> Vec<Effect> {
        if current {
            self.pop_close();
            return Vec::new();
        }
        let ops = [Op::SwitchBranch, Op::Checkout];
        if let Some(why) = branch_refusal("Switch", snap, allowed, &ops) {
            self.pop_notice(why);
            return Vec::new();
        }
        let req = if allowed.contains(&Op::SwitchBranch) {
            OpRequest::SwitchBranch { name }
        } else {
            OpRequest::Checkout { target: name }
        };
        self.run_primary(generation, req)
    }

    pub(super) fn create_for_task(
        &mut self,
        generation: u64,
        (name, from): (String, Option<String>),
        task: TaskId,
    ) -> Vec<Effect> {
        let latest = self.latest();
        let doc = self.branch_state.branches.live(latest).cloned();
        let (Some(doc), Some(snap)) = (doc.filter(|_| generation == latest), self.snapshot.clone())
        else {
            self.pop_notice(STALE);
            return Vec::new();
        };
        if new_name(&doc, &name).is_none() {
            self.pop_notice(format!("{name} is not a new branch name"));
            return Vec::new();
        }
        if self.pending.is_some() {
            self.pop_notice(BUSY);
            return Vec::new();
        }
        let allowed = self.policy().allowed(&snap);
        if let Some(why) = branch_refusal("Create", &snap, &allowed, &[Op::CreateBranchForTask]) {
            self.pop_notice(why);
            return Vec::new();
        }
        self.branch_state.then_attach = Some((name.clone(), task));
        self.run_primary(generation, OpRequest::CreateBranchForTask { name, from })
    }

    pub(super) fn branch_end(&mut self, p: &Pending, end: &OpEnd) -> Vec<Effect> {
        if !matches!(
            p.op,
            Op::SwitchBranch | Op::Checkout | Op::CreateBranchForTask
        ) {
            return Vec::new();
        }
        let attach = if p.op == Op::CreateBranchForTask {
            self.branch_state.then_attach.take()
        } else {
            None
        };
        match end {
            OpEnd::Done | OpEnd::Skipped(_) => {
                self.pop_close();
                let make = |(branch, task)| Effect::Attach { branch, task };
                attach.map(make).into_iter().collect()
            }
            OpEnd::Failed(card) => {
                self.branch_state.pop_outcome(first_line(card));
                Vec::new()
            }
            OpEnd::Stale => {
                self.branch_state.pop_outcome(STALE);
                Vec::new()
            }
            OpEnd::Conflicted(n) => {
                self.branch_state
                    .pop_outcome(format!("stopped on a conflict: {n} file(s)"));
                Vec::new()
            }
        }
    }

    fn row_menu(
        &mut self,
        generation: u64,
        name: String,
        remote: bool,
        at: (f32, f32),
    ) -> Vec<Effect> {
        let latest = self.latest();
        let known = self.branch_state.branches.live(latest).is_some_and(|d| {
            generation == latest
                && if remote {
                    d.remotes.iter().any(|r| r.name == name)
                } else {
                    d.cards.iter().any(|c| c.name == name)
                }
        });
        if !known {
            self.pop_notice(STALE);
            return Vec::new();
        }
        self.menu_nav = Nav::default();
        if let Some(p) = &mut self.branch_state.pop {
            p.notice = None;
            p.row_menu = Some(RowMenu {
                generation,
                name,
                remote,
                at,
            });
        }
        Vec::new()
    }

    fn row_act(&mut self, act: RowAct) -> Vec<Effect> {
        let Some(menu) = self
            .branch_state
            .pop
            .as_mut()
            .and_then(|p| p.row_menu.take())
        else {
            return Vec::new();
        };
        self.menu_nav = Nav::default();
        match act {
            RowAct::Copy => vec![Effect::CopyText(menu.name)],
            RowAct::Attach if !menu.remote => {
                self.orphan_attach(menu.generation, menu.name, Some(menu.at))
            }
            RowAct::Delete if !menu.remote => self.delete_branch(menu.generation, menu.name),
            RowAct::Attach | RowAct::Delete => Vec::new(),
        }
    }

    fn delete_branch(&mut self, generation: u64, name: String) -> Vec<Effect> {
        let latest = self.latest();
        let doc = self.branch_state.branches.live(latest).cloned();
        let Some(doc) = doc.filter(|_| generation == latest) else {
            self.pop_notice(STALE);
            return Vec::new();
        };
        let card = doc.cards.iter().find(|c| c.name == name && c.offer_delete);
        let Some(card) = card.filter(|_| self.allowed().contains(&Op::DeleteBranch)) else {
            self.pop_notice(format!("{name} cannot be deleted now"));
            return Vec::new();
        };
        if self.pending.is_some() {
            self.pop_notice(BUSY);
            return Vec::new();
        }
        let oid = card.oid.clone();
        self.op(OpRequest::DeleteMergedBranch { name, oid })
    }
}

impl BranchState {
    pub(crate) fn pop_cursor(&self) -> Option<usize> {
        settle(self.pop_rows(), self.pop.as_ref()?.cursor)
    }
}

impl BranchState {
    pub(crate) fn popover(&self) -> Option<&Popover> {
        self.pop.as_ref()
    }

    pub(crate) fn pop_rows(&self) -> &[PopRow] {
        self.pop.as_ref().map_or(&[], |p| &p.rows)
    }

    pub(super) fn pop_rebuild(&mut self) {
        let rows = match (&self.pop, self.branches.get()) {
            (Some(p), Some(doc)) => pop_rows(doc, &p.query),
            _ => Vec::new(),
        };
        if let Some(p) = &mut self.pop {
            p.rows = rows;
        }
    }

    pub(crate) fn row_menu_items(&self) -> Vec<Item<RowAct, ()>> {
        let Some(menu) = self.pop.as_ref().and_then(|p| p.row_menu.as_ref()) else {
            return Vec::new();
        };
        let doc = self.branches.get();
        let card = doc.and_then(|d| d.cards.iter().find(|c| c.name == menu.name));
        let mut items = Vec::new();
        if let Some(c) = card.filter(|_| !menu.remote) {
            if c.offer_attach {
                items.push(Item::act("Attach to task…", RowAct::Attach));
            }
            if c.offer_delete {
                items.push(Item::act("Delete", RowAct::Delete).danger());
            }
        }
        items.push(Item::act("Copy name", RowAct::Copy));
        items
    }

    pub(super) fn pop_outcome(&mut self, text: impl Into<String>) {
        if let Some(p) = &mut self.pop {
            let text = text.into();
            p.notice = Some(PopNotice {
                at: None,
                neutral: is_neutral(&text),
                text,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{self, at, kinds, linear, on_feature, remote};
    use super::super::{Gen, Msg};
    use super::*;
    use mono_git::state::HeadState;

    fn model() -> RepoModel {
        on_feature(linear(None))
    }

    fn open() -> RepoModel {
        let mut m = model();
        m.update(Msg::Pop(PopMsg::Toggle));
        m
    }

    fn pop(m: &mut RepoModel, msg: PopMsg) -> Vec<Effect> {
        m.update(Msg::Pop(msg))
    }

    fn pick(m: &mut RepoModel, generation: u64, pick: Pick) -> Vec<Effect> {
        pop(
            m,
            PopMsg::Pick {
                generation,
                pick,
                at: None,
            },
        )
    }

    fn request(fx: &[Effect]) -> Option<&OpRequest> {
        match fx {
            [Effect::PanelOp(_, _, req)] => Some(req),
            _ => None,
        }
    }

    fn notice(m: &RepoModel) -> Option<&str> {
        m.branch_state
            .popover()?
            .notice
            .as_ref()
            .map(|n| n.text.as_str())
    }

    fn move_to(m: &mut RepoModel, head: HeadState) {
        let mut s = (*at(2)).clone();
        s.head = head;
        m.update(Msg::Changed(Arc::new(s)));
        let doc = (**m.branch_state.branches.get().unwrap()).clone();
        m.update(Msg::Branches(2, Ok(Arc::new(doc))));
    }

    fn names(doc: &BranchDoc, rows: &[PopRow]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                PopRow::Head(t) => format!("# {t}"),
                PopRow::Local(i) => doc.cards[*i].name.clone(),
                PopRow::Remote(i) => doc.remotes[*i].name.clone(),
                PopRow::CreateTask(n) => format!("task {n}"),
                PopRow::CreateOrphan(n) => format!("orphan {n}"),
            })
            .collect()
    }

    #[test]
    fn new_branch_names_are_checked_before_git_has_the_last_word() {
        for ok in ["fresh", "feat/x", "fix-1", "a.b", "ENG-1/fix"] {
            assert!(valid_new_name(ok), "{ok}");
        }
        let bad = [
            "", "@", "-x", "/x", ".x", "x/", "x.", "x.lock", "a..b", "a//b", "a@{b", "a b", "a~b",
            "a^b", "a:b", "a?b", "a*b", "a[b", "a\\b", "a\tb",
        ];
        for name in bad {
            assert!(!valid_new_name(name), "{name:?}");
        }
    }

    #[test]
    fn an_empty_query_lists_the_current_branch_first_then_remotes() {
        let m = model();
        let doc = m.branch_state.branches.get().unwrap();
        let rows = pop_rows(doc, "");
        let want = [
            "# Local branches",
            "feat/x",
            "old",
            "# Remote branches",
            "origin/feature/login",
            "origin/old",
        ];
        assert_eq!(names(doc, &rows), want);
        assert_eq!(pop_rows(doc, "  "), rows, "blanks are no query");
    }

    #[test]
    fn typing_filters_both_lists_and_offers_a_new_name() {
        let m = model();
        let doc = m.branch_state.branches.get().unwrap();
        let got = names(doc, &pop_rows(doc, "old"));
        assert_eq!(
            got,
            ["# Local branches", "old", "# Remote branches", "origin/old"]
        );
        let got = names(doc, &pop_rows(doc, "feat"));
        let want = [
            "# Local branches",
            "feat/x",
            "# Remote branches",
            "origin/feature/login",
        ];
        assert_eq!(got[..4], want);
        assert_eq!(got[4..], ["task feat", "orphan feat"]);
        let got = names(doc, &pop_rows(doc, "zzz"));
        assert_eq!(got, ["task zzz", "orphan zzz"]);
        assert!(
            pop_rows(doc, "old")
                .iter()
                .all(|r| !matches!(r, PopRow::CreateTask(_)))
        );
        assert!(pop_rows(doc, "a b").is_empty());
        let taken = names(doc, &pop_rows(doc, "feature/login"));
        assert!(taken.iter().all(|n| !n.starts_with("task")), "{taken:?}");
        assert_eq!(new_name(doc, " fresh "), Some("fresh".into()));
        assert_eq!(new_name(doc, "origin/old"), None);
    }

    #[test]
    fn the_cursor_skips_titles_and_wraps() {
        let m = model();
        let doc = m.branch_state.branches.get().unwrap();
        let rows = pop_rows(doc, "");
        assert_eq!(settle(&rows, 0), Some(1), "the first title is skipped");
        assert_eq!(settle(&rows, 3), Some(4), "so is a title in the middle");
        assert_eq!(settle(&rows, 99), Some(5), "past the end is the last row");
        assert_eq!(moved(&rows, 1, true), Some(2));
        assert_eq!(moved(&rows, 2, true), Some(4));
        assert_eq!(moved(&rows, 5, true), Some(1), "wraps down");
        assert_eq!(moved(&rows, 1, false), Some(5), "wraps up");
        assert_eq!(settle(&[PopRow::Head("x")], 0), None);
        assert_eq!(moved(&[], 0, true), None);
    }

    #[test]
    fn opening_reads_the_stashes_and_focuses_the_box_and_a_second_press_closes() {
        let mut m = model();
        assert!(m.branch_state.popover().is_none() && !m.takes_keys());
        let fx = pop(&mut m, PopMsg::Toggle);
        assert_eq!(kinds(&fx), ["focus", "stashes"]);
        assert!(matches!(fx[1], Effect::LoadStashes(1)));
        assert!(m.takes_keys());
        assert_eq!(m.branch_state.popover().unwrap().tab, PopTab::Branches);
        assert!(pop(&mut m, PopMsg::Toggle).is_empty());
        assert!(m.branch_state.popover().is_none() && !m.takes_keys());
        pop(&mut m, PopMsg::Toggle);
        pop(&mut m, PopMsg::Close);
        assert!(m.branch_state.popover().is_none());
        let mut bare = RepoModel::default();
        assert!(pop(&mut bare, PopMsg::Toggle).is_empty());
        assert!(bare.branch_state.popover().is_none());
    }

    #[test]
    fn opening_closes_the_pickers_and_the_ci_panel() {
        let mut m = model();
        m.menu_nav = Nav::default();
        m.remote.ci_open = true;
        pop(&mut m, PopMsg::Toggle);
        assert!(m.menu.is_none() && m.branch_state.attach_menu().is_none() && !m.remote.ci_open);
    }

    #[test]
    fn escape_closes_the_row_menu_then_the_task_menu_then_the_popover() {
        let mut m = open();
        let ask = PopMsg::RowMenu {
            generation: 1,
            name: "old".into(),
            remote: false,
            at: (1.0, 2.0),
        };
        pop(&mut m, ask);
        assert!(m.branch_state.popover().unwrap().row_menu.is_some());
        assert!(m.update(Msg::Escape).is_empty());
        let p = m.branch_state.popover().unwrap();
        assert!(p.row_menu.is_none(), "the menu goes first");
        m.update(Msg::Escape);
        assert!(m.branch_state.popover().is_none(), "then the popover");
        pop(&mut m, PopMsg::Toggle);
        pick(&mut m, 1, Pick::CreateTask("fresh".into()));
        assert!(m.branch_state.attach_menu().is_some());
        m.update(Msg::Escape);
        assert!(m.branch_state.attach_menu().is_none() && m.branch_state.popover().is_some());
        m.update(Msg::Escape);
        assert!(m.branch_state.popover().is_none());
    }

    #[test]
    fn typing_resets_the_cursor_and_the_tabs_clear_the_line() {
        let mut m = open();
        m.update(Msg::MenuKey(Key::Down));
        assert_eq!(m.branch_state.pop_cursor(), Some(2));
        pop(&mut m, PopMsg::Query("old".into()));
        assert_eq!(m.branch_state.popover().unwrap().query, "old");
        assert_eq!(
            m.branch_state.pop_cursor(),
            Some(1),
            "back on the first row"
        );
        pick(&mut m, 0, Pick::Local("gone".into()));
        assert!(notice(&m).is_some());
        pop(&mut m, PopMsg::Tab(PopTab::Stashes));
        let p = m.branch_state.popover().unwrap();
        assert_eq!((p.tab, p.notice.clone()), (PopTab::Stashes, None));
        assert!(m.on_stashes());
    }

    #[test]
    fn arrows_move_the_cursor_over_rows_and_enter_switches() {
        let mut m = open();
        assert_eq!(m.branch_state.pop_cursor(), Some(1));
        m.update(Msg::MenuKey(Key::Down));
        assert_eq!(m.branch_state.pop_cursor(), Some(2));
        m.update(Msg::MenuKey(Key::Up));
        m.update(Msg::MenuKey(Key::Up));
        assert_eq!(
            m.branch_state.pop_cursor(),
            Some(5),
            "wrapped to the last remote"
        );
        m.update(Msg::MenuKey(Key::Left));
        assert_eq!(m.branch_state.pop_cursor(), Some(5));
        pop(&mut m, PopMsg::Query("old".into()));
        let fx = m.update(Msg::MenuKey(Key::Enter));
        assert_eq!(
            request(&fx),
            Some(&OpRequest::SwitchBranch { name: "old".into() })
        );
    }

    #[test]
    fn a_press_on_a_local_row_switches_through_allowed_and_locks() {
        let mut m = open();
        let fx = pick(&mut m, 1, Pick::Local("old".into()));
        assert_eq!(
            request(&fx),
            Some(&OpRequest::SwitchBranch { name: "old".into() })
        );
        assert!(m.pending.is_some());
        let again = pick(&mut m, 1, Pick::Local("old".into()));
        assert!(again.is_empty());
        assert_eq!(notice(&m), Some(BUSY));
    }

    #[test]
    fn the_current_branch_needs_nothing_and_closes() {
        let mut m = open();
        assert!(pick(&mut m, 1, Pick::Local("feat/x".into())).is_empty());
        assert!(m.branch_state.popover().is_none() && m.pending.is_none());
    }

    #[test]
    fn a_pick_for_a_gone_branch_or_a_create_from_an_older_frame_is_refused() {
        let mut m = open();
        assert!(pick(&mut m, 1, Pick::Local("gone".into())).is_empty());
        assert_eq!(notice(&m), Some(STALE));
        assert!(pick(&mut m, 1, Pick::Remote("origin/gone".into())).is_empty());
        assert_eq!(notice(&m), Some(STALE));
        m.update(Msg::Changed(at(2)));
        assert!(pick(&mut m, 1, Pick::CreateOrphan("loose".into())).is_empty());
        assert_eq!(notice(&m), Some(STALE), "a create needs the latest list");
        assert!(m.pending.is_none());
    }

    #[test]
    fn a_branch_pick_from_an_older_frame_switches_while_the_name_exists() {
        let mut m = open();
        for g in 2..=3 {
            m.update(Msg::Changed(at(g)));
        }
        assert!(!m.branches_live(), "the list is from generation 1");
        let fx = pick(&mut m, 0, Pick::Local("old".into()));
        assert_eq!(
            request(&fx),
            Some(&OpRequest::SwitchBranch { name: "old".into() })
        );
        assert_eq!(m.pending.as_ref().map(|p| p.generation), Some(3));
        let mut m = open();
        m.update(Msg::Changed(at(3)));
        let fx = pick(&mut m, 0, Pick::Remote("origin/feature/login".into()));
        assert!(
            matches!(request(&fx), Some(OpRequest::CreateBranchForTask { .. })),
            "{fx:?}"
        );
        let mut m = open();
        m.update(Msg::Changed(at(3)));
        let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
        doc.cards.retain(|c| c.name != "old");
        m.update(Msg::Branches(2, Ok(Arc::new(doc))));
        assert!(pick(&mut m, 0, Pick::Local("old".into())).is_empty());
        assert_eq!(notice(&m), Some(STALE), "deleted since the row was drawn");
    }

    #[test]
    fn a_refused_state_says_why_in_the_card() {
        let mut m = open();
        let rebasing = HeadState::Rebasing {
            onto: "main".into(),
            head_name: Some("feat".into()),
            step: Some(1),
            total: Some(2),
        };
        move_to(&mut m, rebasing);
        assert!(pick(&mut m, 2, Pick::Local("old".into())).is_empty());
        let why = notice(&m).unwrap();
        assert!(why.starts_with("Switch: not while rebasing"), "{why}");
        assert!(pick(&mut m, 2, Pick::CreateOrphan("fresh".into())).is_empty());
        assert!(notice(&m).unwrap().starts_with("Create: not while"));
        assert!(pick(&mut m, 2, Pick::Remote("origin/feature/login".into())).is_empty());
        assert!(notice(&m).unwrap().starts_with("Check out: not while"));
        assert!(pick(&mut m, 2, Pick::CreateTask("fresh".into())).is_empty());
        assert!(m.branch_state.attach_menu().is_none());
        assert!(m.pending.is_none());
    }

    #[test]
    fn a_detached_head_checks_a_local_branch_out_and_may_still_create() {
        let mut m = open();
        move_to(
            &mut m,
            HeadState::Detached {
                commit: "c0ffee1".into(),
            },
        );
        let fx = pick(&mut m, 2, Pick::Local("old".into()));
        assert_eq!(
            request(&fx),
            Some(&OpRequest::Checkout {
                target: "old".into()
            })
        );
        m.pending = None;
        let fx = pick(&mut m, 2, Pick::CreateOrphan("fresh".into()));
        let make = OpRequest::CreateBranchForTask {
            name: "fresh".into(),
            from: None,
        };
        assert_eq!(request(&fx), Some(&make));
    }

    #[test]
    fn a_remote_row_makes_a_tracking_branch_or_switches_to_the_local_one() {
        let mut m = open();
        let fx = pick(&mut m, 1, Pick::Remote("origin/feature/login".into()));
        let want = OpRequest::CreateBranchForTask {
            name: "feature/login".into(),
            from: Some("origin/feature/login".into()),
        };
        assert_eq!(request(&fx), Some(&want));
        m.pending = None;
        let fx = pick(&mut m, 1, Pick::Remote("origin/old".into()));
        let want = OpRequest::SwitchBranch { name: "old".into() };
        assert_eq!(request(&fx), Some(&want), "old exists: switch to it");
    }

    #[test]
    fn a_remote_row_of_the_current_branch_only_closes() {
        let mut m = open();
        let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
        doc.remotes.push(remote("origin/feat/x"));
        m.branch_state.branches = Gen::default();
        m.update(Msg::Branches(1, Ok(Arc::new(doc))));
        assert!(pick(&mut m, 1, Pick::Remote("origin/feat/x".into())).is_empty());
        assert!(m.branch_state.popover().is_none());
    }

    #[test]
    fn create_orphan_makes_a_plain_branch_and_checks_the_name() {
        let mut m = open();
        let fx = pick(&mut m, 1, Pick::CreateOrphan("fresh".into()));
        let want = OpRequest::CreateBranchForTask {
            name: "fresh".into(),
            from: None,
        };
        assert_eq!(request(&fx), Some(&want));
        assert!(m.branch_state.then_attach.is_none(), "no task owns it");
        m.pending = None;
        for name in ["old", "a b", "origin/old"] {
            assert!(pick(&mut m, 1, Pick::CreateOrphan(name.into())).is_empty());
            let why = notice(&m).unwrap();
            assert!(why.ends_with("is not a new branch name"), "{why}");
        }
    }

    #[test]
    fn create_for_task_opens_the_task_menu_then_creates_and_attaches() {
        let mut m = open();
        pop(&mut m, PopMsg::Query("fresh".into()));
        let fx = m.update(Msg::MenuKey(Key::Enter));
        assert!(fx.is_empty());
        let menu = m.branch_state.attach_menu().unwrap();
        assert!(menu.create && menu.at.is_none());
        assert_eq!((menu.generation, menu.branch.as_str()), (1, "fresh"));
        assert_eq!(
            m.branch_state.attach_items().len(),
            1,
            "the newest root tasks"
        );
        let task = m.branch_state.branches.get().unwrap().roots[0].id;
        let fx = m.update(Msg::AttachPick(
            crate::views::repo::model::AttachChoice::Task(task),
        ));
        let want = OpRequest::CreateBranchForTask {
            name: "fresh".into(),
            from: None,
        };
        assert_eq!(request(&fx), Some(&want));
        assert_eq!(m.branch_state.then_attach, Some(("fresh".into(), task)));
        let fx = m.update(Msg::PanelEnd(OpEnd::Done));
        assert!(matches!(
            fx.as_slice(),
            [Effect::Attach { branch, task: t, .. }] if branch == "fresh" && *t == task
        ));
        assert!(m.branch_state.popover().is_none() && m.branch_state.then_attach.is_none());
    }

    #[test]
    fn a_failed_create_for_task_keeps_the_card_and_attaches_nothing() {
        let mut m = open();
        let task = m.branch_state.branches.get().unwrap().roots[0].id;
        pick(&mut m, 1, Pick::CreateTask("fresh".into()));
        m.update(Msg::AttachPick(
            crate::views::repo::model::AttachChoice::Task(task),
        ));
        let card = ErrorCard::plain("CreateBranchForTask failed", "exit 128: fatal: bad ref");
        let fx = m.update(Msg::PanelEnd(OpEnd::Failed(card)));
        assert!(fx.is_empty() && m.branch_state.then_attach.is_none());
        assert!(m.branch_state.popover().is_some());
        assert_eq!(
            notice(&m),
            Some("CreateBranchForTask failed: exit 128: fatal: bad ref")
        );
        assert_eq!(m.errors.len(), 1);
    }

    #[test]
    fn the_task_menu_needs_a_store_a_registered_project_and_a_live_frame() {
        let mut m = open();
        let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
        doc.no_store = true;
        m.branch_state.branches = Gen::default();
        m.update(Msg::Branches(1, Ok(Arc::new(doc.clone()))));
        pick(&mut m, 1, Pick::CreateTask("fresh".into()));
        assert!(m.branch_state.attach_menu().is_none());
        assert_eq!(notice(&m), Some("no task store: tasks cannot be read"));
        doc.no_store = false;
        doc.registered = false;
        m.branch_state.branches = Gen::default();
        m.update(Msg::Branches(1, Ok(Arc::new(doc))));
        pick(&mut m, 1, Pick::CreateTask("fresh".into()));
        assert!(notice(&m).unwrap().starts_with("register this project"));
        pick(&mut m, 1, Pick::CreateTask("old".into()));
        assert!(notice(&m).unwrap().ends_with("is not a new branch name"));
    }

    #[test]
    fn a_task_pick_after_the_snapshot_moved_creates_nothing() {
        let mut m = open();
        let task = m.branch_state.branches.get().unwrap().roots[0].id;
        pick(&mut m, 1, Pick::CreateTask("fresh".into()));
        m.update(Msg::Changed(at(2)));
        assert!(
            m.branch_state.attach_menu().is_none(),
            "the menu goes with its snapshot"
        );
        let fx = m.create_for_task(1, ("fresh".into(), None), task);
        assert!(fx.is_empty() && m.branch_state.then_attach.is_none());
        assert_eq!(notice(&m), Some(STALE));
        let doc = (**m.branch_state.branches.get().unwrap()).clone();
        m.update(Msg::Branches(2, Ok(Arc::new(doc))));
        assert!(m.create_for_task(2, ("old".into(), None), task).is_empty());
        assert!(notice(&m).unwrap().ends_with("is not a new branch name"));
        m.pending = Some(Pending::stash(2));
        assert!(
            m.create_for_task(2, ("fresh".into(), None), task)
                .is_empty()
        );
        assert_eq!(notice(&m), Some(BUSY));
        m.pending = None;
        let rebasing = HeadState::Merging {
            into: "main".into(),
        };
        move_to(&mut m, rebasing);
        assert!(
            m.create_for_task(3, ("fresh".into(), None), task)
                .is_empty()
        );
        m.update(Msg::Changed(at(3)));
    }

    #[test]
    fn a_switch_that_ends_closes_and_a_stale_or_conflicted_one_says_so() {
        let mut m = open();
        pick(&mut m, 1, Pick::Local("old".into()));
        assert!(m.update(Msg::PanelEnd(OpEnd::Done)).is_empty());
        assert!(m.branch_state.popover().is_none());
        let mut m = open();
        pick(&mut m, 1, Pick::Local("old".into()));
        m.update(Msg::PanelEnd(OpEnd::Stale));
        assert_eq!(notice(&m), Some(STALE));
        m.pending = None;
        pick(&mut m, 1, Pick::Local("old".into()));
        m.update(Msg::PanelEnd(OpEnd::Conflicted(2)));
        assert_eq!(notice(&m), Some("stopped on a conflict: 2 file(s)"));
        assert!(m.branch_state.popover().is_some());
    }

    #[test]
    fn other_ops_ending_leave_the_popover_alone() {
        let mut m = open();
        m.pending = Some(Pending::stash(1));
        assert!(m.update(Msg::PanelEnd(OpEnd::Done)).is_empty());
        assert!(
            m.branch_state.popover().is_some(),
            "a stash op is not a branch op"
        );
    }

    fn items(m: &RepoModel) -> Vec<String> {
        m.branch_state
            .row_menu_items()
            .iter()
            .map(|i| match i {
                Item::Act { label, .. } => label.clone(),
                _ => "?".into(),
            })
            .collect()
    }

    fn menu_of(m: &mut RepoModel, name: &str, remote: bool) {
        let ask = PopMsg::RowMenu {
            generation: 1,
            name: name.into(),
            remote,
            at: (30.0, 40.0),
        };
        pop(m, ask);
    }

    #[test]
    fn the_row_menu_offers_attach_delete_and_copy_by_what_the_card_offers() {
        let mut m = open();
        assert!(m.branch_state.row_menu_items().is_empty());
        menu_of(&mut m, "old", false);
        assert_eq!(items(&m), ["Attach to task…", "Delete", "Copy name"]);
        let menu = m.branch_state.popover().unwrap().row_menu.clone().unwrap();
        assert_eq!((menu.name.as_str(), menu.at), ("old", (30.0, 40.0)));
        menu_of(&mut m, "feat/x", false);
        assert_eq!(items(&m), ["Copy name"]);
        menu_of(&mut m, "origin/old", true);
        assert_eq!(items(&m), ["Copy name"]);
        let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
        doc.cards[0].offer_delete = false;
        m.branch_state.branches = Gen::default();
        m.update(Msg::Branches(1, Ok(Arc::new(doc))));
        menu_of(&mut m, "old", false);
        assert_eq!(items(&m), ["Attach to task…", "Copy name"]);
        assert!(m.branch_state.row_menu_items().iter().any(|i| matches!(
            i,
            Item::Act {
                act: RowAct::Copy,
                ..
            }
        )));
    }

    #[test]
    fn a_row_menu_is_only_for_a_live_frame_and_a_known_row() {
        let mut m = open();
        for (generation, name, remote) in [(0, "old", false), (1, "gone", false), (1, "old", true)]
        {
            let ask = PopMsg::RowMenu {
                generation,
                name: name.into(),
                remote,
                at: (0.0, 0.0),
            };
            assert!(pop(&mut m, ask).is_empty());
            assert!(m.branch_state.popover().unwrap().row_menu.is_none());
            assert_eq!(notice(&m), Some(STALE));
        }
    }

    #[test]
    fn copy_name_copies_and_attach_opens_the_task_menu_at_the_press() {
        let mut m = open();
        menu_of(&mut m, "origin/old", true);
        let fx = pop(&mut m, PopMsg::RowAct(RowAct::Copy));
        assert!(matches!(fx.as_slice(), [Effect::CopyText(t)] if t == "origin/old"));
        assert!(
            m.branch_state.popover().unwrap().row_menu.is_none(),
            "the menu closed"
        );
        menu_of(&mut m, "old", false);
        assert!(pop(&mut m, PopMsg::RowAct(RowAct::Attach)).is_empty());
        let menu = m.branch_state.attach_menu().unwrap();
        assert_eq!(
            (menu.branch.as_str(), menu.at, menu.create),
            ("old", Some((30.0, 40.0)), false)
        );
        let mut m = open();
        menu_of(&mut m, "origin/old", true);
        assert!(pop(&mut m, PopMsg::RowAct(RowAct::Attach)).is_empty());
        assert!(m.branch_state.attach_menu().is_none());
        menu_of(&mut m, "origin/old", true);
        assert!(pop(&mut m, PopMsg::RowAct(RowAct::Delete)).is_empty());
        assert!(pop(&mut m, PopMsg::RowAct(RowAct::Copy)).is_empty());
    }

    #[test]
    fn the_row_menu_answers_the_keyboard() {
        let mut m = open();
        menu_of(&mut m, "old", false);
        assert!(m.takes_keys());
        m.update(Msg::MenuKey(Key::Down));
        let fx = m.update(Msg::MenuKey(Key::Enter));
        assert!(
            fx.is_empty() && m.branch_state.attach_menu().is_some(),
            "attach is first"
        );
        m.update(Msg::Escape);
        menu_of(&mut m, "old", false);
        m.update(Msg::MenuKey(Key::Down));
        m.update(Msg::MenuKey(Key::Down));
        m.update(Msg::MenuKey(Key::Down));
        let fx = m.update(Msg::MenuKey(Key::Enter));
        assert!(matches!(fx.as_slice(), [Effect::CopyText(_)]), "{fx:?}");
        menu_of(&mut m, "old", false);
        m.update(Msg::MenuKey(Key::Esc));
        assert!(m.branch_state.popover().unwrap().row_menu.is_none());
        assert!(m.branch_state.popover().is_some());
    }

    #[test]
    fn delete_needs_an_offered_card_a_live_frame_and_an_idle_model() {
        let mut m = open();
        menu_of(&mut m, "old", false);
        let fx = pop(&mut m, PopMsg::RowAct(RowAct::Delete));
        match fx.as_slice() {
            [Effect::Op(_, _, OpRequest::DeleteMergedBranch { name, oid })] => {
                assert_eq!(
                    (name.as_str(), oid.as_str()),
                    ("old", "a".repeat(40).as_str())
                );
            }
            other => panic!("{other:?}"),
        }
        let mut m = open();
        menu_of(&mut m, "old", false);
        m.pending = Some(Pending::stash(1));
        assert!(pop(&mut m, PopMsg::RowAct(RowAct::Delete)).is_empty());
        assert_eq!(notice(&m), Some(BUSY));
        let mut m = open();
        menu_of(&mut m, "old", false);
        let mut doc = (**m.branch_state.branches.get().unwrap()).clone();
        doc.cards[0].offer_delete = false;
        m.update(Msg::Branches(1, Ok(Arc::new(doc))));
        assert!(pop(&mut m, PopMsg::RowAct(RowAct::Delete)).is_empty());
        assert_eq!(notice(&m), Some("old cannot be deleted now"));
        let mut m = open();
        menu_of(&mut m, "old", false);
        m.update(Msg::Changed(at(2)));
        assert!(
            m.branch_state.popover().unwrap().row_menu.is_none(),
            "the menu went with its snapshot"
        );
        assert!(m.delete_branch(1, "old".into()).is_empty());
        assert_eq!(notice(&m), Some(STALE));
    }

    #[test]
    fn a_newer_snapshot_drops_the_line_and_the_menu_and_reads_the_stashes() {
        let mut m = open();
        menu_of(&mut m, "old", false);
        pick(&mut m, 0, Pick::Local("old".into()));
        let fx = m.update(Msg::Changed(at(2)));
        assert!(fx.iter().any(|e| matches!(e, Effect::LoadStashes(2))));
        let p = m.branch_state.popover().unwrap();
        assert!(p.notice.is_none() && p.row_menu.is_none());
        m.branch_state.pop_outcome("pop: stopped on a conflict");
        m.update(Msg::Changed(at(3)));
        assert_eq!(notice(&m), Some("pop: stopped on a conflict"));
        pop(&mut m, PopMsg::Close);
        let fx = m.update(Msg::Changed(at(4)));
        assert!(!fx.iter().any(|e| matches!(e, Effect::LoadStashes(_))));
    }

    #[test]
    fn rows_are_empty_without_a_popover_or_a_document() {
        let mut m = model();
        assert!(m.branch_state.pop_rows().is_empty() && m.branch_state.pop_cursor().is_none());
        pop(&mut m, PopMsg::Toggle);
        assert_eq!(m.branch_state.pop_rows().len(), 6);
        let (mut early, _) = fixtures::opened();
        pop(&mut early, PopMsg::Toggle);
        assert!(
            early.branch_state.pop_rows().is_empty() && early.branch_state.pop_cursor().is_none()
        );
        assert!(early.update(Msg::MenuKey(Key::Enter)).is_empty());
        assert!(early.update(Msg::MenuKey(Key::Down)).is_empty());
        let doc = (**m.branch_state.branches.get().unwrap()).clone();
        early.update(Msg::Branches(1, Ok(Arc::new(doc))));
        assert_eq!(
            early.branch_state.pop_rows().len(),
            6,
            "the cards arriving build them"
        );
    }

    #[test]
    fn a_row_pointing_past_the_cards_does_nothing() {
        let mut m = open();
        m.branch_state.pop.as_mut().unwrap().rows = vec![PopRow::Local(9)];
        assert!(m.update(Msg::MenuKey(Key::Enter)).is_empty());
        m.branch_state.pop.as_mut().unwrap().rows = vec![PopRow::Remote(9)];
        assert!(m.update(Msg::MenuKey(Key::Enter)).is_empty());
        assert!(m.pending.is_none());
    }

    #[test]
    fn enter_on_a_remote_row_picks_that_remote() {
        let mut m = open();
        let ix = m
            .branch_state
            .pop_rows()
            .iter()
            .position(|r| matches!(r, PopRow::Remote(0)))
            .unwrap();
        m.branch_state.pop.as_mut().unwrap().cursor = ix;
        let fx = m.update(Msg::MenuKey(Key::Enter));
        let doc = m.branch_state.branches.get().unwrap().clone();
        let remote = &doc.remotes[0];
        let want = if doc.cards.iter().any(|c| c.name == remote.local) {
            OpRequest::SwitchBranch {
                name: remote.local.clone(),
            }
        } else {
            OpRequest::CreateBranchForTask {
                name: remote.local.clone(),
                from: Some(remote.name.clone()),
            }
        };
        assert_eq!(request(&fx), Some(&want), "{fx:?}");
    }

    #[test]
    fn enter_on_the_stashes_tab_does_nothing() {
        let mut m = open();
        pop(&mut m, PopMsg::Tab(PopTab::Stashes));
        assert!(m.update(Msg::MenuKey(Key::Enter)).is_empty());
        assert!(m.pending.is_none());
    }

    #[test]
    fn the_box_and_the_toggle_state_live_in_the_popover() {
        let mut m = open();
        pop(&mut m, PopMsg::StashMessage("wip".into()));
        pop(&mut m, PopMsg::StashUntracked(true));
        let p = m.branch_state.popover().unwrap();
        assert_eq!((p.message.as_str(), p.untracked), ("wip", true));
        pop(&mut m, PopMsg::Close);
        pop(&mut m, PopMsg::StashMessage("x".into()));
        pop(&mut m, PopMsg::StashUntracked(false));
        pop(&mut m, PopMsg::Tab(PopTab::Stashes));
        pop(&mut m, PopMsg::Query("q".into()));
        assert!(m.branch_state.popover().is_none());
    }

    #[test]
    fn only_reports_are_neutral_and_refusals_are_not() {
        let mut m = open();
        pick(&mut m, 0, Pick::Local("gone".into()));
        assert!(
            m.branch_state
                .popover()
                .unwrap()
                .notice
                .as_ref()
                .unwrap()
                .neutral
        );
        m.branch_state.pop_outcome("nothing to stash");
        assert!(
            m.branch_state
                .popover()
                .unwrap()
                .notice
                .as_ref()
                .unwrap()
                .neutral
        );
        m.branch_state.pop_outcome("pop: stopped on a conflict");
        assert!(
            !m.branch_state
                .popover()
                .unwrap()
                .notice
                .as_ref()
                .unwrap()
                .neutral
        );
        pick(&mut m, 1, Pick::Local("zzz".into()));
        m.pending = None;
        move_to(
            &mut m,
            HeadState::Merging {
                into: "main".into(),
            },
        );
        pick(&mut m, 2, Pick::Local("old".into()));
        assert!(
            !m.branch_state
                .popover()
                .unwrap()
                .notice
                .as_ref()
                .unwrap()
                .neutral
        );
    }

    #[test]
    fn opening_ends_an_open_name_prompt_so_esc_reaches_the_popover() {
        let mut m = model();
        m.update(Msg::NewFile);
        assert!(m.explorer.prompt.is_some());
        m.explorer.confirm_delete = Some("a.txt".into());
        pop(&mut m, PopMsg::Toggle);
        assert!(m.explorer.prompt.is_none() && m.explorer.confirm_delete.is_none());
        m.update(Msg::Escape);
        assert!(m.branch_state.popover().is_none());
    }
}
