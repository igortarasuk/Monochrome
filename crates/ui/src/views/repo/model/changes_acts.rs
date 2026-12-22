use mono_git::ops::OpRequest;
use mono_git::state::{ChangeKind, HeadState, Op, Snapshot};

use super::super::diff::DiffKey;
use super::tree::{Layout, Section, TreeId};
use super::words::head_words;
use super::{Effect, RepoModel, Tab, WorkspaceTab};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileAct {
    Stage,
    Unstage,
    Discard,
}

impl FileAct {
    pub(crate) fn title(self) -> &'static str {
        match self {
            FileAct::Stage => "Stage",
            FileAct::Unstage => "Unstage",
            FileAct::Discard => "Discard",
        }
    }

    fn op(self) -> Op {
        match self {
            FileAct::Stage => Op::Stage,
            FileAct::Unstage => Op::Unstage,
            FileAct::Discard => Op::Discard,
        }
    }

    pub(crate) fn toggle(section: Section) -> Self {
        if section == Section::Staged {
            FileAct::Unstage
        } else {
            FileAct::Stage
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AllAct {
    Stage,
    Discard,
}

impl AllAct {
    pub(crate) fn title(self) -> &'static str {
        match self {
            AllAct::Stage => "Stage All Changes",
            AllAct::Discard => "Discard All Changes",
        }
    }

    fn file(self) -> FileAct {
        match self {
            AllAct::Stage => FileAct::Stage,
            AllAct::Discard => FileAct::Discard,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChangesKey {
    Toggle,
    Discard,
    Open,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiscardAsk {
    pub generation: u64,
    pub paths: Vec<String>,
    pub text: String,
    pub all: bool,
}

pub(crate) const MOVED: &str = "the changes moved underneath: look again";

fn ask_text(s: &Snapshot, paths: &[String]) -> String {
    match paths {
        [one] => {
            let name = one.rsplit('/').next().unwrap_or(one);
            let unadd = s
                .unstaged
                .iter()
                .any(|c| c.path == *one && c.kind == ChangeKind::Added);
            if s.untracked.contains(one) || unadd {
                format!("Delete {name}? This cannot be undone")
            } else {
                format!("Discard changes to {name}? This cannot be undone")
            }
        }
        many => format!("Discard {} changes? This cannot be undone", many.len()),
    }
}

const SKIPPED_SHOWN: usize = 3;

pub(super) fn skipped_text(paths: &[String]) -> String {
    let mut names = paths
        .iter()
        .take(SKIPPED_SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if paths.len() > SKIPPED_SHOWN {
        names = format!("{names} and {} more", paths.len() - SKIPPED_SHOWN);
    }
    format!("Discarded the rest; left alone, discard by hand: {names}")
}

fn head_refusal(what: &str, head: &HeadState) -> String {
    match head {
        HeadState::Detached { .. } => {
            format!("{what}: HEAD is detached; check out or create a branch first")
        }
        other => format!(
            "{what}: not while {}; finish or abort it first",
            head_words(other, |_| None)
        ),
    }
}

impl RepoModel {
    pub(super) fn file_op(&mut self, req: OpRequest) -> Vec<Effect> {
        if self.pending.is_some() {
            return Vec::new();
        }
        let generation = self.latest();
        self.run_primary(generation, req)
    }

    pub(crate) fn file_refusal(&self, section: Section, act: FileAct) -> Option<String> {
        let what = act.title();
        let Some(snap) = &self.snapshot else {
            return Some(format!("{what}: reading status…"));
        };
        if self.pending.is_some() {
            return Some(format!("{what}: an operation is running"));
        }
        if !self.allowed().contains(&act.op()) {
            return Some(head_refusal(what, &snap.head));
        }
        match (act, section) {
            (FileAct::Stage, Section::Staged) => Some("Stage: the file is staged".into()),
            (FileAct::Unstage, s) if s != Section::Staged => {
                Some("Unstage: nothing of the file is staged".into())
            }
            (FileAct::Discard, Section::Staged) => {
                Some("Discard: the change is staged; unstage it first".into())
            }
            (FileAct::Discard, Section::Conflicted) => {
                Some("Discard: the file is conflicted; resolve it first".into())
            }
            _ => None,
        }
    }

    pub(crate) fn all_paths(&self) -> Vec<String> {
        let Some(s) = &self.snapshot else {
            return Vec::new();
        };
        let conflicted = |p: &str| s.conflicted.iter().any(|c| c.path == p);
        s.unstaged
            .iter()
            .map(|c| c.path.clone())
            .chain(s.untracked.iter().cloned())
            .filter(|p| !conflicted(p))
            .collect()
    }

    pub(crate) fn all_refusal(&self, act: AllAct) -> Option<String> {
        let what = act.title();
        let file = act.file();
        if let Some(why) = self.file_refusal(Section::Unstaged, file) {
            return Some(why.replacen(file.title(), what, 1));
        }
        if self.all_paths().is_empty() {
            let left = match act {
                AllAct::Stage => "nothing to stage",
                AllAct::Discard => "nothing to discard",
            };
            return Some(format!("{what}: {left}"));
        }
        None
    }

    fn live_press(&mut self, generation: u64) -> bool {
        if generation == self.latest() && self.tree_live() {
            return true;
        }
        self.set_notice(MOVED);
        false
    }

    pub(super) fn file_act(
        &mut self,
        generation: u64,
        section: Section,
        path: String,
        act: FileAct,
    ) -> Vec<Effect> {
        if !self.live_press(generation) {
            return Vec::new();
        }
        let in_snap = self
            .snapshot
            .as_ref()
            .is_some_and(|s| super::in_snapshot(s, section, &path));
        if !in_snap {
            self.set_notice(MOVED);
            return Vec::new();
        }
        if let Some(why) = self.file_refusal(section, act) {
            self.set_notice(why);
            return Vec::new();
        }
        let paths = vec![path];
        match act {
            FileAct::Stage => self.file_op(OpRequest::Stage { paths }),
            FileAct::Unstage => self.file_op(OpRequest::Unstage { paths }),
            FileAct::Discard => {
                self.ask_discard(generation, paths, false);
                Vec::new()
            }
        }
    }

    pub(super) fn all_act(&mut self, generation: u64, act: AllAct) -> Vec<Effect> {
        if !self.live_press(generation) {
            return Vec::new();
        }
        if let Some(why) = self.all_refusal(act) {
            self.set_notice(why);
            return Vec::new();
        }
        let paths = self.all_paths();
        match act {
            AllAct::Stage => self.file_op(OpRequest::Stage { paths }),
            AllAct::Discard => {
                self.ask_discard(generation, paths, true);
                Vec::new()
            }
        }
    }

    fn ask_discard(&mut self, generation: u64, paths: Vec<String>, all: bool) {
        let Some(s) = &self.snapshot else {
            return;
        };
        let text = ask_text(s, &paths);
        self.changes.discard_ask = Some(DiscardAsk {
            generation,
            paths,
            text,
            all,
        });
    }

    pub(super) fn confirm_discard(&mut self, generation: u64, yes: bool) -> Vec<Effect> {
        let Some(ask) = self.changes.discard_ask.take() else {
            return Vec::new();
        };
        if !yes {
            return Vec::new();
        }
        if ask.generation != generation || !self.live_press(generation) {
            self.set_notice(MOVED);
            return Vec::new();
        }
        if let Some(why) = self.file_refusal(Section::Unstaged, FileAct::Discard) {
            self.set_notice(why);
            return Vec::new();
        }
        let paths = ask.paths;
        self.file_op(if ask.all {
            OpRequest::DiscardAll { paths }
        } else {
            OpRequest::Discard { paths }
        })
    }

    pub(super) fn toggle_layout(&mut self) -> Vec<Effect> {
        self.changes.changes_layout = match self.changes.changes_layout {
            Layout::Tree => Layout::List,
            Layout::List => Layout::Tree,
        };
        match &self.snapshot {
            Some(s) => vec![Effect::LoadTree(
                s.clone(),
                self.changes.collapsed.clone(),
                self.changes.changes_layout,
            )],
            None => Vec::new(),
        }
    }

    pub(crate) fn changes_takes_keys(&self) -> bool {
        self.workspace == WorkspaceTab::Changes
            && self.changes.changes_focused
            && self.changes.changes_menu.is_none()
            && self.changes.discard_ask.is_none()
    }

    pub(super) fn changes_key(&mut self, key: ChangesKey) -> Vec<Effect> {
        let Some(DiffKey::Path { section, path }) = self.diff_state.selection.clone() else {
            return Vec::new();
        };
        let generation = self.latest();
        match key {
            ChangesKey::Toggle => {
                self.file_act(generation, section, path, FileAct::toggle(section))
            }
            ChangesKey::Discard => self.file_act(generation, section, path, FileAct::Discard),
            ChangesKey::Open => {
                let key = DiffKey::Path { section, path };
                self.tabs.open(Tab::Diff(key.clone()));
                self.choose(key)
            }
        }
    }
    pub(super) fn toggle_tree(&mut self, id: TreeId) -> Vec<Effect> {
        if !self.changes.collapsed.remove(&id) {
            self.changes.collapsed.insert(id);
        }
        match self.tree.get() {
            Some(t) => vec![Effect::Refold(
                self.tree.generation(),
                t.clone(),
                self.changes.collapsed.clone(),
            )],
            None => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests;
