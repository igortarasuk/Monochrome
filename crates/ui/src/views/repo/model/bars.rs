use std::sync::Arc;

use mono_core::editor::find::{self, Found, Query};

use super::{Editors, Effect, RepoModel, Tab, Tabs};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BarKind {
    #[default]
    Find,
    Replace,
    GoTo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BarAct {
    Open(BarKind),
    Close,
    Query(String),
    Replacement(String),
    Line(String),
    Case(bool),
    Word(bool),
    Step { back: bool },
    Submit,
    ReplaceOne,
    ReplaceAll,
    GoTo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Focus {
    Bar(u32, BarKind),
    Editor(u32),
    Prompt,
    Popover,
    Search(super::SearchField),
    Finder,
    DiffFind,
    Comment,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Bar {
    pub kind: BarKind,
    pub query: Query,
    pub replacement: String,
    pub line: String,
    pub found: Option<(String, Arc<Found>)>,
    searching: bool,
    pub error: Option<String>,
}

impl Bar {
    pub(crate) fn live(&self, rel: &str, version: u64) -> Option<&Arc<Found>> {
        self.found
            .as_ref()
            .filter(|(r, f)| r == rel && f.version == version && f.query == self.query)
            .map(|(_, f)| f)
    }

    pub(crate) fn drawn(&self, rel: &str) -> Option<&Found> {
        self.found
            .as_ref()
            .filter(|(r, _)| r == rel)
            .map(|(_, f)| f.as_ref())
    }
}

pub(crate) fn parse_goto(text: &str) -> Option<(usize, usize)> {
    let t = text.trim();
    let (line, col) = match t.split_once([':', ',']) {
        Some((l, c)) => (l.trim(), Some(c.trim())),
        None => (t, None),
    };
    let line: usize = line.parse().ok().filter(|n| *n > 0)?;
    let col: usize = match col {
        Some(c) => c.parse().ok().filter(|n| *n > 0)?,
        None => 1,
    };
    Some((line - 1, col - 1))
}

impl RepoModel {
    pub(super) fn search(&mut self, group: u32) -> Vec<Effect> {
        let Some(rel) = self.tabs.group_file(group) else {
            return Vec::new();
        };
        let Some(doc) = self.editors.model(&rel) else {
            return Vec::new();
        };
        let version = doc.version();
        let Some(bar) = self.editors.bars.get(&group) else {
            return Vec::new();
        };
        if bar.kind == BarKind::GoTo || bar.searching || bar.live(&rel, version).is_some() {
            return Vec::new();
        }
        if bar.query.text.is_empty() {
            if let Some(bar) = self.editors.bars.get_mut(&group) {
                bar.found = None;
            }
            return Vec::new();
        }
        let job = doc.find_job(bar.query.clone());
        if let Some(bar) = self.editors.bars.get_mut(&group) {
            bar.searching = true;
        }
        vec![Effect::Find(group, rel, job)]
    }

    pub(super) fn searches_of(&mut self, rel: &str) -> Vec<Effect> {
        #[allow(
            clippy::needless_collect,
            reason = "the groups are read before searching borrows the model mutably"
        )]
        let groups: Vec<u32> = self
            .editors
            .bars
            .keys()
            .copied()
            .filter(|g| self.tabs.group_file(*g).as_deref() == Some(rel))
            .collect();
        groups.into_iter().flat_map(|g| self.search(g)).collect()
    }

    pub(super) fn found(&mut self, group: u32, rel: String, f: Arc<Found>) -> Vec<Effect> {
        let Some(bar) = self.editors.bars.get_mut(&group) else {
            return Vec::new();
        };
        bar.searching = false;
        let newer = bar
            .found
            .as_ref()
            .is_none_or(|(r, old)| *r != rel || f.version >= old.version);
        if newer {
            bar.found = Some((rel, f));
        }
        self.search(group)
    }

    pub(super) fn find_lost(&mut self, group: u32) {
        if let Some(bar) = self.editors.bars.get_mut(&group) {
            bar.searching = false;
        }
        self.error(super::ErrorCard::died());
    }

    pub(super) fn bar(&mut self, group: u32, act: BarAct) -> Vec<Effect> {
        let rel = self.tabs.group_file(group);
        match act {
            BarAct::Open(kind) => {
                let selected = rel
                    .as_deref()
                    .and_then(|r| self.editors.model(r))
                    .map(|d| d.doc().selected_text())
                    .filter(|t| !t.is_empty() && !t.contains('\n'));
                let bar = self.editors.bars.entry(group).or_default();
                bar.kind = kind;
                bar.error = None;
                if let Some(t) = selected
                    && kind != BarKind::GoTo
                {
                    bar.query.text = t;
                }
                let mut fx = vec![Effect::Focus(Focus::Bar(group, kind))];
                fx.extend(self.search(group));
                fx
            }
            BarAct::Close => {
                self.editors.bars.remove(&group);
                vec![Effect::Focus(Focus::Editor(group))]
            }
            BarAct::Query(t) => self.set_query(group, |q| q.text = t),
            BarAct::Case(on) => self.set_query(group, |q| q.case = on),
            BarAct::Word(on) => self.set_query(group, |q| q.word = on),
            BarAct::Replacement(t) => {
                if let Some(bar) = self.editors.bars.get_mut(&group) {
                    bar.replacement = t;
                }
                Vec::new()
            }
            BarAct::Line(t) => {
                if let Some(bar) = self.editors.bars.get_mut(&group) {
                    bar.line = t;
                    bar.error = None;
                }
                Vec::new()
            }
            BarAct::Step { back } => self.step(group, rel, back),
            BarAct::Submit => self.step(group, rel, false),
            BarAct::ReplaceOne | BarAct::ReplaceAll => {
                self.replace(group, rel, act == BarAct::ReplaceAll)
            }
            BarAct::GoTo => self.editors.go_to(group, rel),
        }
    }

    fn set_query(&mut self, group: u32, f: impl FnOnce(&mut Query)) -> Vec<Effect> {
        let Some(bar) = self.editors.bars.get_mut(&group) else {
            return Vec::new();
        };
        f(&mut bar.query);
        self.search(group)
    }

    fn step(&mut self, group: u32, rel: Option<String>, back: bool) -> Vec<Effect> {
        let Some(rel) = rel else {
            return Vec::new();
        };
        let Some(super::Doc::Open(m)) = self.editors.docs.get_mut(&rel) else {
            return Vec::new();
        };
        let Some(bar) = self.editors.bars.get(&group) else {
            return Vec::new();
        };
        let Some(found) = bar.live(&rel, m.version()) else {
            return self.search(group);
        };
        let sel = m.doc().selection().range();
        if let Some(i) = find::step(&found.matches, &sel, back) {
            m.select_range(found.matches[i].clone());
            let wrap = self.editors.soft_wrap;
            let view = self
                .editors
                .views
                .entry((group, rel))
                .or_insert_with(|| super::EditorView::new(wrap));
            view.reveal(m);
        }
        Vec::new()
    }

    fn replace(&mut self, group: u32, rel: Option<String>, all: bool) -> Vec<Effect> {
        let Some(rel) = rel else {
            return Vec::new();
        };
        let Some(bar) = self.editors.bars.get(&group) else {
            return Vec::new();
        };
        let with = bar.replacement.clone();
        let Some(super::Doc::Open(m)) = self.editors.docs.get_mut(&rel) else {
            return Vec::new();
        };
        let Some(found) = bar.live(&rel, m.version()).cloned() else {
            return self.search(group);
        };
        let done = if all {
            m.replace_all(&found, &with).is_some_and(|n| n > 0)
        } else {
            m.replace_one(&found, &with).is_some()
        };
        if done {
            let wrap = self.editors.soft_wrap;
            let view = self
                .editors
                .views
                .entry((group, rel.clone()))
                .or_insert_with(|| super::EditorView::new(wrap));
            view.reveal(m);
            self.tabs.pin(&Tab::File(rel.clone()));
        }
        let mut fx = self.editors.jobs(group, &rel);
        fx.extend(self.searches_of(&rel));
        fx
    }
}

impl Tabs {
    pub(super) fn group_file(&self, group: u32) -> Option<String> {
        match self.layout().group(group)?.active_tab()? {
            Tab::File(rel) => Some(rel.clone()),
            _ => None,
        }
    }
}

impl Editors {
    fn go_to(&mut self, group: u32, rel: Option<String>) -> Vec<Effect> {
        let Some(rel) = rel else {
            return Vec::new();
        };
        let Some(bar) = self.bars.get_mut(&group) else {
            return Vec::new();
        };
        let Some((line, col)) = parse_goto(&bar.line) else {
            bar.error = Some("a line number, or line:column".into());
            return Vec::new();
        };
        let Some(super::Doc::Open(m)) = self.docs.get_mut(&rel) else {
            return Vec::new();
        };
        m.go_to(line, col);
        self.bars.remove(&group);
        let wrap = self.soft_wrap;
        let view = self
            .views
            .entry((group, rel.clone()))
            .or_insert_with(|| super::EditorView::new(wrap));
        view.center(m, line);
        let mut fx = vec![Effect::Focus(Focus::Editor(group))];
        fx.extend(self.jobs(group, &rel));
        fx
    }
}

#[cfg(test)]
mod tests;
