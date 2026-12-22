use super::super::diff::DiffKey;
use super::changes_acts::FileAct;
use super::primary::Primary;
use super::tree::Section;
use super::{Effect, HistoryMsg, Msg, PanelAct, RepoModel, Tab};
use crate::widgets::menu::{Item, Key, Nav, Outcome};
use mono_git::state::Op;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Open,
    OpenDiff,
    File(FileAct),
    CopyPath,
    CopyRelative,
    Why,
    Primary(Primary),
    History,
    Commit,
    CommitPush,
    CommitPushMr,
    Amend,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Row { section: Section, path: String },
    More,
    Commit,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Open {
    pub target: Target,
    pub at: (f32, f32),
    pub generation: u64,
}

fn op_word(op: Op) -> &'static str {
    if op == Op::Amend { "Amend" } else { "Commit" }
}

fn row(label: &str, act: Act, why: Option<String>, danger: bool) -> Item<Act, ()> {
    Item::Act {
        label: label.to_owned(),
        enabled: why.is_none(),
        hint: why,
        act,
        danger,
        checked: false,
        icon: None,
    }
}

impl RepoModel {
    pub(super) fn open_changes_menu(&mut self, target: Target, at: (f32, f32)) -> Vec<Effect> {
        self.changes.changes_menu = Some(Open {
            target,
            at,
            generation: self.latest(),
        });
        self.menu_nav = Nav::default();
        Vec::new()
    }

    pub(crate) fn changes_items(&self, target: &Target) -> Vec<Item<Act, ()>> {
        match target {
            Target::Row { section, .. } => {
                let toggle = FileAct::toggle(*section);
                let label = if toggle == FileAct::Stage {
                    "Stage"
                } else {
                    "Unstage"
                };
                let discard = self.file_refusal(*section, FileAct::Discard);
                vec![
                    Item::act("Open", Act::Open),
                    Item::act("Open diff", Act::OpenDiff),
                    Item::Sep,
                    row(
                        label,
                        Act::File(toggle),
                        self.file_refusal(*section, toggle),
                        false,
                    ),
                    row(
                        "Discard changes…",
                        Act::File(FileAct::Discard),
                        discard,
                        true,
                    ),
                    Item::Sep,
                    Item::act("Copy path", Act::CopyPath),
                    Item::act("Copy relative path", Act::CopyRelative),
                    Item::Sep,
                    Item::act("Why did this change?", Act::Why),
                ]
            }
            Target::More => {
                let mut items: Vec<Item<Act, ()>> = Primary::ALL
                    .iter()
                    .map(|p| {
                        let why = self.snapshot.as_ref().and_then(|s| self.act_refusal(*p, s));
                        row(p.title(), Act::Primary(*p), why, false)
                    })
                    .collect();
                if !self.worktree {
                    items.push(Item::Sep);
                    items.push(Item::act("History", Act::History));
                }
                items
            }
            Target::Commit => {
                let ready = |op: Op| {
                    let p = self.panel()?;
                    let b = p.buttons.iter().find(|b| b.op == op);
                    let word = op_word(op);
                    Some(match (b, &p.explain) {
                        (Some(b), _) => b.blocked?.to_owned(),
                        (None, Some(e)) => format!("{word}: {}", e.text),
                        (None, None) => format!("{word}: not offered now"),
                    })
                };
                let commit = ready(Op::Commit);
                let snap = self.snapshot.as_deref();
                let push = commit.clone().or_else(|| self.push_refusal(snap?));
                let mut rows = vec![
                    row("Commit", Act::Commit, commit.clone(), false),
                    row("Commit & Push", Act::CommitPush, push, false),
                ];
                if self.offers_mr() {
                    let mr = commit.or_else(|| self.mr_refusal(snap?));
                    rows.push(row(
                        "Commit, Push & Create MR",
                        Act::CommitPushMr,
                        mr,
                        false,
                    ));
                }
                rows.push(Item::Sep);
                rows.push(row("Amend", Act::Amend, ready(Op::Amend), false));
                rows
            }
        }
    }

    pub(crate) fn changes_menu_items(&self) -> Option<Vec<Item<Act, ()>>> {
        self.changes
            .changes_menu
            .as_ref()
            .map(|o| self.changes_items(&o.target))
    }

    pub(super) fn changes_menu_key(&mut self, key: Key) -> Vec<Effect> {
        let Some(items) = self.changes_menu_items() else {
            return Vec::new();
        };
        match self.menu_nav.key(key, &items) {
            Outcome::Act(act) => self.changes_pick(act),
            Outcome::Close => {
                self.changes.changes_menu = None;
                self.menu_nav = Nav::default();
                Vec::new()
            }
            Outcome::Stay => Vec::new(),
        }
    }

    pub(super) fn changes_pick(&mut self, act: Act) -> Vec<Effect> {
        let Some(open) = self.changes.changes_menu.take() else {
            return Vec::new();
        };
        self.menu_nav = Nav::default();
        let g = open.generation;
        match (open.target, act) {
            (Target::More, Act::Primary(p)) => self.primary(g, p),
            (Target::More, Act::History) => {
                self.apply(Msg::History(HistoryMsg::Open { head: false }))
            }
            (Target::Row { section, path }, act) => match act {
                Act::Open => self.open_at(&path, 1),
                Act::OpenDiff => {
                    let key = DiffKey::Path { section, path };
                    self.tabs.open(Tab::Diff(key.clone()));
                    self.choose(key)
                }
                Act::File(f) => self.file_act(g, section, path, f),
                Act::CopyPath => vec![Effect::Copy(path)],
                Act::CopyRelative => vec![Effect::CopyText(path)],
                Act::Why => vec![Effect::Why(path)],
                Act::Primary(_)
                | Act::History
                | Act::Commit
                | Act::CommitPush
                | Act::CommitPushMr
                | Act::Amend => Vec::new(),
            },
            (Target::Commit, Act::Commit) => self.panel_act(g, PanelAct::Op(Op::Commit)),
            (Target::Commit, Act::CommitPush) => self.panel_act(g, PanelAct::CommitPush),
            (Target::Commit, Act::CommitPushMr) => self.panel_act(g, PanelAct::CommitPushMr),
            (Target::Commit, Act::Amend) => self.panel_act(g, PanelAct::Op(Op::Amend)),
            (Target::More | Target::Commit, _) => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests;
