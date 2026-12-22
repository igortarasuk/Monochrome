mod doc;
mod layout;
mod purpose;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::Arc;

use mono_core::domain::{RepoId, SkillId, Stage, Task, TaskId, TaskSource, WorkstreamId};
use mono_core::rules::branch_name;
use mono_core::rules::stage::{Evidence, can_transition};

pub(crate) use doc::{BoardDoc, Chip, TaskDoc, build};
pub(crate) use layout::{End, Layout, Seg, cell, layout};
pub(crate) use purpose::Draft;
use purpose::Saving;

use crate::views::repo::model::Gen;
use crate::widgets::menu::{self, Item, Key as MenuKey, Nav, Outcome};
use crate::widgets::tree::Expanded;

pub(crate) const PROMPT_ID: &str = "board-prompt";
pub(crate) const PURPOSE_ID: &str = "board-purpose";
pub(crate) const BRANCH_ID: &str = "board-branch";

pub(crate) const STALE: &str = "the board changed underneath, look again";
pub(crate) const SESSIONS_LATER: &str = "sessions come with M3";

pub(crate) fn stage_word(s: Stage) -> &'static str {
    match s {
        Stage::Todo => "todo",
        Stage::Doing => "doing",
        Stage::Review => "review",
        Stage::Merged => "merged",
        Stage::Deployed => "deployed",
        Stage::Verified => "verified",
    }
}

pub(crate) fn refusal(t: &TaskDoc, to: Stage) -> Option<String> {
    if t.stage == to {
        return None;
    }
    if t.parts > 0 {
        return Some(format!(
            "the stage rolls up from {} open workstreams and subtasks",
            t.parts
        ));
    }
    can_transition(t.stage, to, &Evidence::default())
        .err()
        .map(|e| e.to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum BoardAction {
    NewTask,
    NewSubtask,
    Pull,
    StartSession,
}

impl BoardAction {
    pub(crate) const ALL: [BoardAction; 4] = [
        BoardAction::NewTask,
        BoardAction::NewSubtask,
        BoardAction::Pull,
        BoardAction::StartSession,
    ];

    pub(crate) fn title(self) -> &'static str {
        match self {
            BoardAction::NewTask => "New local task",
            BoardAction::NewSubtask => "New subtask",
            BoardAction::Pull => "Pull from Linear",
            BoardAction::StartSession => "Start session",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Notice {
    pub(crate) text: String,
    pub(crate) error: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Prompt {
    pub(crate) parent: Option<TaskId>,
    pub(crate) title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BranchForm {
    pub(crate) task: TaskId,
    pub(crate) repo: RepoId,
    pub(crate) repo_name: String,
    pub(crate) name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RepoMenu {
    pub(crate) at: (f32, f32),
    pub(crate) nav: Nav,
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Reload,
    Loaded {
        generation: u64,
        seq: u64,
        result: Result<(Arc<BoardDoc>, Arc<Layout>), String>,
    },
    Folded {
        generation: u64,
        seq: u64,
        layout: Arc<Layout>,
    },
    Toggle(TaskId),
    Select(TaskId),
    PurposeEdited(String),
    SavePurpose,
    Blur,
    PurposeSaved {
        task: TaskId,
        text: String,
        result: Result<(), String>,
    },
    SetStage {
        generation: u64,
        to: Stage,
    },
    StageWritten {
        task: TaskId,
        stage: Stage,
        result: Result<Box<Task>, String>,
    },
    StagePushed {
        identifier: String,
        stage: Stage,
        result: Result<(), String>,
    },
    OpenRepoMenu {
        at: (f32, f32),
    },
    Menu(menu::Msg<RepoId>),
    MenuKey(MenuKey),
    BranchEdited(String),
    CreateBranch,
    CancelBranch,
    WorkstreamCreated {
        task: TaskId,
        result: Result<String, String>,
    },
    Chip {
        repo: RepoId,
        branch: String,
    },
    Action(BoardAction),
    PromptEdited(String),
    PromptSubmit,
    TaskCreated {
        parent: Option<TaskId>,
        result: Result<TaskId, String>,
    },
    Pulled(Result<String, String>),
    JumpRefused(String),
    MakeSkill {
        generation: u64,
        workstream: WorkstreamId,
    },
    SkillMade(Result<(RepoId, SkillId), String>),
    Dismiss,
    Escape,
}

#[derive(Clone, Debug)]
pub(crate) enum Effect {
    Load {
        generation: u64,
        seq: u64,
        expanded: Expanded<TaskId>,
    },
    Fold {
        generation: u64,
        seq: u64,
        doc: Arc<BoardDoc>,
        expanded: Expanded<TaskId>,
    },
    SavePurpose {
        task: TaskId,
        text: String,
    },
    WriteStage {
        task: TaskId,
        stage: Stage,
    },
    PushStage {
        task: Box<Task>,
        stage: Stage,
    },
    CreateTask {
        parent: Option<TaskId>,
        title: String,
    },
    CreateWorkstream {
        task: TaskId,
        repo: RepoId,
        name: String,
    },
    Pull,
    Jump {
        repo: RepoId,
        branch: String,
    },
    MakeSkill(WorkstreamId),
    ShowSkill {
        repo: RepoId,
        skill: SkillId,
    },
    Focus(&'static str),
}

#[derive(Debug, Default)]
pub(crate) struct BoardModel {
    latest: u64,
    pub(crate) doc: Gen<BoardDoc>,
    pub(crate) layout: Gen<Layout>,
    seq: u64,
    pub(crate) expanded: Expanded<TaskId>,
    pub(crate) selected: Option<TaskId>,
    pub(crate) draft: Option<Draft>,
    draft_epoch: u64,
    saves: HashMap<TaskId, Saving>,
    pub(crate) prompt: Option<Prompt>,
    pub(crate) branch: Option<BranchForm>,
    pub(crate) menu: Option<RepoMenu>,
    pub(crate) notice: Option<Notice>,
    pub(crate) refusal: Option<String>,
    pub(crate) pulling: bool,
    pub(crate) creating: bool,
    pub(crate) making: bool,
    staging: Vec<TaskId>,
    started: bool,
}

impl BoardModel {
    #[cfg(test)]
    pub(crate) fn latest(&self) -> u64 {
        self.latest
    }

    pub(crate) fn draft_epoch(&self) -> u64 {
        self.draft_epoch
    }

    pub(crate) fn started(&self) -> bool {
        self.started
    }

    pub(crate) fn selected_doc(&self) -> Option<&TaskDoc> {
        self.doc.get()?.task(&self.selected?)
    }

    fn live(&self) -> Option<Arc<BoardDoc>> {
        self.doc.live(self.latest).cloned()
    }

    pub(crate) fn available(&self, action: BoardAction) -> bool {
        match action {
            BoardAction::NewSubtask => self
                .selected
                .is_some_and(|s| self.live().is_some_and(|d| d.task(&s).is_some())),
            _ => true,
        }
    }

    pub(crate) fn menu_items(&self) -> Vec<Item<RepoId, ()>> {
        let repos = self.doc.get().map_or(&[][..], |d| d.repos.as_slice());
        if repos.is_empty() {
            return vec![
                Item::act("No registered repositories", RepoId::default())
                    .disabled("add a project first"),
            ];
        }
        repos
            .iter()
            .map(|r| Item::act(r.name.clone(), r.id))
            .collect()
    }

    fn say(&mut self, text: impl Into<String>, error: bool) {
        self.notice = Some(Notice {
            text: text.into(),
            error,
        });
    }

    fn reload(&mut self) -> Effect {
        self.started = true;
        self.latest += 1;
        Effect::Load {
            generation: self.latest,
            seq: self.seq,
            expanded: self.expanded.clone(),
        }
    }

    pub(crate) fn start(&mut self) -> Vec<Effect> {
        if self.started {
            Vec::new()
        } else {
            vec![self.reload()]
        }
    }

    fn select(&mut self, id: TaskId) -> Vec<Effect> {
        let fx = self.flush();
        if self.selected != Some(id) {
            self.selected = Some(id);
            self.refusal = None;
            self.branch = None;
            self.menu = None;
            self.draft = None;
            let purpose = self
                .doc
                .get()
                .and_then(|d| d.task(&id))
                .map(|t| t.task.purpose.clone());
            if let Some(p) = purpose {
                self.fresh_draft(id, p);
            }
        }
        self.sync_draft();
        fx
    }

    fn loaded(
        &mut self,
        generation: u64,
        seq: u64,
        result: Result<(Arc<BoardDoc>, Arc<Layout>), String>,
    ) -> Vec<Effect> {
        let (doc, laid) = match result {
            Ok(v) => v,
            Err(e) => {
                if generation == self.latest {
                    self.say(format!("board not read: {e}"), true);
                }
                return Vec::new();
            }
        };
        if !self.doc.offer_newer(generation, doc.clone()) {
            return Vec::new();
        }
        let mut fx = Vec::new();
        if seq == self.seq {
            self.layout.offer_newer(generation, laid);
        } else {
            fx.push(Effect::Fold {
                generation,
                seq: self.seq,
                doc: doc.clone(),
                expanded: self.expanded.clone(),
            });
        }
        if let Some(sel) = self.selected
            && generation == self.latest
            && doc.task(&sel).is_none()
        {
            fx.extend(self.flush());
            self.selected = None;
            self.draft = None;
            self.branch = None;
            self.menu = None;
        }
        self.sync_draft();
        fx
    }

    fn set_stage(&mut self, generation: u64, to: Stage) -> Vec<Effect> {
        let Some(id) = self.selected else {
            return Vec::new();
        };
        let doc = match self.live() {
            Some(d) if self.doc.generation() == generation => d,
            _ => {
                self.refusal = Some(STALE.into());
                return Vec::new();
            }
        };
        let Some(t) = doc.task(&id) else {
            self.refusal = Some(STALE.into());
            return Vec::new();
        };
        if t.stage == to || self.staging.contains(&id) {
            return Vec::new();
        }
        if let Some(why) = refusal(t, to) {
            self.refusal = Some(why);
            return Vec::new();
        }
        self.refusal = None;
        self.staging.push(id);
        vec![Effect::WriteStage {
            task: id,
            stage: to,
        }]
    }

    fn open_menu(&mut self, at: (f32, f32)) -> Vec<Effect> {
        let ok = self
            .selected
            .is_some_and(|s| self.live().is_some_and(|d| d.task(&s).is_some()));
        if ok {
            self.menu = Some(RepoMenu {
                at,
                nav: Nav::default(),
            });
        } else {
            self.say(STALE, true);
        }
        Vec::new()
    }

    fn pick(&mut self, repo: RepoId) -> Vec<Effect> {
        self.menu = None;
        let Some(doc) = self.live() else {
            self.say(STALE, true);
            return Vec::new();
        };
        let (Some(t), Some(r)) = (self.selected.and_then(|s| doc.task(&s)), doc.repo(repo)) else {
            self.say(STALE, true);
            return Vec::new();
        };
        self.branch = Some(BranchForm {
            task: t.task.id,
            repo,
            repo_name: r.name.clone(),
            name: branch_name::for_task(&t.task),
        });
        vec![Effect::Focus(BRANCH_ID)]
    }

    fn on_menu(&mut self, m: menu::Msg<RepoId>) -> Vec<Effect> {
        let items = self.menu_items();
        let Some(open) = &mut self.menu else {
            return Vec::new();
        };
        match m {
            menu::Msg::Act(repo) => self.pick(repo),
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
            Outcome::Act(repo) => self.pick(repo),
        }
    }

    fn create_branch(&mut self) -> Vec<Effect> {
        let Some(form) = &self.branch else {
            return Vec::new();
        };
        if self.creating {
            return Vec::new();
        }
        let name = form.name.trim().to_owned();
        if name.is_empty() {
            self.say("the branch needs a name", true);
            return Vec::new();
        }
        let live = self.live().is_some_and(|d| d.task(&form.task).is_some());
        if !live {
            self.say(STALE, true);
            return Vec::new();
        }
        self.creating = true;
        vec![Effect::CreateWorkstream {
            task: form.task,
            repo: form.repo,
            name,
        }]
    }

    fn action(&mut self, a: BoardAction) -> Vec<Effect> {
        let mut fx = self.flush();
        match a {
            BoardAction::NewTask | BoardAction::NewSubtask => {
                let parent = if a == BoardAction::NewSubtask {
                    if !self.available(a) {
                        let why = if self.selected.is_some() {
                            STALE
                        } else {
                            "select a task first"
                        };
                        self.say(why, true);
                        return fx;
                    }
                    self.selected
                } else {
                    None
                };
                self.prompt = Some(Prompt {
                    parent,
                    title: String::new(),
                });
                fx.push(Effect::Focus(PROMPT_ID));
            }
            BoardAction::Pull => {
                if !self.pulling {
                    self.pulling = true;
                    self.say("pulling from Linear…", false);
                    fx.push(Effect::Pull);
                }
            }
            BoardAction::StartSession => self.say(SESSIONS_LATER, false),
        }
        fx
    }

    fn submit(&mut self) -> Vec<Effect> {
        let Some(p) = &self.prompt else {
            return Vec::new();
        };
        let title = p.title.trim().to_owned();
        if title.is_empty() {
            self.say("the task needs a title", true);
            return Vec::new();
        }
        let parent = p.parent;
        self.prompt = None;
        vec![Effect::CreateTask { parent, title }]
    }

    fn escape(&mut self) {
        if self.menu.take().is_some() {
            return;
        }
        if self.branch.take().is_some() {
            return;
        }
        if self.prompt.take().is_some() {
            return;
        }
        self.notice = None;
    }

    fn make_skill(&mut self, generation: u64, workstream: WorkstreamId) -> Vec<Effect> {
        if self.making {
            return Vec::new();
        }
        let merged = self
            .live()
            .filter(|_| self.doc.generation() == generation)
            .is_some_and(|d| {
                d.tasks.values().any(|t| {
                    t.chips
                        .iter()
                        .any(|c| c.workstream.id == workstream && c.merged())
                })
            });
        if !merged {
            self.say(STALE, true);
            return vec![self.reload()];
        }
        self.making = true;
        vec![Effect::MakeSkill(workstream)]
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Reload => vec![self.reload()],
            Msg::Loaded {
                generation,
                seq,
                result,
            } => self.loaded(generation, seq, result),
            Msg::Folded {
                generation,
                seq,
                layout,
            } => {
                if seq == self.seq && generation == self.doc.generation() {
                    self.layout.offer_newer(generation, layout);
                }
                Vec::new()
            }
            Msg::Toggle(id) => self.toggle_row(id),
            Msg::Select(id) => self.select(id),
            Msg::PurposeEdited(text) => {
                self.edited(text);
                Vec::new()
            }
            Msg::SavePurpose | Msg::Blur => self.flush(),
            Msg::PurposeSaved { task, text, result } => self.saved(task, &text, result),
            Msg::SetStage { generation, to } => {
                let mut fx = self.flush();
                fx.extend(self.set_stage(generation, to));
                fx
            }
            Msg::StageWritten {
                task: id,
                stage,
                result,
            } => self.stage_written(id, stage, result),
            Msg::StagePushed {
                identifier,
                stage,
                result,
            } => self.stage_pushed(&identifier, stage, result),
            Msg::OpenRepoMenu { at } => {
                let mut fx = self.flush();
                fx.extend(self.open_menu(at));
                fx
            }
            Msg::Menu(m) => self.on_menu(m),
            Msg::MenuKey(k) => self.menu_key(k),
            Msg::BranchEdited(name) => {
                if let Some(f) = &mut self.branch {
                    f.name = name;
                }
                Vec::new()
            }
            Msg::CreateBranch => self.create_branch(),
            Msg::CancelBranch => {
                self.branch = None;
                Vec::new()
            }
            Msg::WorkstreamCreated { task, result } => self.workstream_created(task, result),
            Msg::Chip { repo, branch } => {
                let mut fx = self.flush();
                fx.push(Effect::Jump { repo, branch });
                fx
            }
            Msg::Action(a) => self.action(a),
            Msg::PromptEdited(t) => {
                if let Some(p) = &mut self.prompt {
                    p.title = t;
                }
                Vec::new()
            }
            Msg::PromptSubmit => self.submit(),
            Msg::TaskCreated { parent, result } => self.task_created(parent, result),
            Msg::Pulled(result) => self.pulled(result),
            Msg::JumpRefused(why) => {
                self.say(why, true);
                Vec::new()
            }
            Msg::MakeSkill {
                generation,
                workstream,
            } => self.make_skill(generation, workstream),
            Msg::SkillMade(result) => self.skill_made(result),
            Msg::Dismiss => {
                self.notice = None;
                Vec::new()
            }
            Msg::Escape => {
                self.escape();
                Vec::new()
            }
        }
    }
    fn toggle_row(&mut self, id: TaskId) -> Vec<Effect> {
        let fx = self.flush();
        self.expanded.toggle(id);
        self.seq += 1;
        let Some(doc) = self.doc.get().cloned() else {
            return fx;
        };
        let fold = Effect::Fold {
            generation: self.doc.generation(),
            seq: self.seq,
            doc,
            expanded: self.expanded.clone(),
        };
        fx.into_iter().chain([fold]).collect()
    }

    fn stage_written(
        &mut self,
        id: TaskId,
        stage: Stage,
        result: Result<Box<Task>, String>,
    ) -> Vec<Effect> {
        self.staging.retain(|t| *t != id);
        match result {
            Ok(task) => {
                let mut fx = vec![self.reload()];
                if matches!(task.source, TaskSource::Linear { .. }) {
                    fx.push(Effect::PushStage { task, stage });
                }
                fx
            }
            Err(e) => {
                self.say(format!("stage not saved: {e}"), true);
                vec![self.reload()]
            }
        }
    }

    fn stage_pushed(
        &mut self,
        identifier: &str,
        stage: Stage,
        result: Result<(), String>,
    ) -> Vec<Effect> {
        match result {
            Ok(()) => self.say(
                format!("{identifier} is {} in Linear", stage_word(stage)),
                false,
            ),
            Err(e) => self.say(
                format!("Linear kept the old state of {identifier} ({e}); the local stage stays"),
                true,
            ),
        }
        Vec::new()
    }

    fn workstream_created(&mut self, task: TaskId, result: Result<String, String>) -> Vec<Effect> {
        self.creating = false;
        match result {
            Ok(branch) => {
                if self.branch.as_ref().is_some_and(|f| f.task == task) {
                    self.branch = None;
                }
                self.say(format!("branch {branch} created"), false);
                vec![self.reload()]
            }
            Err(e) => {
                self.say(format!("no workstream: {e}"), true);
                Vec::new()
            }
        }
    }

    fn task_created(
        &mut self,
        parent: Option<TaskId>,
        result: Result<TaskId, String>,
    ) -> Vec<Effect> {
        match result {
            Ok(id) => {
                if let Some(p) = parent
                    && !self.expanded.contains(&p)
                {
                    self.expanded.toggle(p);
                    self.seq += 1;
                }
                let mut fx = self.select(id);
                fx.push(self.reload());
                fx
            }
            Err(e) => {
                self.say(format!("task not created: {e}"), true);
                Vec::new()
            }
        }
    }

    fn pulled(&mut self, result: Result<String, String>) -> Vec<Effect> {
        self.pulling = false;
        match result {
            Ok(report) => {
                self.say(report, false);
                vec![self.reload()]
            }
            Err(e) => {
                self.say(e, true);
                Vec::new()
            }
        }
    }

    fn skill_made(&mut self, result: Result<(RepoId, SkillId), String>) -> Vec<Effect> {
        self.making = false;
        match result {
            Ok((repo, skill)) => {
                self.say("skill draft made", false);
                vec![Effect::ShowSkill { repo, skill }]
            }
            Err(e) => {
                self.say(format!("no skill: {e}"), true);
                Vec::new()
            }
        }
    }
}
