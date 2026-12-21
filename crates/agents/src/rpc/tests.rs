#![allow(clippy::disallowed_methods, reason = "tokio::test macro")]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mono_core::domain::{
    Author, InfraKind, InfraNode, InfraNodeId, Provenance, Repo, RepoId, RepoMeta, SecretApproval,
    Session, SessionId, Skill, SkillId, Stage, Task, TaskId, TaskSource, Workstream, WorkstreamId,
};
use mono_core::events::{Bus, Event};
use mono_core::store::{Store, infra, repos, sessions, skills, tasks, workstreams};
use mono_git::run::Git;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use super::client::{Client, ClientError};
use super::proto::{METHODS, PROTOCOL, code};
use super::server::{BindError, Config, Limits, Server};
use crate::approver::{Approver, Asked, Note};
use crate::audit::{AuditStore, Entry, Kind};
use crate::broker::{self, Broker, VaultSlot};
use crate::policy::Gatekeeper;
use crate::vault::{Vault, mock};

const VALUE: &str = "tok-0123456789-value";

const WAIT: Duration = Duration::from_secs(20);

fn test_git(home: &Path) -> Git {
    Git::locate()
        .unwrap()
        .with_env("HOME", home)
        .with_env("XDG_CONFIG_HOME", home)
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_AUTHOR_NAME", "Acme Dev")
        .with_env("GIT_AUTHOR_EMAIL", "dev@example.com")
        .with_env("GIT_COMMITTER_NAME", "Acme Dev")
        .with_env("GIT_COMMITTER_EMAIL", "dev@example.com")
}

struct Rig {
    dir: tempfile::TempDir,
    _home: tempfile::TempDir,
    socket: PathBuf,
    repo: Repo,
    root: Task,
    ws: Workstream,
    node: InfraNode,
    bus: Bus,
    session: SessionId,
    chat: SessionId,
    store: Arc<Mutex<Store>>,
    seen: Seen,
    archive: Arc<AuditStore>,
    stop: Option<oneshot::Sender<()>>,
    served: JoinHandle<std::io::Result<()>>,
}

fn provenance() -> Provenance {
    Provenance {
        author: Author::Engineer,
        session: None,
        at: time::OffsetDateTime::UNIX_EPOCH,
    }
}

fn seed(store: &Store, repo: &Repo) -> (Task, Workstream, InfraNode) {
    let c = store.conn();
    repos::insert(c, repo).unwrap();
    let task = |parent, title: &str| Task {
        id: TaskId::new(),
        parent,
        source: TaskSource::Local,
        title: title.into(),
        purpose: String::new(),
        stage: Stage::Doing,
        tags: vec![],
        blocked_by: vec![],
    };
    let root = task(None, "Root");
    tasks::insert(c, &root).unwrap();
    tasks::insert(c, &task(Some(root.id), "Child")).unwrap();
    let ws = Workstream {
        id: WorkstreamId::new(),
        task: root.id,
        repo: repo.id,
        branch: "feat".into(),
        merge_request: None,
        stage: Stage::Doing,
    };
    workstreams::insert(c, &ws).unwrap();
    for (name, stale) in [("fresh", false), ("old", true)] {
        let skill = Skill {
            id: SkillId::new(),
            repo: None,
            name: name.into(),
            body: "b".into(),
            sources: vec![],
            stale,
        };
        skills::insert(c, &skill).unwrap();
    }
    let held = Skill {
        id: SkillId::new(),
        repo: None,
        name: "held".into(),
        body: "b".into(),
        sources: vec![],
        stale: false,
    };
    mono_core::store::skill_review::insert_draft(c, &held, None).unwrap();
    let node = InfraNode {
        id: InfraNodeId::new(),
        kind: InfraKind::Host,
        name: "acme-db".into(),
        location: "db.example.com".into(),
        access: "ssh".into(),
        check: None,
        links: vec![],
        provenance: provenance(),
        repo: None,
        logs: String::new(),
        notes: String::new(),
    };
    infra::insert(c, &node).unwrap();
    (root, ws, node)
}

impl Rig {
    fn new(limits: Limits) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let git = test_git(home.path());
        let work = dir.path().join("acme");
        std::fs::create_dir(&work).unwrap();
        for argv in [
            &["init", "-q", "-b", "main"][..],
            &["commit", "-q", "--allow-empty", "-m", "base"],
        ] {
            git.raw(&work, argv, WAIT).unwrap();
        }
        let repo = Repo {
            id: RepoId::new(),
            path: work,
            name: "acme".into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: RepoMeta::default(),
        };
        let store = Store::open_in_memory().unwrap();
        let (root, ws, node) = seed(&store, &repo);
        let session = Session {
            id: SessionId::new(),
            workstream: Some(ws.id),
            harness: "claude".into(),
            model: "acme-model".into(),
            started_at: time::OffsetDateTime::UNIX_EPOCH,
            ended_at: None,
            transcript_path: PathBuf::new(),
        };
        sessions::insert(store.conn(), &session).unwrap();
        let chat = Session {
            id: SessionId::new(),
            workstream: None,
            ..session.clone()
        };
        sessions::insert(store.conn(), &chat).unwrap();
        let origin = sessions::Origin {
            repo: repo.id,
            branch: None,
            title: "chat".into(),
            profile: None,
        };
        sessions::set_origin(store.conn(), chat.id, &origin).unwrap();
        let archive = Arc::new(AuditStore::open(&dir.path().join("audit.db"), None).unwrap());
        let (broker, _, seen) = approving_broker(dir.path(), repo.id);
        let broker = Arc::new(broker.with_audit(archive.clone()));
        let socket = dir.path().join("monochrome.sock");
        let bus = Bus::new();
        let gate = Arc::new(Gatekeeper::new(Some(archive.clone())));
        let services = (Some(archive.clone()), Some(gate));
        let store = Arc::new(Mutex::new(store));
        let (stop, served) = start(
            &socket,
            store.clone(),
            git,
            &bus,
            limits,
            Some(broker),
            services,
        );
        Rig {
            bus,
            session: session.id,
            chat: chat.id,
            store,
            seen,
            archive,
            dir,
            _home: home,
            socket,
            repo,
            root,
            ws,
            node,
            stop: Some(stop),
            served,
        }
    }

    fn token(&self) -> String {
        token_of(self.session)
    }

    fn secret_cards(&self) -> Vec<broker::Card> {
        let seen = self.seen.lock().unwrap();
        let secret = |a: &Asked| match a {
            Asked::Secret(c) => Some(c.clone()),
            Asked::Post(_) => None,
        };
        seen.iter().filter_map(secret).collect()
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value, ClientError> {
        let socket = self.socket.clone();
        let method = method.to_owned();
        tokio::task::spawn_blocking(move || Client::connect(&socket, WAIT)?.call(&method, &params))
            .await
            .unwrap()
    }

    async fn ok(&self, method: &str, params: Value) -> Value {
        self.call(method, params).await.unwrap()
    }

    async fn code(&self, method: &str, params: Value) -> i64 {
        match self.call(method, params).await {
            Err(ClientError::Rpc(e)) => e.code,
            other => panic!("{method}: expected an rpc error, got {other:?}"),
        }
    }

    async fn stop(mut self) -> tempfile::TempDir {
        let _ = self.stop.take().unwrap().send(());
        self.served.await.unwrap().unwrap();
        self.dir
    }
}

type Seen = Arc<Mutex<Vec<Asked>>>;

fn token_of(session: SessionId) -> String {
    broker::proof::mint(&session.0.to_string())
        .unwrap()
        .expose()
        .to_owned()
}

fn approving_broker(dir: &Path, repo: RepoId) -> (Broker, Arc<Approver>, Seen) {
    let vault = Vault::open(&dir.join("secrets.db"), &mock()).unwrap();
    vault
        .set("acme-token", VALUE, vec![repo], SecretApproval::AlwaysAsk)
        .unwrap();
    vault
        .change_policy("acme-token", |s| s.note = "acme deploys".into())
        .unwrap();
    let slot: VaultSlot = Arc::new(std::sync::OnceLock::new());
    slot.set(Arc::new(vault)).unwrap();
    let (approver, mut inbox) = Approver::new();
    let seen = Seen::default();
    let shown = seen.clone();
    std::thread::spawn(move || {
        while let Some(note) = inbox.blocking_recv() {
            if let Note::Asked(p) = note {
                shown.lock().unwrap().push(p.asked.clone());
                p.answer(true);
            }
        }
    });
    let config = broker::Config {
        env: vec![("PATH".into(), "/usr/bin:/bin".into())],
        cwd: dir.to_owned(),
        limits: broker::Limits::default(),
        secret_dir: dir.to_owned(),
    };
    let approver = Arc::new(approver);
    (Broker::new(slot, approver.clone(), config), approver, seen)
}

fn start(
    socket: &Path,
    store: Arc<Mutex<Store>>,
    git: Git,
    bus: &Bus,
    limits: Limits,
    broker: Option<Arc<Broker>>,
    (audit, gate): (Option<Arc<AuditStore>>, Option<Arc<Gatekeeper>>),
) -> (oneshot::Sender<()>, JoinHandle<std::io::Result<()>>) {
    let server = Server::bind(Config {
        socket: socket.to_owned(),
        store,
        git,
        bus: bus.clone(),
        limits,
        broker,
        audit,
        gate,
    })
    .unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let handle = tokio::spawn(server.run(async {
        let _ = stopped.await;
    }));
    (stop, handle)
}

async fn raw(
    socket: &Path,
) -> (
    BufReader<tokio::net::unix::OwnedReadHalf>,
    tokio::net::unix::OwnedWriteHalf,
) {
    let (r, w) = UnixStream::connect(socket).await.unwrap().into_split();
    (BufReader::new(r), w)
}

async fn reply(reader: &mut BufReader<tokio::net::unix::OwnedReadHalf>) -> Value {
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    serde_json::from_str(&line).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_method_in_the_table_answers_over_the_socket() {
    let rig = Rig::new(Limits::default());
    let root = json!(rig.root.id);
    let path = rig.repo.path.to_str().unwrap().to_owned();
    for m in METHODS {
        let got = match m.name {
            "version" => rig.ok(m.name, json!({})).await["protocol"] == json!(PROTOCOL),
            "task.get" => {
                let missing = rig.ok(m.name, json!({"id": TaskId::new()})).await;
                rig.ok(m.name, json!({"id": root})).await["title"] == "Root" && missing.is_null()
            }
            "task.list" => rig.ok(m.name, json!({})).await.as_array().unwrap().len() == 2,
            "task.children" => rig.ok(m.name, json!({"id": root})).await[0]["title"] == "Child",
            "task.note" => {
                let p = json!({"task": root, "text": "acme note", "session": rig.session, "token": rig.token()});
                let made = rig.ok(m.name, p).await;
                let alone = rig
                    .ok(m.name, json!({"task": root, "text": "by the task"}))
                    .await;
                let none = json!({"task": TaskId::new(), "text": "t"});
                made["kind"] == "note"
                    && made["source"] == "agent"
                    && alone["text"] == "by the task"
                    && rig.code(m.name, none).await == code::INVALID_PARAMS
            }
            "task.stage" => {
                let ws = json!(rig.ws.id);
                let moved = rig
                    .ok(m.name, json!({"workstream": ws, "stage": "review"}))
                    .await;
                let merged = json!({"workstream": ws, "stage": "merged"});
                moved["stage"] == "review" && rig.code(m.name, merged).await == code::REFUSED
            }
            "task.create_child" => {
                let p = json!({"parent": root, "title": "New", "purpose": "p"});
                let made = rig.ok(m.name, p).await;
                let kids = rig.ok("task.children", json!({"id": root})).await;
                made["parent"] == root && kids.as_array().unwrap().len() == 2
            }
            "git.state" => {
                let by_path = rig.ok(m.name, json!({"repo": path})).await;
                let by_id = rig.ok(m.name, json!({"repo": rig.repo.id})).await;
                let relative = rig.code(m.name, json!({"repo": "acme"})).await;
                by_path["snapshot"]["head"]["on_branch"]["name"] == "main"
                    && by_path["allowed"]
                        .as_array()
                        .unwrap()
                        .contains(&json!("stage"))
                    && by_id["repo"] == json!(rig.repo.id)
                    && relative == code::INVALID_PARAMS
            }
            "git.branch_for_task" => {
                let p = json!({"task": root, "repo": path, "name": "eng-1-root"});
                let ws = rig.ok(m.name, p.clone()).await;
                ws["branch"] == "eng-1-root" && rig.code(m.name, p).await == code::REFUSED
            }
            "skill.list" => {
                let (me, token) = (rig.session, rig.token());
                rig.ok(m.name, json!({})).await == json!([])
                    && rig.ok(m.name, json!({"session": me, "token": token})).await
                        == json!([rig
                            .ok(
                                "skill.get",
                                json!({"name": "fresh", "session": me, "token": token})
                            )
                            .await])
            }
            "skill.get" => {
                let (me, token) = (rig.session, rig.token());
                rig.ok(m.name, json!({"name": "fresh"})).await.is_null()
                    && rig
                        .ok(
                            m.name,
                            json!({"name": "old", "session": me, "token": token}),
                        )
                        .await
                        .is_null()
                    && rig
                        .ok(
                            m.name,
                            json!({"name": "held", "session": me, "token": token}),
                        )
                        .await
                        .is_null()
                    && rig
                        .ok(
                            m.name,
                            json!({"name": "fresh", "session": me, "token": token}),
                        )
                        .await["body"]
                        == "b"
            }
            "skill.propose" => {
                let p = json!({"name": "new", "body": "how", "sources": []});
                rig.ok(m.name, p.clone()).await["stale"] == true
                    && rig.code(m.name, p).await == code::REFUSED
            }
            "infra.find" => rig.ok(m.name, json!({"query": "acme"})).await[0]["name"] == "acme-db",
            "infra.get" => {
                rig.ok(m.name, json!({"id": rig.node.id})).await["location"] == "db.example.com"
            }
            "infra.upsert" => {
                let mut node = rig.node.clone();
                node.id = InfraNodeId::new();
                node.name = "acme-queue".into();
                let written = rig.ok(m.name, json!({"node": node})).await;
                let read = rig.ok("infra.get", json!({"id": node.id})).await;
                written["provenance"]["at"] != json!("1970-01-01T00:00:00Z")
                    && read["name"] == "acme-queue"
            }
            "infra.check" => {
                rig.code(m.name, json!({"id": rig.node.id})).await == code::NOT_IMPLEMENTED
            }
            "secret.list" => {
                let mine = rig
                    .ok(
                        m.name,
                        json!({"session": rig.session, "token": rig.token()}),
                    )
                    .await;
                let listed = mine["secrets"].as_array().unwrap().clone();
                let none = rig.ok(m.name, json!({})).await;
                listed.len() == 1
                    && listed[0]["name"] == "acme-token"
                    && listed[0]["delivery"] == "broker"
                    && listed[0]["approval"] == "always_ask"
                    && listed[0]["use"]
                        .as_str()
                        .unwrap()
                        .starts_with("secret_run(")
                    && !mine.to_string().contains(VALUE)
                    && none["secrets"].as_array().unwrap().is_empty()
            }
            "secret.run" => {
                let p = |session: Value, token: Value| {
                    json!({"name": "acme-token", "env_var": "TOKEN",
                        "argv": ["printenv", "TOKEN"], "session": session, "token": token})
                };
                let ran = rig
                    .ok(m.name, p(json!(rig.session), json!(rig.token())))
                    .await;
                let unscoped = match rig.call(m.name, p(Value::Null, Value::Null)).await {
                    Err(ClientError::Rpc(e)) => {
                        e.code == code::REFUSED && e.message.contains("no such secret")
                    }
                    _ => false,
                };
                let other = SessionId::new();
                let stranger = rig
                    .code(m.name, p(json!(other), json!(token_of(other))))
                    .await;
                ran["exit_code"] == 0
                    && ran["stdout"] == "[redacted]\n"
                    && !ran.to_string().contains(VALUE)
                    && unscoped
                    && stranger == code::INVALID_PARAMS
                    && rig.secret_cards().len() == 1
            }
            "secret.reveal" => {
                let p = json!({"name": "acme-token", "session": rig.session,
                    "token": rig.token()});
                let shown = rig.ok(m.name, p).await;
                shown["value"] == VALUE && rig.secret_cards().len() == 2
            }
            "audit.search" => {
                rig.archive.flush().unwrap();
                let hits = rig.ok(m.name, json!({"query": "acme-token"})).await;
                let uses = hits.as_array().unwrap();
                let bad = rig
                    .code(m.name, json!({"query": "", "filters": {"kind": "nope"}}))
                    .await;
                let unknown = rig
                    .code(m.name, json!({"query": "", "filters": {"nope": 1}}))
                    .await;
                uses.len() >= 2
                    && uses
                        .iter()
                        .all(|h| h["kind"] == "secret_use" && h["excerpt"].is_null())
                    && !hits.to_string().contains(VALUE)
                    && bad == code::INVALID_PARAMS
                    && unknown == code::INVALID_PARAMS
            }
            "audit.explain" => {
                let file = format!("{path}/src/main.rs");
                let mut e = Entry::new(Kind::FileWrite, "agent", &file, "allowed");
                e.payload = Some("+fn main() {}".into());
                let id = rig.archive.append(e).unwrap();
                rig.archive.flush().unwrap();
                let hits = rig
                    .ok(m.name, json!({"path": file, "filters": {"limit": 5}}))
                    .await;
                hits[0]["id"] == id && hits[0]["excerpt"] == "+fn main() {}"
            }
            "note.write" => {
                let p = json!({"kind": "gotcha", "text": "run gen first",
                    "paths": ["src/main.rs"], "session": rig.session, "token": rig.token()});
                let made = rig.ok(m.name, p).await;
                let idea = json!({"kind": "idea", "text": "t", "session": rig.session, "token": rig.token()});
                let bad = rig.code(m.name, idea).await;
                let lone = rig.code(m.name, json!({"kind": "note", "text": "t"})).await;
                made["kind"] == "gotcha"
                    && made["source"] == "agent"
                    && made["paths"] == json!(["src/main.rs"])
                    && bad == code::INVALID_PARAMS
                    && lone == code::REFUSED
            }
            "memory.search" => {
                let p = json!({"kind": "note", "text": "acme target", "session": rig.session, "token": rig.token()});
                rig.ok("note.write", p).await;
                let q = json!({"query": "target", "session": rig.session, "token": rig.token()});
                let hits = rig.ok(m.name, q).await;
                let zero =
                    json!({"query": "", "limit": 0, "session": rig.session, "token": rig.token()});
                hits.as_array().unwrap().len() == 1
                    && hits[0]["text"] == "acme target"
                    && rig.code(m.name, zero).await == code::INVALID_PARAMS
            }
            "infra.tools" => {
                let mine = rig
                    .ok(
                        m.name,
                        json!({"session": rig.session, "token": rig.token()}),
                    )
                    .await;
                mine == json!([]) && rig.code(m.name, json!({})).await == code::REFUSED
            }
            "infra.call" => {
                let p = json!({"tool": "nope", "method": "GET", "path": "/",
                    "session": rig.session, "token": rig.token()});
                rig.code(m.name, p).await == code::INVALID_PARAMS
            }
            "session.start" => {
                let p = json!({"repo": path, "prompt": "go", "session": rig.session, "token": rig.token()});
                rig.code(m.name, p).await == code::REFUSED
            }
            "session.wait" | "session.result" => {
                let p = json!({"id": 1, "session": rig.session, "token": rig.token()});
                rig.code(m.name, p).await == code::INVALID_PARAMS
            }
            "report.append" => {
                let p = json!({"repo": path, "text": "proxies up", "session": rig.session, "token": rig.token()});
                let made = rig.ok(m.name, p).await;
                let lone = json!({"repo": path, "text": "t"});
                made["id"].is_i64() && rig.code(m.name, lone).await == code::REFUSED
            }
            "lint.report" => {
                let unwired = json!({"session": rig.session, "token": rig.token()});
                rig.code(m.name, unwired).await == code::INTERNAL
                    && rig.code(m.name, json!({})).await == code::REFUSED
            }
            "code.search" | "code.note" | "code.calls" => {
                let mut p = match m.name {
                    "code.search" => json!({"query": "main"}),
                    "code.note" => json!({"path": "src/main.rs", "text": "entry point"}),
                    _ => json!({"name": "main"}),
                };
                let lone = rig.code(m.name, p.clone()).await;
                p["session"] = json!(rig.session);
                p["token"] = json!(rig.token());
                let unindexed = match rig.call(m.name, p).await {
                    Err(ClientError::Rpc(e)) => {
                        e.code == code::INTERNAL && e.message.contains("code index")
                    }
                    _ => false,
                };
                unindexed && lone == code::REFUSED
            }
            "linear.catalog" | "linear.sprint" | "linear.issue" | "linear.create"
            | "linear.update" | "linear.start" | "linear.close" | "linear.comment"
            | "linear.tag" | "linear.plan" | "linear.hygiene" => {
                let p = match m.name {
                    "linear.catalog" | "linear.sprint" => json!({}),
                    "linear.hygiene" => json!({"session": rig.session, "token": rig.token()}),
                    "linear.create" => {
                        json!({"title": "Rotate keys", "session": rig.session, "token": rig.token()})
                    }
                    "linear.close" => json!({"id": "ENG-1", "comment": "done"}),
                    "linear.comment" => json!({"id": "ENG-1", "body": "note"}),
                    "linear.plan" => {
                        json!({"items": [{"title": "Step"}], "session": rig.session, "token": rig.token()})
                    }
                    _ => json!({"id": "ENG-1"}),
                };
                rig.code(m.name, p).await == code::INTERNAL
                    && rig.code(m.name, json!({"nope": 1})).await == code::INVALID_PARAMS
            }
            "slack.read" | "slack.post" => {
                let p = match m.name {
                    "slack.read" => json!({"link": SLACK_LINK}),
                    _ => json!({"link": SLACK_LINK, "text": "done",
                        "session": rig.session, "token": rig.token()}),
                };
                rig.code(m.name, p).await == code::INTERNAL
                    && rig.code(m.name, json!({"nope": 1})).await == code::INVALID_PARAMS
            }
            other => panic!("no test for {other}"),
        };
        assert!(got, "{}", m.name);
    }
    assert_eq!(
        rig.code("task.nope", json!({})).await,
        code::METHOD_NOT_FOUND
    );
    assert_eq!(
        rig.code("task.get", json!({"id": 1})).await,
        code::INVALID_PARAMS
    );
    rig.stop().await;
}

#[derive(Clone, Copy, Debug)]
enum Outcome {
    Answers,
    Fails(i64),
}

use Outcome::{Answers, Fails};

const SLACK_LINK: &str = "https://acme.slack.com/archives/C024BE91L/p1733900000000100";

const CLAIMS: [(&str, Outcome, Outcome); 26] = [
    ("task.note", Answers, Answers),
    ("task.stage", Answers, Answers),
    ("skill.list", Answers, Answers),
    ("skill.get", Answers, Answers),
    ("skill.propose", Answers, Answers),
    ("infra.upsert", Answers, Answers),
    ("infra.tools", Answers, Fails(code::REFUSED)),
    (
        "infra.call",
        Fails(code::INVALID_PARAMS),
        Fails(code::REFUSED),
    ),
    ("session.start", Fails(code::REFUSED), Fails(code::REFUSED)),
    (
        "session.wait",
        Fails(code::INVALID_PARAMS),
        Fails(code::REFUSED),
    ),
    (
        "session.result",
        Fails(code::INVALID_PARAMS),
        Fails(code::REFUSED),
    ),
    ("report.append", Answers, Fails(code::REFUSED)),
    ("secret.list", Answers, Answers),
    ("secret.run", Answers, Fails(code::REFUSED)),
    ("secret.reveal", Answers, Fails(code::REFUSED)),
    ("note.write", Answers, Fails(code::REFUSED)),
    ("memory.search", Answers, Fails(code::REFUSED)),
    ("lint.report", Fails(code::INTERNAL), Fails(code::REFUSED)),
    ("code.search", Fails(code::INTERNAL), Fails(code::REFUSED)),
    ("code.note", Fails(code::INTERNAL), Fails(code::REFUSED)),
    ("code.calls", Fails(code::INTERNAL), Fails(code::REFUSED)),
    (
        "linear.create",
        Fails(code::INTERNAL),
        Fails(code::INTERNAL),
    ),
    ("linear.tag", Fails(code::INTERNAL), Fails(code::INTERNAL)),
    ("linear.plan", Fails(code::INTERNAL), Fails(code::INTERNAL)),
    (
        "linear.hygiene",
        Fails(code::INTERNAL),
        Fails(code::INTERNAL),
    ),
    ("slack.post", Fails(code::INTERNAL), Fails(code::INTERNAL)),
];

fn claim_params(rig: &Rig, method: &str, n: usize) -> Value {
    let root = json!(rig.root.id);
    let path = rig.repo.path.to_str().unwrap().to_owned();
    match method {
        "task.note" => json!({"task": root, "text": format!("proof note {n}")}),
        "task.stage" => json!({"workstream": rig.ws.id, "stage": "review", "note": "seen"}),
        "skill.list" | "infra.tools" | "secret.list" | "lint.report" | "linear.hygiene" => {
            json!({})
        }
        "skill.get" => json!({"name": "fresh"}),
        "skill.propose" => json!({"name": format!("proof-{n}"), "body": "b", "sources": []}),
        "infra.upsert" => {
            let mut node = rig.node.clone();
            node.id = InfraNodeId::new();
            node.name = format!("acme-proof-{n}");
            json!({"node": node})
        }
        "infra.call" => json!({"tool": "nope", "method": "GET", "path": "/"}),
        "session.start" => json!({"repo": path, "prompt": "go"}),
        "session.wait" | "session.result" => json!({"id": 1}),
        "report.append" => json!({"repo": path, "text": format!("proxies up {n}")}),
        "secret.run" => json!({"name": "acme-token", "env_var": "TOKEN",
            "argv": ["printenv", "TOKEN"]}),
        "secret.reveal" => json!({"name": "acme-token"}),
        "note.write" => json!({"kind": "note", "text": format!("proof {n}")}),
        "memory.search" | "code.search" => json!({"query": "proof"}),
        "code.note" => json!({"path": "src/main.rs", "text": format!("proof {n}")}),
        "code.calls" => json!({"name": "main"}),
        "linear.create" => json!({"title": "Rotate keys"}),
        "linear.tag" => json!({"id": "ENG-1"}),
        "linear.plan" => json!({"items": [{"title": "Step"}]}),
        "slack.post" => json!({"link": SLACK_LINK, "text": "done"}),
        other => panic!("no proof case for {other}"),
    }
}

fn claimed(params: &Value, session: SessionId, token: Option<&str>) -> Value {
    let mut p = params.clone();
    p["session"] = json!(session);
    if let Some(t) = token {
        p["token"] = json!(t);
    }
    p
}

type Footprint = (usize, usize, usize, usize, Stage, usize);

fn footprint(rig: &Rig) -> Footprint {
    use mono_core::store::{memory, notes};
    let s = rig.store.lock().unwrap();
    let c = s.conn();
    (
        memory::list(c, rig.repo.id).unwrap().len(),
        notes::list(c, rig.repo.id, &notes::Filter::default())
            .unwrap()
            .len(),
        skills::list(c).unwrap().len(),
        infra::list(c).unwrap().len(),
        workstreams::get(c, rig.ws.id).unwrap().unwrap().stage,
        tasks::list(c).unwrap().len(),
    )
}

async fn outcome(rig: &Rig, method: &str, params: Value) -> Result<(), ClientError> {
    rig.call(method, params).await.map(drop)
}

fn matches_outcome(got: &Result<(), ClientError>, want: Outcome) -> bool {
    match (got, want) {
        (Ok(()), Answers) => true,
        (Err(ClientError::Rpc(e)), Fails(code)) => {
            e.code == code && !e.message.contains("not proven")
        }
        _ => false,
    }
}

#[test]
fn every_route_that_takes_a_session_is_in_the_proof_table() {
    let mut taking: Vec<&str> = METHODS
        .iter()
        .chain(super::proto::INTERNAL)
        .filter(|m| m.takes_session())
        .map(|m| m.name)
        .collect();
    let mut table: Vec<&str> = CLAIMS.iter().map(|c| c.0).collect();
    taking.sort_unstable();
    table.sort_unstable();
    assert_eq!(taking, table);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_that_names_a_session_runs_only_with_that_sessions_proof() {
    let rig = Rig::new(Limits::default());
    let mut bus = rig.bus.subscribe();
    let stranger = token_of(rig.chat);
    let garbage = ["not-a-token", "", "AAAA"];
    for (n, (method, right, alone)) in CLAIMS.into_iter().enumerate() {
        let params = claim_params(&rig, method, n);
        let before = footprint(&rig);
        let cards = rig.secret_cards().len();
        let mut bad = vec![
            claimed(&params, rig.session, None),
            claimed(&params, rig.session, Some(&stranger)),
            claimed(&params, SessionId::new(), Some(&rig.token())),
        ];
        for g in garbage {
            bad.push(claimed(&params, rig.session, Some(g)));
            bad.push(claimed(&params, SessionId::new(), Some(g)));
        }
        let mut replies = Vec::new();
        for p in bad {
            match rig.call(method, p.clone()).await {
                Err(ClientError::Rpc(e)) => {
                    assert_eq!(e.code, code::REFUSED, "{method} {p}");
                    assert!(e.message.contains("not proven"), "{method}: {}", e.message);
                    replies.push(e.message);
                }
                other => panic!("{method} {p}: {other:?}"),
            }
        }
        replies.dedup();
        assert_eq!(
            replies.len(),
            1,
            "{method}: one reply, known session or not"
        );
        assert_eq!(footprint(&rig), before, "{method}: an unproven call wrote");
        assert_eq!(
            rig.secret_cards().len(),
            cards,
            "{method}: an unproven call asked"
        );
        assert!(
            bus.try_recv().is_err(),
            "{method}: an unproven call announced"
        );

        let proven = claimed(&params, rig.session, Some(&rig.token()));
        let got = outcome(&rig, method, proven).await;
        assert!(
            matches_outcome(&got, right),
            "{method} with its proof: {got:?}"
        );
        let got = outcome(&rig, method, claim_params(&rig, method, n + 100)).await;
        assert!(
            matches_outcome(&got, alone),
            "{method} without a session: {got:?}"
        );
        while bus.try_recv().is_ok() {}
    }
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_writes_carry_their_session_and_cli_writes_the_engineer() {
    let rig = Rig::new(Limits::default());
    let agent = Author::Agent {
        harness: "claude".into(),
        model: "acme-model".into(),
    };
    for (session, author) in [(Some(rig.session), agent), (None, Author::Engineer)] {
        let mut node = rig.node.clone();
        node.id = InfraNodeId::new();
        node.name = format!("acme-{}", session.is_some());
        let mut p = json!({"node": node});
        if let Some(id) = session {
            p = claimed(&p, id, Some(&rig.token()));
        }
        rig.ok("infra.upsert", p).await;
        let read = infra::get(rig.store.lock().unwrap().conn(), node.id)
            .unwrap()
            .unwrap();
        assert_eq!(
            (read.provenance.author, read.provenance.session),
            (author, session)
        );
    }
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn app_quick_shows_the_quick_window_through_the_bus() {
    let rig = Rig::new(Limits::default());
    let mut rx = rig.bus.subscribe();
    let ok = rig.ok("app.quick", json!({"text": "proxies?"})).await;
    assert_eq!(ok, json!({"shown": true}));
    rig.ok("app.quick", json!({"text": "  "})).await;
    let mut seen = Vec::new();
    while let Ok(e) = rx.try_recv() {
        if let mono_core::events::Event::Quick(t) = e {
            seen.push(t);
        }
    }
    assert_eq!(seen, vec![Some("proxies?".to_owned()), None]);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_malformed_line_gets_a_parse_error_and_the_connection_goes_on() {
    let rig = Rig::new(Limits::default());
    let (mut r, mut w) = raw(&rig.socket).await;
    w.write_all(b"{nope\n\n").await.unwrap();
    let e = reply(&mut r).await;
    assert_eq!(
        (e["id"].clone(), e["error"]["code"].clone()),
        (Value::Null, json!(code::PARSE))
    );
    w.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":\"x\",\"method\":\"version\"}\n")
        .await
        .unwrap();
    let ok = reply(&mut r).await;
    assert_eq!(ok["id"], "x");
    assert_eq!(ok["result"]["protocol"], json!(PROTOCOL));
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_oversized_line_is_refused_and_the_connection_closed() {
    let limits = Limits {
        max_line: 64,
        ..Limits::default()
    };
    let rig = Rig::new(limits);
    let (mut r, mut w) = raw(&rig.socket).await;
    let mut big = vec![b' '; 100];
    big.push(b'\n');
    w.write_all(&big).await.unwrap();
    let e = reply(&mut r).await;
    assert_eq!(e["error"]["code"], json!(code::INVALID_REQUEST));
    assert!(e["error"]["message"].as_str().unwrap().contains("64 bytes"));
    let mut rest = Vec::new();
    r.read_to_end(&mut rest).await.unwrap();
    assert!(rest.is_empty(), "closed after the refusal");
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_clients_at_once_both_get_their_own_answers() {
    let rig = Arc::new(Rig::new(Limits::default()));
    let mut both = Vec::new();
    for _ in 0..2 {
        let socket = rig.socket.clone();
        let root = rig.root.id;
        both.push(tokio::task::spawn_blocking(move || {
            let mut client = Client::connect(&socket, WAIT).unwrap();
            (0..25)
                .map(|_| client.call("task.get", &json!({"id": root})).unwrap()["title"].clone())
                .collect::<Vec<_>>()
        }));
    }
    for h in both {
        assert!(h.await.unwrap().iter().all(|t| t == "Root"));
    }
    let rig = Arc::into_inner(rig).unwrap();
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_over_the_limit_is_told_and_closed() {
    let limits = Limits {
        connections: 1,
        ..Limits::default()
    };
    let rig = Rig::new(limits);
    let (mut r1, mut w1) = raw(&rig.socket).await;
    w1.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"version\"}\n")
        .await
        .unwrap();
    assert_eq!(reply(&mut r1).await["id"], 1, "the first holds the slot");
    let (mut r2, _w2) = raw(&rig.socket).await;
    let e = reply(&mut r2).await;
    assert!(
        e["error"]["message"]
            .as_str()
            .unwrap()
            .contains("too many connections")
    );
    drop((r1, w1));
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_connection_is_closed() {
    let limits = Limits {
        idle: Duration::from_millis(100),
        ..Limits::default()
    };
    let rig = Rig::new(limits);
    let (mut r, _w) = raw(&rig.socket).await;
    let mut rest = Vec::new();
    tokio::time::timeout(WAIT, r.read_to_end(&mut rest))
        .await
        .unwrap()
        .unwrap();
    assert!(rest.is_empty());
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_socket_is_private_and_removed_at_shutdown() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new(Limits::default());
    let mode = std::fs::metadata(&rig.socket).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let socket = rig.socket.clone();
    let dir = rig.stop().await;
    assert!(dir.path().exists() && !socket.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stale_socket_is_replaced_and_a_live_one_refused() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("monochrome.sock");
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    assert!(socket.exists(), "a dead process leaves its socket");
    let git = Git::new(PathBuf::from("/bin/false"));
    let store = Store::open_in_memory().unwrap();
    let (stop, served) = start(
        &socket,
        Arc::new(Mutex::new(store)),
        git.clone(),
        &Bus::new(),
        Limits::default(),
        None,
        (None, None),
    );

    let live = Server::bind(Config {
        socket: socket.clone(),
        store: Arc::new(Mutex::new(Store::open_in_memory().unwrap())),
        git,
        bus: Bus::new(),
        limits: Limits::default(),
        broker: None,
        audit: None,
        gate: None,
    });
    assert!(matches!(live, Err(BindError::Live(_))), "{:?}", live.err());
    assert!(socket.exists(), "the live socket is left alone");
    stop.send(()).unwrap();
    served.await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn secret_calls_without_a_broker_are_internal_errors() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("monochrome.sock");
    let store = Store::open_in_memory().unwrap();
    let git = Git::new(PathBuf::from("/bin/false"));
    let (stop, served) = start(
        &socket,
        Arc::new(Mutex::new(store)),
        git,
        &Bus::new(),
        Limits::default(),
        None,
        (None, None),
    );
    let probe = socket.clone();
    let got = tokio::task::spawn_blocking(move || {
        Client::connect(&probe, WAIT)?.call("secret.reveal", &json!({"name": "acme-token"}))
    })
    .await
    .unwrap();
    assert!(
        matches!(&got, Err(ClientError::Rpc(e)) if e.code == code::INTERNAL),
        "{got:?}"
    );
    let probe = socket.clone();
    let calls = tokio::task::spawn_blocking(move || {
        let mut c = Client::connect(&probe, WAIT)?;
        let audit = c.call("audit.search", &json!({"query": ""}));
        Ok::<_, ClientError>(audit)
    })
    .await
    .unwrap()
    .unwrap();
    assert!(matches!(calls, Err(ClientError::Rpc(e)) if e.code == code::INTERNAL));
    stop.send(()).unwrap();
    served.await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_client_says_the_app_is_not_running() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("monochrome.sock");
    let err = Client::connect(&socket, WAIT).err().unwrap();
    assert!(matches!(err, ClientError::NotRunning(_)));
    assert!(err.to_string().starts_with("monochrome is not running"));
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    let refused = (0..50).any(|_| {
        let gone = matches!(
            Client::connect(&socket, Duration::from_millis(100)),
            Err(ClientError::NotRunning(_))
        );
        if !gone {
            std::thread::sleep(Duration::from_millis(20));
        }
        gone
    });
    assert!(refused, "stale socket");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_client_rejects_a_reply_that_is_not_for_its_call() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("fake.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let fake = tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 256];
        for reply in [
            &b"{\"jsonrpc\":\"2.0\",\"id\":99,\"result\":1}\n"[..],
            b"{\"jsonrpc\":\"2.0\",\"id\":99,\"error\":{\"code\":-32603,\"message\":\"x\"}}\n",
            b"{\"jsonrpc\":\"2.0\",\"id\":null,\"result\":1}\n",
            b"{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32700,\"message\":\"boom\"}}\n",
            b"nope\n",
            b"{\"jsonrpc\":\"2.0\",\"id\":3",
        ] {
            let _ = s.read(&mut buf).await.unwrap();
            s.write_all(reply).await.unwrap();
        }
    });
    let errors = tokio::task::spawn_blocking(move || {
        let mut c = Client::connect(&socket, WAIT).unwrap();
        let mut out = Vec::new();
        for _ in 0..6 {
            out.push(c.call("version", &json!({})).err().unwrap().to_string());
        }
        out
    })
    .await
    .unwrap();
    fake.await.unwrap();
    assert_eq!(errors[0], "bad reply: the reply answers another id");
    assert_eq!(
        errors[1], "bad reply: the reply answers another id",
        "id first"
    );
    assert_eq!(errors[2], "bad reply: a result without an id");
    assert_eq!(
        errors[3], "boom (code -32700)",
        "the server could not read us"
    );
    assert!(
        errors[4].starts_with("bad reply: not JSON"),
        "{}",
        errors[4]
    );
    assert_eq!(errors[5], "bad reply: the connection closed mid-reply");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_value_is_never_quoted_back() {
    let rig = Rig::new(Limits::default());
    let p = json!({"workstream": rig.ws.id, "stage": "sentinel-7f3a"});
    match rig.call("task.stage", p).await {
        Err(ClientError::Rpc(e)) => {
            assert_eq!(e.code, code::INVALID_PARAMS);
            assert!(!e.message.contains("sentinel-7f3a"), "{}", e.message);
            assert!(e.message.contains("`stage`"), "{}", e.message);
        }
        other => panic!("{other:?}"),
    }
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_task_writes_are_announced_on_the_bus() {
    let rig = Rig::new(Limits::default());
    let mut events = rig.bus.subscribe();
    let root = rig.root.id;
    rig.ok(
        "task.stage",
        json!({"workstream": rig.ws.id, "stage": "review"}),
    )
    .await;
    let child = json!({"parent": root, "title": "New", "purpose": ""});
    let made = rig.ok("task.create_child", child).await;
    let made: TaskId = serde_json::from_value(made["id"].clone()).unwrap();
    let mut seen = Vec::new();
    while let Ok(Event::TaskChanged(t)) = events.try_recv() {
        seen.push(t);
    }
    assert_eq!(seen, vec![root, made, root]);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_peer_that_never_reads_is_dropped_and_frees_its_slot() {
    let limits = Limits {
        idle: Duration::from_millis(200),
        connections: 1,
        ..Limits::default()
    };
    let rig = Rig::new(limits);
    let (_r, mut w) = raw(&rig.socket).await;
    let request = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"task.list\"}\n".repeat(256);
    let flood = async {
        loop {
            if w.write_all(&request).await.is_err() {
                return;
            }
        }
    };
    tokio::time::timeout(WAIT, flood)
        .await
        .expect("the server closes a peer whose replies pile up");
    let freed = async {
        loop {
            if let Ok(v) = rig.call("version", json!({})).await {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let version = tokio::time::timeout(WAIT, freed).await.unwrap();
    assert_eq!(
        version["protocol"],
        json!(PROTOCOL),
        "the slot is free again"
    );
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn binding_under_a_missing_directory_is_an_io_error_naming_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("missing").join("monochrome.sock");
    let bound = Server::bind(Config {
        socket: socket.clone(),
        store: Arc::new(Mutex::new(Store::open_in_memory().unwrap())),
        git: Git::new(PathBuf::from("/bin/false")),
        bus: Bus::new(),
        limits: Limits::default(),
        broker: None,
        audit: None,
        gate: None,
    });
    match bound {
        Err(BindError::Io { path, .. }) => assert_eq!(path, socket),
        other => panic!("{:?}", other.err()),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stage_move_the_rules_refuse_is_a_refusal() {
    let rig = Rig::new(Limits::default());
    let p = json!({"workstream": rig.ws.id, "stage": "deployed"});
    assert_eq!(rig.code("task.stage", p).await, code::REFUSED);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_handler_that_panics_is_an_internal_error() {
    let out =
        super::server::blocking(|| -> Result<Value, super::proto::RpcError> { panic!("handler") })
            .await;
    assert_eq!(out.unwrap_err().code, code::INTERNAL);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_secret_reply_that_is_not_json_is_a_protocol_error() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("fake.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let fake = tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 256];
        let _ = s.read(&mut buf).await.unwrap();
        s.write_all(b"nope\n").await.unwrap();
    });
    let err = tokio::task::spawn_blocking(move || {
        let mut c = Client::connect(&socket, WAIT).unwrap();
        c.call_secret("secret.reveal", &json!({})).err().unwrap()
    })
    .await
    .unwrap();
    fake.await.unwrap();
    assert_eq!(err.to_string(), "bad reply: the reply is not a response");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stage_move_may_carry_a_note() {
    let rig = Rig::new(Limits::default());
    let p = json!({"workstream": rig.ws.id, "stage": "review", "note": "ready for review"});
    let moved = rig.ok("task.stage", p).await;
    assert_eq!(moved["stage"], "review");
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_secret_run_has_no_time_limit_and_dies_when_the_caller_hangs_up() {
    let rig = Rig::new(Limits::default());
    let pidfile = rig.dir.path().join("acme.pid");
    let script = rig.dir.path().join("long-run.sh");
    let body = format!(
        "#!/bin/sh\nsleep 30 &\necho $! > '{}'\nwait\n",
        pidfile.display()
    );
    std::fs::write(&script, body).unwrap();
    let exec = <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755);
    std::fs::set_permissions(&script, exec).unwrap();
    let params = json!({"name": "acme-token", "env_var": "TOKEN",
        "argv": [script.display().to_string()], "session": rig.session, "token": rig.token()});
    let (r, mut w) = raw(&rig.socket).await;
    let line = crate::rpc::proto::encode_request(1, "secret.run", &params);
    w.write_all(&line).await.unwrap();
    let pid = loop {
        if let Some(pid) = std::fs::read_to_string(&pidfile)
            .ok()
            .and_then(|t| t.trim().parse::<i32>().ok())
        {
            break pid;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(crate::testing::proc_state(pid).is_some(), "still running");
    drop((r, w));
    let end = std::time::Instant::now() + Duration::from_secs(2);
    let gone = loop {
        let state = crate::testing::proc_state(pid);
        if state.as_deref().is_none_or(|s| s.starts_with('Z')) {
            break true;
        }
        if std::time::Instant::now() > end {
            break false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(gone, "the command {pid} outlived its caller");
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_secret_run_card_reaches_the_approver_and_allow_runs_the_child() {
    let rig = Rig::new(Limits::default());
    let script = rig.dir.path().join("check-token.sh");
    let body = format!("#!/bin/sh\ntest \"$TOKEN\" = '{VALUE}' && echo matched\n");
    std::fs::write(&script, body).unwrap();
    let exec = <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755);
    std::fs::set_permissions(&script, exec).unwrap();
    let argv = json!([script.display().to_string()]);
    let params = json!({"name": "acme-token", "env_var": "TOKEN", "argv": argv,
        "session": rig.session, "token": rig.token()});
    let ran = rig.ok("secret.run", params).await;
    assert_eq!(
        (ran["exit_code"].as_i64(), ran["stdout"].as_str()),
        (Some(0), Some("matched\n"))
    );
    let cards = rig.secret_cards();
    let [card] = cards.as_slice() else {
        panic!("one card: {cards:?}");
    };
    assert_eq!(card.secret, "acme-token");
    assert_eq!(card.note, "acme deploys");
    assert_eq!(card.argv, [script.display().to_string()]);
    assert_eq!(
        (card.env_var.as_deref(), card.as_file),
        (Some("TOKEN"), false)
    );
    assert_eq!(card.scope, [rig.repo.id]);
    assert_eq!(card.session, Some(rig.session));
    rig.archive.flush().unwrap();
    let hits = rig
        .archive
        .search("acme-token", &crate::audit::Filters::default())
        .unwrap();
    let approved = hits
        .iter()
        .find(|h| h.policy_rule.as_deref() == Some("approved: run"))
        .expect("the Allow is a secret_use row");
    assert_eq!(
        (approved.actor.as_str(), approved.outcome.as_str()),
        ("engineer", "allowed")
    );
    assert!(!format!("{hits:?}{card:?}").contains(VALUE));
    rig.stop().await;
}
