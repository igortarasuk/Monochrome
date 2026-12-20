use std::path::PathBuf;
use std::time::Duration;

use rmcp::RoleServer;
use rmcp::handler::server::ServerHandler;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::schemars::{self, JsonSchema};
use rmcp::service::RequestContext;
use rmcp::{tool, tool_handler, tool_router};
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::broker::CALL_BUDGET;
use crate::broker::proof::Proof;
use crate::rpc::client::{Client, ClientError};
use crate::rpc::proto::{self, METHODS};

const WAIT_BUDGET: Duration = Duration::from_secs(30);

pub(crate) fn tool_name(method: &str) -> String {
    method.replace('.', "_")
}

pub(crate) trait Params: Serialize + DeserializeOwned + JsonSchema {
    const METHOD: &'static str;
}

#[derive(Debug)]
pub(crate) struct Checked<P>(pub(crate) P);

impl<'de, P: Params> Deserialize<'de> for Checked<P> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let Value::Object(map) = &value else {
            return Err(D::Error::custom("parameters must be an object"));
        };
        if let Some(spec) = proto::method(P::METHOD) {
            proto::check_params(spec, map).map_err(|e| D::Error::custom(e.message))?;
        }
        serde_json::from_value(value)
            .map(Checked)
            .map_err(|_| D::Error::custom("invalid parameters"))
    }
}

impl<P: Params> JsonSchema for Checked<P> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        P::schema_name()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        P::json_schema(generator)
    }
}

macro_rules! params {
    ($(#[$meta:meta])* $name:ident, $method:literal { $($(#[$fmeta:meta])* $field:ident: $ty:ty),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Serialize, Deserialize, JsonSchema)]
        #[schemars(crate = "rmcp::schemars")]
        pub(crate) struct $name {
            $($(#[$fmeta])* pub(crate) $field: $ty,)*
        }

        impl Params for $name {
            const METHOD: &'static str = $method;
        }
    };
}

params!(
    TaskGet, "task.get" {
        id: String,
    }
);
params!(
    TaskChildren, "task.children" {
        id: String,
    }
);
params!(
    TaskNote, "task.note" {
        task: String,
        text: String,
    }
);
params!(
    TaskStage, "task.stage" {
        workstream: String,
        stage: String,
        note: Option<String>,
    }
);
params!(
    TaskCreateChild, "task.create_child" {
        parent: String,
        title: String,
        purpose: String,
    }
);
params!(
    GitState, "git.state" {
        repo: String,
    }
);
params!(
    GitBranchForTask, "git.branch_for_task" {
        task: String,
        repo: String,
        name: Option<String>,
        from: Option<String>,
    }
);
params!(
    SkillGet, "skill.get" {
        name: String,
        repo: Option<String>,
    }
);
params!(
    SkillPropose, "skill.propose" {
        name: String,
        body: String,
        sources: Vec<Value>,
        repo: Option<String>,
        audience: Option<String>,
    }
);
params!(
    InfraFind, "infra.find" {
        query: String,
    }
);
params!(
    InfraGet, "infra.get" {
        id: String,
    }
);
params!(
    InfraUpsert, "infra.upsert" {
        node: Value,
    }
);
params!(
    InfraCheck, "infra.check" {
        id: String,
    }
);
params!(
    InfraCall, "infra.call" {
        tool: String,
        method: String,
        path: String,
        body: Option<String>,
    }
);
params!(
    SessionStart, "session.start" {
        repo: String,
        prompt: String,
    }
);
params!(
    SessionWait, "session.wait" {
        id: i64,
        timeout: Option<i64>,
    }
);
params!(
    SessionResult, "session.result" {
        id: i64,
    }
);
params!(
    ReportAppend, "report.append" {
        repo: String,
        text: String,
    }
);
params!(
    SecretRun, "secret.run" {
        name: String,
        env_var: String,
        argv: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        #[schemars(
            description = "true puts the value in a private 0600 file and env_var holds its path, for programs that read a password file"
        )]
        as_file: bool,
    }
);
params!(
    SecretReveal, "secret.reveal" {
        name: String,
    }
);

params!(
    AuditSearch, "audit.search" {
        query: String,
        filters: Option<Value>,
    }
);
params!(
    AuditExplain, "audit.explain" {
        path: String,
        filters: Option<Value>,
    }
);

params!(
    NoteWrite, "note.write" {
        kind: String,
        text: String,
        paths: Option<Vec<String>>,
        audience: Option<String>,
    }
);
params!(
    MemorySearch, "memory.search" {
        query: String,
        paths: Option<Vec<String>>,
        limit: Option<i64>,
    }
);

params!(
    CodeSearch, "code.search" {
        query: String,
        path: Option<String>,
        limit: Option<i64>,
    }
);

params!(
    CodeNote, "code.note" {
        path: String,
        symbol: Option<String>,
        text: String,
    }
);

params!(
    CodeCalls, "code.calls" {
        name: String,
        path: Option<String>,
    }
);

params!(
    LintReport, "lint.report" {
        paths: Option<Vec<String>>,
    }
);

params!(
    LinearCatalog, "linear.catalog" {}
);
params!(
    LinearSprint, "linear.sprint" {
        cycle: Option<String>,
    }
);
params!(
    LinearIssue, "linear.issue" {
        id: String,
    }
);
params!(
    LinearCreate, "linear.create" {
        title: String,
        description: Option<String>,
        parent: Option<String>,
        state: Option<String>,
        project: Option<String>,
        labels: Option<Vec<String>>,
        assignee: Option<String>,
        estimate: Option<i64>,
        priority: Option<String>,
        due: Option<String>,
        cycle: Option<String>,
    }
);
params!(
    LinearUpdate, "linear.update" {
        id: String,
        title: Option<String>,
        description: Option<String>,
        parent: Option<String>,
        state: Option<String>,
        project: Option<String>,
        labels: Option<Vec<String>>,
        assignee: Option<String>,
        estimate: Option<i64>,
        override_estimate: Option<bool>,
        priority: Option<String>,
        due: Option<String>,
        cycle: Option<String>,
    }
);
params!(
    LinearStart, "linear.start" {
        id: String,
        comment: Option<String>,
        due: Option<String>,
    }
);
params!(
    LinearClose, "linear.close" {
        id: String,
        comment: String,
        keep_unchecked: Option<bool>,
        estimate: Option<i64>,
        override_estimate: Option<bool>,
    }
);
params!(
    LinearComment, "linear.comment" {
        id: String,
        body: String,
    }
);
params!(
    SlackRead, "slack.read" {
        link: String,
    }
);
params!(
    SlackPost, "slack.post" {
        link: String,
        text: String,
    }
);
params!(
    LinearTag, "linear.tag" {
        id: String,
    }
);
params!(
    LinearPlan, "linear.plan" {
        items: Vec<Value>,
        cycle: Option<String>,
    }
);
params!(
    LinearHygiene, "linear.hygiene" {
        assignee: Option<String>,
        days: Option<i64>,
        cycle: Option<String>,
        threshold: Option<i64>,
    }
);

#[derive(Clone, Debug)]
pub struct McpServer {
    socket: PathBuf,
    timeout: Duration,
    session: Option<String>,
    proof: Option<Proof>,
}

fn tool_error(text: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(text.into())])
}

pub(crate) fn into_result(outcome: Result<Value, ClientError>) -> CallToolResult {
    match outcome {
        Ok(value) => CallToolResult::success(vec![ContentBlock::text(value.to_string())]),
        Err(ClientError::Rpc(e)) => tool_error(e.message),
        Err(ClientError::NotRunning(_)) => tool_error("monochrome is not running"),
        Err(_) => tool_error("monochrome did not answer the call"),
    }
}

pub(crate) fn params_value<P: Serialize>(params: &P) -> Value {
    match serde_json::to_value(params) {
        Ok(Value::Object(map)) => {
            Value::Object(map.into_iter().filter(|(_, v)| !v.is_null()).collect())
        }
        _ => Value::Object(serde_json::Map::new()),
    }
}

impl McpServer {
    pub fn new(socket: PathBuf, timeout: Duration) -> Self {
        Self {
            socket,
            timeout,
            session: None,
            proof: None,
        }
    }

    #[must_use]
    pub fn with_session(mut self, session: impl Into<String>) -> Self {
        self.session = Some(session.into());
        self
    }

    #[must_use]
    pub fn with_proof(mut self, proof: Proof) -> Self {
        self.proof = Some(proof);
        self
    }

    fn as_session(&self, method: &str, body: Value) -> Value {
        let takes = proto::method(method).is_some_and(proto::Method::takes_session);
        let session = self.session.as_deref().filter(|_| takes);
        with_session(body, session, session.and(self.proof.as_ref()))
    }

    async fn forward<P: Params>(&self, params: Parameters<Checked<P>>) -> CallToolResult {
        let body = params_value(&params.0.0);
        self.send(P::METHOD, body, self.timeout).await
    }

    async fn send(&self, method: &'static str, body: Value, timeout: Duration) -> CallToolResult {
        let body = self.as_session(method, body);
        let socket = self.socket.clone();
        let sent = tokio::task::spawn_blocking(move || {
            Client::connect(&socket, timeout)?.call(method, &body)
        })
        .await;
        match sent {
            Ok(outcome) => into_result(outcome),
            Err(_) => tool_error("the call to the app was interrupted"),
        }
    }

    async fn forward_slow<P: Params>(&self, params: Parameters<Checked<P>>) -> CallToolResult {
        let body = params_value(&params.0.0);
        self.send(P::METHOD, body, self.timeout.max(CALL_BUDGET))
            .await
    }

    async fn forward_bare(&self, method: &'static str) -> CallToolResult {
        let empty = Value::Object(serde_json::Map::new());
        self.send(method, empty, self.timeout).await
    }
}

pub(crate) const INSTRUCTIONS: &str = "Secrets: never ask the engineer to paste a \
password, token or key, and never print one. Call secret_list first: it names \
every secret this session may use, what it is for and how it is delivered. One \
delivered as env is already in your environment: reference $VAR in commands. A \
name like $COMPOSER_SECRET_1, or any other vault entry name, refers to a value in \
the engineer's vault: use it through secret_run (name, env_var, argv); the command gets the value in env_var and you get \
its redacted output. For a program that reads a password file, pass as_file: true \
and the variable holds the path of a private file removed after the run, e.g. \
ansible-vault with env_var ANSIBLE_VAULT_PASSWORD_FILE and argv [\"ansible-vault\", \
\"view\", \"group_vars/all/vault.yaml\"]. Never write a secret into a command, a \
file or a message; values read from .env and key files reach you masked.";

#[tool_router]
impl McpServer {
    #[tool(
        name = "version",
        description = "Read the app's protocol version; use it to check that the app is reachable."
    )]
    async fn version(&self) -> CallToolResult {
        self.forward_bare("version").await
    }

    #[tool(
        name = "task_get",
        description = "Read one task by id before changing it; an unknown id returns null."
    )]
    async fn task_get(&self, p: Parameters<Checked<TaskGet>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "task_list",
        description = "List every task with its stage; use it to find the task you are working on."
    )]
    async fn task_list(&self) -> CallToolResult {
        self.forward_bare("task.list").await
    }

    #[tool(
        name = "task_children",
        description = "List the direct subtasks of a task; use it to see what remains under a parent."
    )]
    async fn task_children(&self, p: Parameters<Checked<TaskChildren>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "task_note",
        description = "Append a note to a task: it is kept in the project's memory as a note linked to the task, with your session as its provenance."
    )]
    async fn task_note(&self, p: Parameters<Checked<TaskNote>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "task_stage",
        description = "Move a workstream to a stage; refused when the transition is not allowed, and `deployed` and `verified` need a note."
    )]
    async fn task_stage(&self, p: Parameters<Checked<TaskStage>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "task_create_child",
        description = "Create a local subtask under a task; use it to split work you have found."
    )]
    async fn task_create_child(&self, p: Parameters<Checked<TaskCreateChild>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "git_state",
        description = "Read a repository's current snapshot and the operations allowed on it; use it before any git change."
    )]
    async fn git_state(&self, p: Parameters<Checked<GitState>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "git_branch_for_task",
        description = "Create a branch and its workstream for a task; use it to start work in a repository."
    )]
    async fn git_branch_for_task(
        &self,
        p: Parameters<Checked<GitBranchForTask>>,
    ) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "skill_list",
        description = "List the skills that are not stale; use it at the start of work in a repository."
    )]
    async fn skill_list(&self) -> CallToolResult {
        self.forward_bare("skill.list").await
    }

    #[tool(
        name = "skill_get",
        description = "Read one skill body by name; a stale skill reads as null."
    )]
    async fn skill_get(&self, p: Parameters<Checked<SkillGet>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "skill_propose",
        description = "Propose a new skill for the engineer to review; it is stored stale and an existing name is refused. audience is team for project knowledge the team should share (decisions, gotchas, conventions) and personal for the engineer's own preferences, machine-local paths or setup, and anything about people; left out means team. A skill with no repo stays personal."
    )]
    async fn skill_propose(&self, p: Parameters<Checked<SkillPropose>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "infra_find",
        description = "Search the infrastructure registry by text; use it to locate a host or service."
    )]
    async fn infra_find(&self, p: Parameters<Checked<InfraFind>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "infra_get",
        description = "Read one infrastructure node by id, with its access and check command."
    )]
    async fn infra_get(&self, p: Parameters<Checked<InfraGet>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "infra_upsert",
        description = "Write an infrastructure node you have verified; the app records your session as its provenance."
    )]
    async fn infra_upsert(&self, p: Parameters<Checked<InfraUpsert>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "infra_check",
        description = "Run a node's check command and return its output; not implemented yet, so the call returns an error."
    )]
    async fn infra_check(&self, p: Parameters<Checked<InfraCheck>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "infra_tools",
        description = "List the MCP servers and HTTP APIs this session may use for diagnosis and operations: name, kind, project, base URL or command, the vault secrets each needs (names only) and how to call it."
    )]
    async fn infra_tools(&self) -> CallToolResult {
        self.forward_bare("infra.tools").await
    }

    #[tool(
        name = "infra_call",
        description = "Send one HTTP request to a project's API tool; its secrets go in headers through the broker and never reach you. GET, HEAD and OPTIONS run at once, other methods wait for the engineer's approval. Returns status and the redacted body."
    )]
    async fn infra_call(&self, p: Parameters<Checked<InfraCall>>) -> CallToolResult {
        self.forward_slow(p).await
    }

    #[tool(
        name = "session_start",
        description = "A Mono's duty: start a child session in one of your projects with a prompt; returns a run id. Verify its work through git_state and audit_search, not its summary."
    )]
    async fn session_start(&self, p: Parameters<Checked<SessionStart>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "session_wait",
        description = "Wait up to 25 seconds for a run started by session_start; returns requested, running or ended. Call it again while it runs."
    )]
    async fn session_wait(&self, p: Parameters<Checked<SessionWait>>) -> CallToolResult {
        let body = params_value(&p.0.0);
        self.send(SessionWait::METHOD, body, self.timeout.max(WAIT_BUDGET))
            .await
    }

    #[tool(
        name = "session_result",
        description = "Read the final answer of an ended run started by session_start."
    )]
    async fn session_result(&self, p: Parameters<Checked<SessionResult>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "report_append",
        description = "File a report entry for a project: what was done, what was found, what remains. It lands in the project's Notes as kind report."
    )]
    async fn report_append(&self, p: Parameters<Checked<ReportAppend>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "secret_list",
        description = "List the secrets this session may use: each name, what it is for, how it is delivered (env: already in your environment as $VAR; broker or file: through secret_run) and the call that uses it. Never returns a value. Call it before asking the engineer for any password, token or key."
    )]
    async fn secret_list(&self) -> CallToolResult {
        self.forward_bare("secret.list").await
    }

    #[tool(
        name = "secret_run",
        description = "Run a command with a named secret in one environment variable (or, with as_file, in a private file whose path the variable holds, e.g. ANSIBLE_VAULT_PASSWORD_FILE for ansible-vault); returns exit code and redacted output. The value never reaches you. Prefer it to secret_reveal; it may wait for the engineer's approval. Shells and inline interpreters in argv are refused unless the secret allows them; pass the binary and its arguments directly."
    )]
    async fn secret_run(
        &self,
        p: Parameters<Checked<SecretRun>>,
        ctx: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let body = self.as_session(SecretRun::METHOD, params_value(&p.0.0));
        let client = match Client::connect(&self.socket, self.timeout).and_then(Client::unbounded) {
            Ok(c) => c,
            Err(e) => return into_result(Err(e)),
        };
        let closer = match client.closer() {
            Ok(c) => c,
            Err(e) => return into_result(Err(e)),
        };
        let mut client = client;
        let call = tokio::task::spawn_blocking(move || client.call(SecretRun::METHOD, &body));
        tokio::select! {
            sent = call => match sent {
                Ok(outcome) => into_result(outcome),
                Err(_) => tool_error("the call to the app was interrupted"),
            },
            () = ctx.ct.cancelled() => {
                let _ = closer.shutdown(std::net::Shutdown::Both);
                tool_error("stopped")
            }
        }
    }

    #[tool(
        name = "secret_reveal",
        description = "Return a named secret's value; the engineer must approve unless policy allows it. Use secret_run instead whenever a command can take the value."
    )]
    async fn secret_reveal(&self, p: Parameters<Checked<SecretReveal>>) -> CallToolResult {
        let body = self.as_session(SecretReveal::METHOD, params_value(&p.0.0));
        let socket = self.socket.clone();
        let timeout = self.timeout.max(CALL_BUDGET);
        let sent = tokio::task::spawn_blocking(move || {
            Client::connect(&socket, timeout)?.call_secret(SecretReveal::METHOD, &body)
        })
        .await;
        match sent {
            Ok(Ok(line)) => reveal_result(&line),
            Ok(Err(e)) => into_result(Err(e)),
            Err(_) => tool_error("the call to the app was interrupted"),
        }
    }

    #[tool(
        name = "audit_search",
        description = "Search the archive of what every session and the engineer did: commands, files, tool calls, results, thinking. Newest first, capped; secret payloads are never returned."
    )]
    async fn audit_search(&self, p: Parameters<Checked<AuditSearch>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "audit_explain",
        description = "List every archived event that touched a file path, newest first; use it to learn why a file changed."
    )]
    async fn audit_explain(&self, p: Parameters<Checked<AuditExplain>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "note_write",
        description = "Write a conclusion into this project's memory: a decision, a gotcha (what failed and what fixed it), a convention or a note, with the files it is about. Later sessions recall it; the engineer can see, pin or delete it. audience is team for project knowledge the team should share (decisions, gotchas, conventions) and personal for the engineer's own preferences, machine-local paths or setup, and anything about people; left out means team."
    )]
    async fn note_write(&self, p: Parameters<Checked<NoteWrite>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "memory_search",
        description = "Search this project's memory for decisions, gotchas, conventions and notes; pass the files you are working on to find what is known about them. A record marked stale is about code that has changed since."
    )]
    async fn memory_search(&self, p: Parameters<Checked<MemorySearch>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "code_search",
        description = "Search this session's code by meaning and by exact names: functions, types, methods, config blocks. query is a symbol name (finds its definition) or a description of behaviour (\"where are retries handled\"); path narrows to a file or folder. Each result gives file, lines, symbol and the fragment. Use it before saying something exists or not, and before writing a helper that may already exist; read the file it points to before concluding. An empty answer is not proof of absence."
    )]
    async fn code_search(&self, p: Parameters<Checked<CodeSearch>>) -> CallToolResult {
        self.forward_slow(p).await
    }

    #[tool(
        name = "code_note",
        description = "Record what a code block is for: its responsibility, its logic, and for an edit what changed and why, in one to three sentences. path is the file relative to the project; symbol is the function, method or type as code_search names it (Type::method), left out for a note about the whole file. The note is embedded together with the block's current code and ranked first by code_search; it stays when the code changes later. Write one after you change a function and when you have worked out what an unclear block does."
    )]
    async fn code_note(&self, p: Parameters<Checked<CodeNote>>) -> CallToolResult {
        self.forward_slow(p).await
    }

    #[tool(
        name = "code_calls",
        description = "The call graph around a function or method in this session's code: where it is defined, which functions call it, and what it calls (each resolved to its definition, or listed as external when it comes from a dependency). name is the function name, Type::method is accepted; path narrows which definition is meant. Use it before changing a function, to see who depends on it, and to follow logic across files instead of guessing. Matching is by name, so same-named methods of different types are merged."
    )]
    async fn code_calls(&self, p: Parameters<Checked<CodeCalls>>) -> CallToolResult {
        self.forward_slow(p).await
    }

    #[tool(
        name = "lint_report",
        description = "The linter findings Monochrome shows the engineer for this project: each names the tool that raised it (tflint, ansible-lint, golangci-lint, govulncheck), its rule, severity, file and line. Use it when the engineer mentions a highlighted problem, before guessing which linter reported it; pass paths (files or directories) to narrow."
    )]
    async fn lint_report(&self, p: Parameters<Checked<LintReport>>) -> CallToolResult {
        self.forward(p).await
    }

    #[tool(
        name = "linear_catalog",
        description = "The Linear team this app works in: its workflow states, labels, projects, members (name <login>) and the active cycle number. Call it before linear_create or linear_update to pick real names; every other linear_* tool takes these names, not ids."
    )]
    async fn linear_catalog(&self, p: Parameters<Checked<LinearCatalog>>) -> CallToolResult {
        self.forward_slow(p).await
    }

    #[tool(
        name = "linear_sprint",
        description = "A sprint (Linear cycle) of the engineer's issues: cycle is current (default), next, a number or a YYYY-MM-DD the cycle covers. Returns leaf issues with hours (parents are not counted), hours per due day, planned hours against the weekly target, the gap, and open issues outside the cycle that could fill it. Planning rules: 1 estimate point = 1 hour, a subtask is 1 to 7 hours, at most 8 hours a day, deadlines Monday to Friday of that week; never inflate estimates to reach the target, pull real backlog work instead."
    )]
    async fn linear_sprint(&self, p: Parameters<Checked<LinearSprint>>) -> CallToolResult {
        self.forward_slow(p).await
    }

    #[tool(
        name = "linear_issue",
        description = "Read a Linear issue by identifier (e.g. DEV7-2355): state, assignee, project, labels, parent, cycle, subtasks, description and comments. Read it before you start, update or close an issue, and check the result of the work against its description."
    )]
    async fn linear_issue(&self, p: Parameters<Checked<LinearIssue>>) -> CallToolResult {
        self.forward_slow(p).await
    }

    #[tool(
        name = "linear_create",
        description = "Create a Linear issue for the engineer. Defaults: assignee me, state Todo, priority medium, due in 7 days (3 if the state is started). due takes YYYY-MM-DD, a number of days or none; cycle takes current, next, a number or a date. Title in the imperative and a description of 1-2 sentences with the expected result, both in English. Leave project and labels out unless the engineer named them: the app classifies the issue itself right after creating it."
    )]
    async fn linear_create(&self, p: Parameters<Checked<LinearCreate>>) -> CallToolResult {
        self.forward_slow(p).await
    }

    #[tool(
        name = "linear_update",
        description = "Change fields of a Linear issue; only the fields you pass change, labels replace the whole set. A week plan's Planned hours stay in the description and the estimate is kept unless override_estimate is true. Moving to a started state without due sets it to 3 days out. Use linear_start and linear_close for state changes that need a comment."
    )]
    async fn linear_update(&self, p: Parameters<Checked<LinearUpdate>>) -> CallToolResult {
        self.forward_slow(p).await
    }

    #[tool(
        name = "linear_start",
        description = "Start work on a Linear issue: move it to In Progress, pull its deadline in to 3 days from today (an earlier deadline is never pushed out; pass due to override) and post the optional comment saying what you are about to do."
    )]
    async fn linear_start(&self, p: Parameters<Checked<LinearStart>>) -> CallToolResult {
        self.forward_slow(p).await
    }

    #[tool(
        name = "linear_close",
        description = "Close a Linear issue the way the team's flow requires: the closing comment (what was done and how it was verified) is required and posted first, the issue passes through In Progress, open checklist items in the description are ticked (keep_unchecked to leave them), then it moves to Done. Planned hours from the week plan are kept unless override_estimate. An issue already closed only gets the comment. Warnings name what hygiene will count as missing."
    )]
    async fn linear_close(&self, p: Parameters<Checked<LinearClose>>) -> CallToolResult {
        self.forward_slow(p).await
    }

    #[tool(
        name = "linear_comment",
        description = "Post a comment on a Linear issue: progress, findings, decisions. Every piece of work is recorded in its ticket."
    )]
    async fn linear_comment(&self, p: Parameters<Checked<LinearComment>>) -> CallToolResult {
        self.forward_slow(p).await
    }

    #[tool(
        name = "slack_read",
        description = "Read a Slack thread as the engineer: pass the link of any message in it (Copy link in Slack). Returns every message with its author, time and text. Read only when the engineer asks or names the thread."
    )]
    async fn slack_read(&self, p: Parameters<Checked<SlackRead>>) -> CallToolResult {
        self.forward_slow(p).await
    }

    #[tool(
        name = "slack_post",
        description = "Post a Slack message as the engineer: a message link answers in its thread, a channel link posts a new message. The engineer sees the exact text and approves or refuses every post; nothing is posted without that answer. Draft the text first, post only when asked."
    )]
    async fn slack_post(&self, p: Parameters<Checked<SlackPost>>) -> CallToolResult {
        self.forward_slow(p).await
    }

    #[tool(
        name = "linear_tag",
        description = "Classify an existing Linear issue again and set its project and labels; new issues from linear_create are classified already."
    )]
    async fn linear_tag(&self, p: Parameters<Checked<LinearTag>>) -> CallToolResult {
        self.forward_slow(p).await
    }

    #[tool(
        name = "linear_plan",
        description = "Sprint planner only: put the week plan into the owner's Calendar → Plan week draft. items: [{parent?: \"DEV7-6810\", title, description (the verifiable result), estimate: whole hours 1..7, due: \"YYYY-MM-DD\" a weekday of the cycle, labels?: [names from linear_catalog]}]. cycle: current (default), next, N or a date. The plan is checked like the calendar checks it (at most 8 h a day with what is planned already, parents of this cycle, no step that exists already); every mistake comes back as #row: reason and nothing is sent. A clean plan waits for the owner to press Create; nothing is created in Linear by this call. Send the whole plan again after a change."
    )]
    async fn linear_plan(&self, p: Parameters<Checked<LinearPlan>>) -> CallToolResult {
        self.forward_slow(p).await
    }

    #[tool(
        name = "linear_hygiene",
        description = "Sprint planner only: audit closed Linear issues the way management scores them. Each closed issue needs an estimate, a label, a closing comment and a pass through In Progress (workflow). Per member: the share of fully clean issues against the threshold (75 % by default) and the failing issues with what is missing. Scope: the last days (30 by default) or a cycle (current, next, N or a date); assignee: me, a login or a display name, or omit for the whole team."
    )]
    async fn linear_hygiene(&self, p: Parameters<Checked<LinearHygiene>>) -> CallToolResult {
        self.forward_slow(p).await
    }
}

pub(crate) fn reveal_result(line: &[u8]) -> CallToolResult {
    #[derive(Deserialize)]
    struct Line {
        result: Shown,
    }
    #[derive(Deserialize)]
    struct Shown {
        name: String,
        value: String,
    }
    let Ok(read) = serde_json::from_slice::<Line>(line) else {
        return tool_error("monochrome did not answer the call");
    };
    let value = Zeroizing::new(read.result.value);
    let name = serde_json::to_vec(&read.result.name).unwrap_or_default();
    let mut text = Zeroizing::new(Vec::with_capacity(32 + name.len() + value.len() * 6));
    text.extend_from_slice(b"{\"name\":");
    text.extend_from_slice(&name);
    text.extend_from_slice(b",\"value\":");
    let _ = serde_json::to_writer(&mut *text, value.as_str());
    text.push(b'}');
    let plain = String::from_utf8(std::mem::take(&mut *text)).unwrap_or_default();
    CallToolResult::success(vec![ContentBlock::text(plain)])
}

pub(crate) fn with_session(body: Value, session: Option<&str>, proof: Option<&Proof>) -> Value {
    let Value::Object(mut map) = body else {
        return body;
    };
    map.remove(proto::SESSION);
    map.remove(proto::TOKEN);
    if let Some(id) = session {
        map.insert(proto::SESSION.into(), Value::String(id.to_owned()));
    }
    if let Some(p) = proof {
        map.insert(proto::TOKEN.into(), Value::String(p.expose().to_owned()));
    }
    Value::Object(map)
}

pub fn tools_match_methods() -> Result<(), String> {
    let listed = McpServer::tool_router().list_all();
    let tools: Vec<String> = listed.iter().map(|t| t.name.to_string()).collect();
    let wanted: Vec<String> = METHODS.iter().map(|m| tool_name(m.name)).collect();
    let missing: Vec<&String> = wanted.iter().filter(|w| !tools.contains(w)).collect();
    let extra: Vec<&String> = tools.iter().filter(|t| !wanted.contains(t)).collect();
    if !(missing.is_empty() && extra.is_empty()) {
        return Err(format!(
            "tools lack methods {extra:?}; methods lack tools {missing:?}"
        ));
    }
    let drift: Vec<String> = METHODS
        .iter()
        .filter_map(|m| {
            let tool = listed.iter().find(|t| t.name == tool_name(m.name))?;
            parameters_differ(m, &tool.input_schema)
        })
        .collect();
    if drift.is_empty() {
        Ok(())
    } else {
        Err(drift.join("; "))
    }
}

const RPC_ONLY: &[(&str, &str)] = &[("secret.reveal", "into")];

pub(crate) fn parameters_differ(
    method: &proto::Method,
    schema: &serde_json::Map<String, Value>,
) -> Option<String> {
    let injected = |name: &str| name == proto::SESSION || name == proto::TOKEN;
    let mut declared: Vec<(&str, bool)> = method
        .params
        .iter()
        .filter(|p| !injected(p.name) && !RPC_ONLY.contains(&(method.name, p.name)))
        .map(|p| (p.name, p.required))
        .collect();
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut offered: Vec<(&str, bool)> = schema
        .get("properties")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(name, _)| !injected(name))
        .map(|(name, _)| (name.as_str(), required.contains(&name.as_str())))
        .collect();
    declared.sort_unstable();
    offered.sort_unstable();
    (declared != offered).then(|| {
        format!(
            "{}: the rpc table declares {declared:?}, the tool offers {offered:?}",
            method.name
        )
    })
}

#[tool_handler]
impl ServerHandler for McpServer {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::new(ServerCapabilities::builder().enable_tools().build());
        info.server_info = Implementation::new("monochrome", env!("CARGO_PKG_VERSION"));
        info.instructions = Some(INSTRUCTIONS.to_owned());
        info
    }
}
