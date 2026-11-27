use std::sync::Arc;

use mono_core::domain::{RepoId, SkillId};
use mono_core::line_diff::DiffLine;

use crate::views::repo::model::Gen;
use crate::views::share::{self, Card, CardMsg, Loaded, Mark};

pub(crate) const STALE: &str = "the skills changed underneath, look again";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Proposed,
    Stale,
    Current,
}

impl Status {
    pub(crate) fn of(stale: bool, proposed: bool) -> Self {
        match (proposed, stale) {
            (true, _) => Status::Proposed,
            (false, true) => Status::Stale,
            (false, false) => Status::Current,
        }
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Status::Proposed => "proposed",
            Status::Stale => "stale",
            Status::Current => "current",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SourceRow {
    pub(crate) path: String,
    pub(crate) blob: String,
    pub(crate) changed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SkillRow {
    pub(crate) id: SkillId,
    pub(crate) name: String,
    pub(crate) status: Status,
    pub(crate) proposal: bool,
    pub(crate) workstreams: Vec<String>,
    pub(crate) materialised: bool,
    pub(crate) regenerated: String,
    pub(crate) sources: Vec<SourceRow>,
    pub(crate) lines: Vec<DiffLine>,
    pub(crate) seen: String,
    pub(crate) mark: Mark,
}

impl SkillRow {
    pub(crate) fn pending(&self) -> bool {
        self.proposal || self.status == Status::Proposed
    }

    pub(crate) fn meta(&self) -> Vec<String> {
        let mut parts = Vec::new();
        if let Some(o) = &self.mark.origin {
            parts.push(o.clone());
        }
        parts.push(self.status.word().to_owned());
        if self.proposal {
            parts.push("proposal waits".into());
        }
        parts.push(if self.workstreams.is_empty() {
            "no workstream".into()
        } else {
            self.workstreams.join(", ")
        });
        let file = if self.materialised {
            "materialised"
        } else {
            "not materialised"
        };
        parts.push(file.into());
        if !self.regenerated.is_empty() {
            parts.push(format!("regenerated {}", self.regenerated));
        }
        parts
    }

    pub(crate) fn ops(&self) -> Vec<Op> {
        if self.pending() {
            return vec![Op::Accept, Op::Reject];
        }
        let mut ops = Vec::new();
        if self.status == Status::Current && !self.materialised {
            ops.push(Op::Materialise);
        }
        if self.status == Status::Stale {
            ops.push(Op::Review);
            if !self.workstreams.is_empty() {
                ops.push(Op::Regenerate);
            }
        }
        if !self.mark.foreign() {
            ops.push(Op::Share);
        }
        ops.push(Op::Delete);
        ops
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SkillsDoc {
    pub(crate) repo: RepoId,
    pub(crate) rows: Vec<SkillRow>,
}

impl SkillsDoc {
    pub(crate) fn row(&self, id: SkillId) -> Option<&SkillRow> {
        self.rows.iter().find(|r| r.id == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Materialise,
    Review,
    Accept,
    Reject,
    Regenerate,
    Share,
    Delete,
}

impl Op {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Op::Materialise => "Materialise",
            Op::Review => "Mark reviewed",
            Op::Accept => "Accept",
            Op::Reject => "Reject",
            Op::Regenerate => "Regenerate",
            Op::Share => "Share…",
            Op::Delete => "Delete",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Project {
    pub(crate) id: RepoId,
    pub(crate) name: String,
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
    Loaded {
        generation: u64,
        repo: RepoId,
        result: Result<Arc<SkillsDoc>, String>,
    },
    Select(SkillId),
    Act {
        generation: u64,
        id: SkillId,
        op: Op,
    },
    Done(Result<String, String>),
    Stale(RepoId),
    Show {
        repo: RepoId,
        skill: SkillId,
    },
    Dismiss,
    Previewed(SkillId, Result<Arc<Loaded>, String>),
    Card(CardMsg),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    Load {
        generation: u64,
        repo: RepoId,
    },
    Run {
        repo: RepoId,
        id: SkillId,
        op: Op,
        seen: String,
    },
    Preview {
        repo: RepoId,
        id: SkillId,
    },
    Share(share::Send),
}

#[derive(Debug, Default)]
pub(crate) struct SkillsModel {
    projects: Vec<Project>,
    repo: Option<RepoId>,
    pub(crate) doc: Gen<SkillsDoc>,
    latest: u64,
    pub(crate) selected: Option<SkillId>,
    pub(crate) notice: Option<Notice>,
    pub(crate) busy: bool,
    pub(crate) confirm: Option<SkillId>,
    pub(crate) share: Option<Card>,
    started: bool,
}

impl SkillsModel {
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

    pub(crate) fn selected_row(&self) -> Option<&SkillRow> {
        self.doc.get()?.row(self.selected?)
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
        }]
    }

    fn act(&mut self, generation: u64, id: SkillId, op: Op) -> Vec<Effect> {
        if self.busy {
            return Vec::new();
        }
        let live = self
            .doc
            .live(self.latest)
            .filter(|d| self.doc.generation() == generation && Some(d.repo) == self.repo);
        let found = live.and_then(|d| Some((d.repo, d.row(id)?)));
        let Some((repo, ops, seen)) = found.map(|(r, row)| (r, row.ops(), row.seen.clone())) else {
            self.say(STALE, true);
            return self.load();
        };
        if !ops.contains(&op) {
            return Vec::new();
        }
        if op == Op::Share {
            self.share = Some(Card::new(mono_sync::share::Item::Skill(id), repo));
            return vec![Effect::Preview { repo, id }];
        }
        if op == Op::Delete && self.confirm != Some(id) {
            self.confirm = Some(id);
            return Vec::new();
        }
        self.confirm = None;
        self.busy = true;
        vec![Effect::Run { repo, id, op, seen }]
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
                self.share = None;
                self.doc.clear();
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
                self.selected = Some(id);
                if self.confirm != Some(id) {
                    self.confirm = None;
                }
                if self
                    .share
                    .as_ref()
                    .is_some_and(|c| c.item != mono_sync::share::Item::Skill(id))
                {
                    self.share = None;
                }
                Vec::new()
            }
            Msg::Act { generation, id, op } => self.act(generation, id, op),
            Msg::Done(result) => {
                self.busy = false;
                self.share = None;
                match result {
                    Ok(text) => self.say(text, false),
                    Err(e) => self.say(e, true),
                }
                self.load()
            }
            Msg::Stale(repo) if self.started && Some(repo) == self.repo => self.load(),
            Msg::Stale(_) => Vec::new(),
            Msg::Show { repo, skill } => {
                self.started = true;
                self.repo = Some(repo);
                self.selected = Some(skill);
                self.confirm = None;
                self.doc.clear();
                self.load()
            }
            Msg::Dismiss => {
                self.notice = None;
                Vec::new()
            }
            Msg::Previewed(id, r) => {
                share::previewed(&mut self.share, &mono_sync::share::Item::Skill(id), r);
                Vec::new()
            }
            Msg::Card(m) => share::step(&mut self.share, &mut self.busy, m)
                .map(Effect::Share)
                .into_iter()
                .collect(),
        }
    }
}
