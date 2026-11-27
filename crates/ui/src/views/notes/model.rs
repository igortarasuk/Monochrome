use std::sync::Arc;

use mono_core::domain::{RepoId, SessionId};
use mono_core::store::notes::Source;

use crate::views::repo::model::Gen;
use crate::views::session::transcript::Laid;
use crate::views::share::{self, Card, CardMsg, Loaded, Mark};

pub(crate) const SHORT: &str = "type 3+ characters";
pub(crate) const STALE: &str = "the notes changed underneath, look again";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NoteRow {
    pub(crate) id: i64,
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) kind: String,
    pub(crate) source: Source,
    pub(crate) session: Option<SessionId>,
    pub(crate) pinned: bool,
    pub(crate) updated: String,
    pub(crate) mark: Mark,
}

impl NoteRow {
    pub(crate) fn meta(&self) -> Vec<String> {
        let first = self
            .mark
            .origin
            .clone()
            .unwrap_or_else(|| self.source.word().to_owned());
        let mut parts = vec![first];
        if self.pinned {
            parts.push("pinned".into());
        }
        parts.push(self.updated.clone());
        parts.push(preview(&self.body));
        parts
    }

    pub(crate) fn ops(&self) -> Vec<Op> {
        let pin = if self.pinned { Op::Unpin } else { Op::Pin };
        let mut ops = vec![Op::Edit, pin, Op::Copy];
        if self.session.is_some() {
            ops.push(Op::OpenSession);
        }
        if !self.mark.foreign() {
            ops.push(Op::Share);
        }
        ops.push(Op::Delete);
        ops
    }
}

pub(crate) fn preview(body: &str) -> String {
    let words: Vec<&str> = body.split_whitespace().take(24).collect();
    words.join(" ")
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Query {
    pub(crate) text: String,
    pub(crate) kind: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NotesDoc {
    pub(crate) repo: RepoId,
    pub(crate) query: Query,
    pub(crate) rows: Vec<NoteRow>,
    pub(crate) kinds: Vec<String>,
}

impl NotesDoc {
    pub(crate) fn row(&self, id: i64) -> Option<&NoteRow> {
        self.rows.iter().find(|r| r.id == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Edit,
    Pin,
    Unpin,
    Copy,
    OpenSession,
    Share,
    Delete,
}

impl Op {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Op::Edit => "Edit",
            Op::Pin => "Pin",
            Op::Unpin => "Unpin",
            Op::Copy => "Copy",
            Op::OpenSession => "Open source session",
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Draft {
    pub(crate) id: Option<i64>,
    pub(crate) title: String,
    pub(crate) kind: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Rendered {
    pub(crate) id: i64,
    pub(crate) generation: u64,
    pub(crate) cols: usize,
    pub(crate) laid: Arc<Laid>,
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Opened,
    Reload,
    Pick(RepoId),
    Search(String),
    Submit,
    Kind(Option<String>),
    Loaded {
        generation: u64,
        repo: RepoId,
        result: Result<Arc<NotesDoc>, String>,
    },
    Select(i64),
    Cols(usize),
    Rendered(Rendered),
    Act {
        generation: u64,
        id: i64,
        op: Op,
    },
    New,
    Title(String),
    DraftKind(String),
    Save(String),
    CancelEdit,
    Done(Result<String, String>),
    Dismiss,
    Previewed(i64, Result<Arc<Loaded>, String>),
    Card(CardMsg),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    Load {
        generation: u64,
        repo: RepoId,
        query: Query,
    },
    Render {
        id: i64,
        generation: u64,
        body: String,
        cols: usize,
    },
    Run {
        repo: RepoId,
        id: i64,
        op: Op,
    },
    Fill(String),
    Save {
        repo: RepoId,
        id: Option<i64>,
        title: String,
        body: String,
        kind: String,
    },
    Copy(String),
    OpenSession {
        repo: RepoId,
        session: SessionId,
    },
    Preview {
        repo: RepoId,
        id: i64,
    },
    Share(share::Send),
}

#[derive(Debug)]
pub(crate) struct NotesModel {
    projects: Vec<Project>,
    repo: Option<RepoId>,
    pub(crate) query: Query,
    pub(crate) doc: Gen<NotesDoc>,
    latest: u64,
    pub(crate) selected: Option<i64>,
    pub(crate) rendered: Option<Rendered>,
    pub(crate) cols: usize,
    pub(crate) notice: Option<Notice>,
    pub(crate) busy: bool,
    pub(crate) confirm: Option<i64>,
    pub(crate) draft: Option<Draft>,
    pub(crate) share: Option<Card>,
}

impl Default for NotesModel {
    fn default() -> Self {
        Self {
            projects: Vec::new(),
            repo: None,
            query: Query::default(),
            doc: Gen::default(),
            latest: 0,
            selected: None,
            rendered: None,
            cols: crate::views::session::transcript::DEFAULT_COLS,
            notice: None,
            busy: false,
            confirm: None,
            draft: None,
            share: None,
        }
    }
}

impl NotesModel {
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

    pub(crate) fn too_short(&self) -> bool {
        (1..=2).contains(&self.query.text.trim().chars().count())
    }

    pub(crate) fn selected_row(&self) -> Option<&NoteRow> {
        self.doc.get()?.row(self.selected?)
    }

    pub(crate) fn body(&self) -> Option<&Arc<Laid>> {
        let r = self.rendered.as_ref()?;
        (Some(r.id) == self.selected).then_some(&r.laid)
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

    fn render(&mut self) -> Vec<Effect> {
        let Some(r) = self.selected_row() else {
            return Vec::new();
        };
        let generation = self.doc.generation();
        let fresh = self
            .rendered
            .as_ref()
            .is_some_and(|x| x.id == r.id && x.cols == self.cols && x.generation == generation);
        if fresh {
            return Vec::new();
        }
        vec![Effect::Render {
            id: r.id,
            generation,
            body: r.body.clone(),
            cols: self.cols,
        }]
    }

    fn act(&mut self, generation: u64, id: i64, op: Op) -> Vec<Effect> {
        if self.busy {
            return Vec::new();
        }
        let live = self
            .doc
            .live(self.latest)
            .filter(|d| self.doc.generation() == generation && Some(d.repo) == self.repo);
        let Some((repo, row)) = live.and_then(|d| Some((d.repo, d.row(id)?.clone()))) else {
            self.say(STALE, true);
            return self.load();
        };
        if !row.ops().contains(&op) {
            return Vec::new();
        }
        match op {
            Op::Edit => {
                self.draft = Some(Draft {
                    id: Some(id),
                    title: row.title.clone(),
                    kind: row.kind.clone(),
                });
                vec![Effect::Fill(row.body)]
            }
            Op::Copy => vec![Effect::Copy(row.body)],
            Op::OpenSession => row
                .session
                .map(|session| Effect::OpenSession { repo, session })
                .into_iter()
                .collect(),
            Op::Share => {
                self.share = Some(Card::new(mono_sync::share::Item::Note(id), repo));
                vec![Effect::Preview { repo, id }]
            }
            Op::Delete if self.confirm != Some(id) => {
                self.confirm = Some(id);
                Vec::new()
            }
            Op::Pin | Op::Unpin | Op::Delete => {
                self.confirm = None;
                self.busy = true;
                vec![Effect::Run { repo, id, op }]
            }
        }
    }

    fn save(&mut self, body: String) -> Vec<Effect> {
        if self.busy {
            return Vec::new();
        }
        let (Some(repo), Some(d)) = (self.repo, self.draft.as_ref()) else {
            return Vec::new();
        };
        if body.trim().is_empty() {
            self.say("a note needs a body", true);
            return Vec::new();
        }
        self.busy = true;
        vec![Effect::Save {
            repo,
            id: d.id,
            title: d.title.clone(),
            body,
            kind: d.kind.clone(),
        }]
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Opened | Msg::Reload => self.load(),
            Msg::Pick(repo) => {
                if self.repo == Some(repo) {
                    return Vec::new();
                }
                self.repo = Some(repo);
                self.selected = None;
                self.confirm = None;
                self.draft = None;
                self.share = None;
                self.doc.clear();
                self.load()
            }
            Msg::Search(text) => {
                self.query.text = text;
                let shown = self.doc.get().is_some_and(|d| !d.query.text.is_empty());
                if self.query.text.trim().is_empty() && shown {
                    return self.load();
                }
                Vec::new()
            }
            Msg::Submit => {
                if self.too_short() {
                    return Vec::new();
                }
                self.load()
            }
            Msg::Kind(kind) => {
                if self.query.kind == kind {
                    return Vec::new();
                }
                self.query.kind = kind;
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
                        if self.doc.offer(generation, self.latest, doc) {
                            return self.render();
                        }
                    }
                    Err(e) if generation == self.latest => self.say(e, true),
                    Err(_) => {}
                }
                Vec::new()
            }
            Msg::Select(id) => {
                if self.confirm != Some(id) {
                    self.confirm = None;
                }
                if self.share_of() != Some(id) {
                    self.share = None;
                }
                self.selected = Some(id);
                self.render()
            }
            Msg::Cols(cols) => {
                if cols == self.cols || cols == 0 {
                    return Vec::new();
                }
                self.cols = cols;
                self.render()
            }
            Msg::Rendered(r) => {
                let current = r.generation == self.doc.generation() && r.cols == self.cols;
                if Some(r.id) == self.selected && current {
                    self.rendered = Some(r);
                }
                Vec::new()
            }
            Msg::Act { generation, id, op } => self.act(generation, id, op),
            Msg::New => {
                if self.repo.is_none() {
                    return Vec::new();
                }
                self.draft = Some(Draft {
                    id: None,
                    title: String::new(),
                    kind: mono_core::store::notes::DEFAULT_KIND.to_owned(),
                });
                vec![Effect::Fill(String::new())]
            }
            Msg::Title(t) => {
                if let Some(d) = self.draft.as_mut() {
                    d.title = t;
                }
                Vec::new()
            }
            Msg::DraftKind(k) => {
                if let Some(d) = self.draft.as_mut() {
                    d.kind = k;
                }
                Vec::new()
            }
            Msg::Save(body) => self.save(body),
            Msg::CancelEdit => {
                self.draft = None;
                Vec::new()
            }
            Msg::Done(result) => {
                self.busy = false;
                self.share = None;
                match result {
                    Ok(text) => {
                        self.draft = None;
                        self.say(text, false);
                    }
                    Err(e) => self.say(e, true),
                }
                self.load()
            }
            Msg::Dismiss => {
                self.notice = None;
                Vec::new()
            }
            Msg::Previewed(id, r) => {
                share::previewed(&mut self.share, &mono_sync::share::Item::Note(id), r);
                Vec::new()
            }
            Msg::Card(m) => share::step(&mut self.share, &mut self.busy, m)
                .map(Effect::Share)
                .into_iter()
                .collect(),
        }
    }

    fn share_of(&self) -> Option<i64> {
        match self.share.as_ref()?.item {
            mono_sync::share::Item::Note(id) => Some(id),
            _ => None,
        }
    }
}
