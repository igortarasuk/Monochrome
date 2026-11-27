use std::sync::Arc;

use mono_core::domain::{
    Author, InfraKind, InfraNode, InfraNodeId, Provenance, RepoId, Tool, ToolId, ToolKind,
    ToolSecret,
};

use crate::views::repo::model::Gen;

pub(crate) const STALE: &str = "the registry changed underneath, look again";

pub(crate) const KINDS: [InfraKind; 7] = [
    InfraKind::Host,
    InfraKind::Service,
    InfraKind::Database,
    InfraKind::Queue,
    InfraKind::Cluster,
    InfraKind::Domain,
    InfraKind::Repo,
];

pub(crate) const TOOL_KINDS: [ToolKind; 3] =
    [ToolKind::McpStdio, ToolKind::McpHttp, ToolKind::HttpApi];

pub(crate) fn kind_word(k: InfraKind) -> &'static str {
    match k {
        InfraKind::Host => "host",
        InfraKind::Service => "service",
        InfraKind::Database => "database",
        InfraKind::Queue => "queue",
        InfraKind::Cluster => "cluster",
        InfraKind::Domain => "domain",
        InfraKind::Repo => "repo",
    }
}

pub(crate) fn tool_word(k: ToolKind) -> &'static str {
    match k {
        ToolKind::McpStdio => "MCP command",
        ToolKind::McpHttp => "MCP over HTTP",
        ToolKind::HttpApi => "HTTP API",
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Pane {
    #[default]
    Nodes,
    Tools,
    Access,
}

impl Pane {
    pub(crate) const ALL: [Pane; 3] = [Pane::Nodes, Pane::Tools, Pane::Access];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Pane::Nodes => "Nodes",
            Pane::Tools => "Tools",
            Pane::Access => "Access",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct User {
    pub(crate) name: String,
    pub(crate) archived: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InfraDoc {
    pub(crate) repo: RepoId,
    pub(crate) nodes: Vec<InfraNode>,
    pub(crate) tools: Vec<Tool>,
    pub(crate) users: Vec<User>,
}

impl InfraDoc {
    pub(crate) fn node(&self, id: InfraNodeId) -> Option<&InfraNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub(crate) fn tool(&self, id: ToolId) -> Option<&Tool> {
        self.tools.iter().find(|t| t.id == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Name,
    Location,
    Access,
    Logs,
    Check,
    Notes,
    Target,
    Args,
    Secrets,
    EnvNames,
    RpcReads,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NodeForm {
    pub(crate) id: Option<InfraNodeId>,
    pub(crate) kind: InfraKind,
    pub(crate) name: String,
    pub(crate) location: String,
    pub(crate) access: String,
    pub(crate) logs: String,
    pub(crate) check: String,
    pub(crate) notes: String,
    pub(crate) shared: bool,
}

impl NodeForm {
    fn blank() -> Self {
        Self {
            id: None,
            kind: InfraKind::Host,
            name: String::new(),
            location: String::new(),
            access: String::new(),
            logs: String::new(),
            check: String::new(),
            notes: String::new(),
            shared: false,
        }
    }

    pub(crate) fn of(n: &InfraNode) -> Self {
        Self {
            id: Some(n.id),
            kind: n.kind,
            name: n.name.clone(),
            location: n.location.clone(),
            access: n.access.clone(),
            logs: n.logs.clone(),
            check: n.check.clone().unwrap_or_default(),
            notes: n.notes.clone(),
            shared: n.repo.is_none(),
        }
    }

    pub(crate) fn node(
        &self,
        repo: RepoId,
        old: Option<&InfraNode>,
        at: time::OffsetDateTime,
    ) -> Result<InfraNode, String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("a node needs a name".into());
        }
        let check = self.check.trim();
        Ok(InfraNode {
            id: self.id.unwrap_or_default(),
            kind: self.kind,
            name: name.to_owned(),
            location: self.location.trim().to_owned(),
            access: self.access.trim().to_owned(),
            check: (!check.is_empty()).then(|| check.to_owned()),
            links: old.map(|o| o.links.clone()).unwrap_or_default(),
            provenance: Provenance {
                author: Author::Engineer,
                session: None,
                at,
            },
            repo: (!self.shared).then_some(repo),
            logs: self.logs.trim().to_owned(),
            notes: self.notes.trim().to_owned(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ToolForm {
    pub(crate) id: Option<ToolId>,
    pub(crate) kind: ToolKind,
    pub(crate) name: String,
    pub(crate) target: String,
    pub(crate) args: String,
    pub(crate) secrets: String,
    pub(crate) env: String,
    pub(crate) rpc: bool,
    pub(crate) rpc_reads: String,
    pub(crate) enabled: bool,
}

impl ToolForm {
    fn blank() -> Self {
        Self {
            id: None,
            kind: ToolKind::HttpApi,
            name: String::new(),
            target: String::new(),
            args: String::new(),
            secrets: String::new(),
            env: String::new(),
            rpc: false,
            rpc_reads: mono_agents::ops::RPC_READS.join(", "),
            enabled: true,
        }
    }

    pub(crate) fn of(t: &Tool) -> Self {
        let secrets: Vec<String> = t
            .secrets
            .iter()
            .map(|s| format!("{}={}", s.var, s.name))
            .collect();
        Self {
            id: Some(t.id),
            kind: t.kind,
            name: t.name.clone(),
            target: t.target.clone(),
            args: t.args.join(" "),
            secrets: secrets.join(", "),
            env: t
                .secrets
                .iter()
                .filter(|s| s.env)
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            rpc: t.rpc_reads.is_some(),
            rpc_reads: t
                .rpc_reads
                .as_ref()
                .map_or_else(|| mono_agents::ops::RPC_READS.join(", "), |r| r.join(", ")),
            enabled: t.enabled,
        }
    }

    pub(crate) fn tool(&self, repo: RepoId) -> Result<Tool, String> {
        let mut secrets = Vec::new();
        for pair in self
            .secrets
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|p| !p.is_empty())
        {
            let Some((var, name)) = pair.split_once('=') else {
                return Err(format!("{pair}: write a secret as VAR=vault-name"));
            };
            let env = self.kind == ToolKind::McpStdio && words(&self.env).any(|n| n == name);
            secrets.push(ToolSecret {
                name: name.to_owned(),
                var: var.to_owned(),
                env,
            });
        }
        let t = Tool {
            id: self.id.unwrap_or_default(),
            repo,
            name: self.name.trim().to_owned(),
            kind: self.kind,
            target: self.target.trim().to_owned(),
            args: self.args.split_whitespace().map(str::to_owned).collect(),
            secrets,
            enabled: self.enabled,
            rpc_reads: (self.rpc && self.kind == ToolKind::HttpApi)
                .then(|| {
                    words(&self.rpc_reads)
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                })
                .filter(|r| !r.is_empty()),
        };
        if self.rpc && self.kind == ToolKind::HttpApi && t.rpc_reads.is_none() {
            return Err("a JSON-RPC tool needs at least one read method".into());
        }
        match mono_agents::ops::problem(&t) {
            Some(why) => Err(why.to_owned()),
            None => Ok(t),
        }
    }
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|w| !w.is_empty())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    Node(NodeForm),
    Tool(ToolForm),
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
    Pane(Pane),
    Filter(String),
    KindFilter(Option<InfraKind>),
    Loaded {
        generation: u64,
        repo: RepoId,
        result: Result<Arc<InfraDoc>, String>,
    },
    SelectNode(InfraNodeId),
    SelectTool(ToolId),
    NewNode,
    NewTool,
    Edit(Field, String),
    NodeKind(InfraKind),
    ToolKind(ToolKind),
    Shared(bool),
    Enabled(bool),
    Rpc(bool),
    Save(u64),
    Delete(u64),
    Cancel,
    Done(Result<String, String>),
    Dismiss,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    Load { generation: u64, repo: RepoId },
    SaveNode(Box<InfraNode>),
    DeleteNode(InfraNodeId),
    SaveTool(Box<Tool>),
    DeleteTool(ToolId),
}

#[derive(Debug, Default)]
pub(crate) struct InfraModel {
    projects: Vec<Project>,
    repo: Option<RepoId>,
    pub(crate) pane: Pane,
    pub(crate) filter: String,
    pub(crate) kind: Option<InfraKind>,
    pub(crate) doc: Gen<InfraDoc>,
    latest: u64,
    pub(crate) form: Option<Form>,
    pub(crate) notice: Option<Notice>,
    pub(crate) busy: bool,
    pub(crate) confirm: bool,
    started: bool,
}

impl InfraModel {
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

    pub(crate) fn shown_nodes(&self) -> Vec<&InfraNode> {
        let Some(doc) = self.doc.get() else {
            return Vec::new();
        };
        let q = self.filter.trim().to_lowercase();
        doc.nodes
            .iter()
            .filter(|n| self.kind.is_none_or(|k| n.kind == k))
            .filter(|n| {
                q.is_empty()
                    || [&n.name, &n.location, &n.access, &n.logs, &n.notes]
                        .iter()
                        .any(|f| f.to_lowercase().contains(&q))
            })
            .collect()
    }

    pub(crate) fn access_line(&self) -> String {
        let Some(doc) = self.doc.get() else {
            return String::new();
        };
        let name = self
            .projects
            .iter()
            .find(|p| p.id == doc.repo)
            .map_or("this project", |p| p.name.as_str());
        let monos: Vec<&str> = doc
            .users
            .iter()
            .filter(|u| !u.archived)
            .map(|u| u.name.as_str())
            .collect();
        let monos = if monos.is_empty() {
            "no Mono".to_owned()
        } else {
            format!("Monos {}", monos.join(", "))
        };
        format!("sessions of {name} · {monos}")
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

    fn live(&self, generation: u64) -> Option<Arc<InfraDoc>> {
        self.doc
            .live(self.latest)
            .filter(|d| self.doc.generation() == generation && Some(d.repo) == self.repo)
            .cloned()
    }

    fn stale(&mut self) -> Vec<Effect> {
        self.say(STALE, true);
        self.load()
    }

    fn save(&mut self, generation: u64) -> Vec<Effect> {
        if self.busy {
            return Vec::new();
        }
        let (Some(doc), Some(form)) = (self.live(generation), self.form.clone()) else {
            return self.stale();
        };
        let made = match &form {
            Form::Node(f) => {
                let old = f.id.and_then(|id| doc.node(id));
                if f.id.is_some() && old.is_none() {
                    return self.stale();
                }
                let at = time::OffsetDateTime::now_utc();
                f.node(doc.repo, old, at)
                    .map(|n| Effect::SaveNode(Box::new(n)))
            }
            Form::Tool(f) => {
                if f.id.is_some_and(|id| doc.tool(id).is_none()) {
                    return self.stale();
                }
                f.tool(doc.repo).map(|t| Effect::SaveTool(Box::new(t)))
            }
        };
        match made {
            Ok(e) => {
                self.busy = true;
                vec![e]
            }
            Err(why) => {
                self.say(why, true);
                Vec::new()
            }
        }
    }

    fn delete(&mut self, generation: u64) -> Vec<Effect> {
        let known = match &self.form {
            Some(Form::Node(f)) => f.id.is_some(),
            Some(Form::Tool(f)) => f.id.is_some(),
            None => false,
        };
        if self.busy || !known {
            return Vec::new();
        }
        let Some(doc) = self.live(generation) else {
            return self.stale();
        };
        let effect = match &self.form {
            Some(Form::Node(NodeForm { id: Some(id), .. })) if doc.node(*id).is_some() => {
                Effect::DeleteNode(*id)
            }
            Some(Form::Tool(ToolForm { id: Some(id), .. })) if doc.tool(*id).is_some() => {
                Effect::DeleteTool(*id)
            }
            _ => return self.stale(),
        };
        if !self.confirm {
            self.confirm = true;
            return Vec::new();
        }
        self.confirm = false;
        self.busy = true;
        vec![effect]
    }

    fn edit(&mut self, field: Field, text: String) {
        match &mut self.form {
            Some(Form::Node(f)) => match field {
                Field::Name => f.name = text,
                Field::Location => f.location = text,
                Field::Access => f.access = text,
                Field::Logs => f.logs = text,
                Field::Check => f.check = text,
                Field::Notes => f.notes = text,
                Field::Target
                | Field::Args
                | Field::Secrets
                | Field::EnvNames
                | Field::RpcReads => {}
            },
            Some(Form::Tool(f)) => match field {
                Field::Name => f.name = text,
                Field::Target => f.target = text,
                Field::Args => f.args = text,
                Field::Secrets => f.secrets = text,
                Field::EnvNames => f.env = text,
                Field::RpcReads => f.rpc_reads = text,
                Field::Location | Field::Access | Field::Logs | Field::Check | Field::Notes => {}
            },
            None => {}
        }
    }

    fn open(&mut self, form: Form) {
        self.form = Some(form);
        self.confirm = false;
    }

    fn node_form(&mut self, f: impl FnOnce(&mut NodeForm)) {
        if let Some(Form::Node(form)) = &mut self.form {
            f(form);
        }
    }

    fn tool_form(&mut self, f: impl FnOnce(&mut ToolForm)) {
        if let Some(Form::Tool(form)) = &mut self.form {
            f(form);
        }
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Opened => {
                if self.started {
                    return Vec::new();
                }
                self.started = true;
                return self.load();
            }
            Msg::Reload => return self.load(),
            Msg::Pick(repo) => {
                if self.repo == Some(repo) {
                    return Vec::new();
                }
                self.repo = Some(repo);
                self.form = None;
                self.confirm = false;
                self.doc.clear();
                return self.load();
            }
            Msg::Pane(p) => self.pane = p,
            Msg::Filter(t) => self.filter = t,
            Msg::KindFilter(k) => self.kind = k,
            Msg::Loaded {
                generation,
                repo,
                result,
            } => {
                if Some(repo) == self.repo {
                    match result {
                        Ok(doc) => {
                            self.doc.offer(generation, self.latest, doc);
                        }
                        Err(e) if generation == self.latest => self.say(e, true),
                        Err(_) => {}
                    }
                }
            }
            Msg::SelectNode(id) => {
                if let Some(n) = self.doc.get().and_then(|d| d.node(id)) {
                    let form = Form::Node(NodeForm::of(n));
                    self.open(form);
                }
            }
            Msg::SelectTool(id) => {
                if let Some(t) = self.doc.get().and_then(|d| d.tool(id)) {
                    let form = Form::Tool(ToolForm::of(t));
                    self.open(form);
                }
            }
            Msg::NewNode => {
                self.pane = Pane::Nodes;
                self.open(Form::Node(NodeForm::blank()));
            }
            Msg::NewTool => {
                self.pane = Pane::Tools;
                self.open(Form::Tool(ToolForm::blank()));
            }
            Msg::Edit(field, text) => self.edit(field, text),
            Msg::NodeKind(k) => self.node_form(|f| f.kind = k),
            Msg::ToolKind(k) => self.tool_form(|f| f.kind = k),
            Msg::Shared(on) => self.node_form(|f| f.shared = on),
            Msg::Enabled(on) => self.tool_form(|f| f.enabled = on),
            Msg::Rpc(on) => self.tool_form(|f| f.rpc = on),
            Msg::Save(generation) => return self.save(generation),
            Msg::Delete(generation) => return self.delete(generation),
            Msg::Cancel => {
                self.form = None;
                self.confirm = false;
            }
            Msg::Done(result) => {
                self.busy = false;
                match result {
                    Ok(text) => {
                        self.form = None;
                        self.say(text, false);
                    }
                    Err(e) => self.say(e, true),
                }
                return self.load();
            }
            Msg::Dismiss => self.notice = None,
        }
        Vec::new()
    }
}
