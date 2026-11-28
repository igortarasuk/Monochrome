use std::sync::Arc;

use mono_core::domain::{
    Author, InfraKind, InfraNode, InfraNodeId, Provenance, RepoId, Tool, ToolId, ToolKind,
    ToolSecret,
};

use super::model::{
    Effect, Field, Form, InfraDoc, Msg as M, NodeForm, Pane, STALE, ToolForm, User,
};
use super::view::{CONFIRM, field_meta, secret_hint, stacked};
use super::*;
use crate::testing::drain;

fn pool() -> (Pool, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    (Pool::new(rt.handle().clone()), rt)
}

fn node(repo: Option<RepoId>, kind: InfraKind, name: &str) -> InfraNode {
    InfraNode {
        id: InfraNodeId::new(),
        kind,
        name: name.into(),
        location: "dc-1".into(),
        access: "teleport role ops".into(),
        check: None,
        links: Vec::new(),
        provenance: Provenance {
            author: Author::Engineer,
            session: None,
            at: time::OffsetDateTime::UNIX_EPOCH,
        },
        repo,
        logs: "journalctl -u zabbix-proxy".into(),
        notes: "spams alerts when its queue grows".into(),
    }
}

fn tool(repo: RepoId, name: &str) -> Tool {
    Tool {
        id: ToolId::new(),
        repo,
        name: name.into(),
        kind: ToolKind::HttpApi,
        target: "https://zabbix.example.com".into(),
        args: Vec::new(),
        secrets: vec![ToolSecret {
            name: "zbx".into(),
            var: "Authorization".into(),
            env: false,
        }],
        enabled: true,
        rpc_reads: None,
    }
}

fn shown(nodes: Vec<InfraNode>, tools: Vec<Tool>) -> (InfraView, tokio::runtime::Runtime, RepoId) {
    let (pool, rt) = pool();
    let mut v = InfraView::new(pool, None);
    let repo = RepoId::new();
    v.set_projects(vec![(repo, "acme".into())], None);
    let fx = v.model.update(M::Opened);
    assert_eq!(
        fx,
        vec![Effect::Load {
            generation: 1,
            repo
        }]
    );
    let doc = InfraDoc {
        repo,
        nodes,
        tools,
        users: vec![
            User {
                name: "Laya".into(),
                archived: false,
            },
            User {
                name: "Old".into(),
                archived: true,
            },
        ],
    };
    let _ = v.apply(M::Loaded {
        generation: 1,
        repo,
        result: Ok(Arc::new(doc)),
    });
    (v, rt, repo)
}

fn sees(v: &InfraView, text: &str) -> bool {
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    ui.find(text).is_ok()
}

fn messages(v: &InfraView, act: impl FnOnce(&mut iced_test::Simulator<'_, Msg>)) -> Vec<Msg> {
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    act(&mut ui);
    ui.into_messages().collect()
}

#[test]
fn the_page_says_what_it_waits_for() {
    let (pool, _rt) = pool();
    let mut v = InfraView::new(pool, None);
    assert!(sees(&v, "No projects yet."));
    v.set_projects(vec![(RepoId::new(), "acme".into())], None);
    assert!(sees(&v, "reading the registry…"));
    let (v, _rt, _) = shown(Vec::new(), Vec::new());
    assert!(sees(
        &v,
        "No nodes. New node records a host, service or cluster."
    ));
    assert!(sees(&v, "Select a node to edit it, or add one."));
}

#[test]
fn nodes_filter_by_text_and_kind_and_a_row_press_opens_its_form() {
    let proxy = node(None, InfraKind::Host, "zbx-proxy-1");
    let k8s = node(None, InfraKind::Cluster, "k8s-prod");
    let mut quiet = node(None, InfraKind::Service, "grafana");
    quiet.notes = String::new();
    quiet.logs = String::new();
    let (mut v, _rt, _) = shown(vec![proxy.clone(), k8s, quiet], Vec::new());
    let _ = v.apply(M::Filter("QUEUE".into()));
    let names: Vec<&str> = v
        .model
        .shown_nodes()
        .iter()
        .map(|n| n.name.as_str())
        .collect();
    assert_eq!(names, ["zbx-proxy-1", "k8s-prod"]);
    let _ = v.apply(M::KindFilter(Some(InfraKind::Cluster)));
    assert_eq!(v.model.shown_nodes().len(), 1);
    let _ = v.apply(M::KindFilter(None));
    let _ = v.apply(M::Filter(String::new()));
    assert!(sees(&v, "zbx-proxy-1"));
    let msgs = messages(&v, |ui| {
        ui.click("zbx-proxy-1").unwrap();
    });
    assert!(matches!(msgs.as_slice(), [Msg::Model(M::SelectNode(id))] if *id == proxy.id));
    for m in msgs {
        let _ = v.update(m);
    }
    assert_eq!(v.model.form, Some(Form::Node(NodeForm::of(&proxy))));
    for f in [Field::Location, Field::Logs, Field::Notes] {
        assert!(sees(&v, field_meta(f).1), "{f:?}");
    }
}

#[test]
fn a_new_node_saves_with_its_fields_and_scope() {
    let (mut v, _rt, repo) = shown(Vec::new(), Vec::new());
    let _ = v.apply(M::NewNode);
    let _ = v.apply(M::Edit(Field::Name, "  ".into()));
    assert!(v.model.update(M::Save(1)).is_empty());
    assert_eq!(v.model.notice.as_ref().unwrap().text, "a node needs a name");
    for (f, t) in [
        (Field::Name, " zbx-proxy-1 "),
        (Field::Location, "dc-1"),
        (Field::Access, "teleport role ops"),
        (Field::Logs, "journalctl -u zabbix-proxy"),
        (Field::Check, "zabbix_get -s zbx-proxy-1 -k agent.ping"),
        (Field::Notes, "restart after config push"),
        (Field::Target, "ignored for a node"),
    ] {
        let _ = v.apply(M::Edit(f, t.into()));
    }
    let _ = v.apply(M::NodeKind(InfraKind::Service));
    let fx = v.model.update(M::Save(1));
    let [Effect::SaveNode(n)] = fx.as_slice() else {
        panic!("{fx:?}");
    };
    assert_eq!(
        (n.name.as_str(), n.kind, n.repo),
        ("zbx-proxy-1", InfraKind::Service, Some(repo))
    );
    assert_eq!(
        n.check.as_deref(),
        Some("zabbix_get -s zbx-proxy-1 -k agent.ping")
    );
    assert_eq!(n.notes, "restart after config push");
    assert!(v.model.busy);
    assert!(v.model.update(M::Save(1)).is_empty(), "one write at a time");
    let fx = v.model.update(M::Done(Ok("saved zbx-proxy-1".into())));
    assert_eq!(
        fx,
        vec![Effect::Load {
            generation: 2,
            repo
        }]
    );
    assert_eq!(v.model.form, None);
    let _ = v.apply(M::NewNode);
    let _ = v.apply(M::Shared(true));
    let _ = v.apply(M::Edit(Field::Name, "example.com".into()));
    let _ = v.apply(M::Loaded {
        generation: 2,
        repo,
        result: Ok(Arc::new(InfraDoc {
            repo,
            nodes: Vec::new(),
            tools: Vec::new(),
            users: Vec::new(),
        })),
    });
    let fx = v.model.update(M::Save(2));
    assert!(matches!(fx.as_slice(), [Effect::SaveNode(n)] if n.repo.is_none()));
}

#[test]
fn a_press_on_an_older_read_or_a_gone_node_reads_again() {
    let n = node(None, InfraKind::Host, "zbx-proxy-1");
    let (mut v, _rt, repo) = shown(vec![n.clone()], Vec::new());
    let _ = v.apply(M::SelectNode(n.id));
    let fx = v.model.update(M::Save(7));
    assert_eq!(
        fx,
        vec![Effect::Load {
            generation: 2,
            repo
        }]
    );
    assert_eq!(v.model.notice.as_ref().unwrap().text, STALE);
    let empty = InfraDoc {
        repo,
        nodes: Vec::new(),
        tools: Vec::new(),
        users: Vec::new(),
    };
    let _ = v.apply(M::Loaded {
        generation: 2,
        repo,
        result: Ok(Arc::new(empty)),
    });
    assert_eq!(
        v.model.update(M::Save(2)),
        vec![Effect::Load {
            generation: 3,
            repo
        }]
    );
    assert_eq!(
        v.model.update(M::Delete(3)),
        vec![Effect::Load {
            generation: 4,
            repo
        }],
        "the doc says the node is gone"
    );
}

#[test]
fn delete_asks_twice_and_a_new_form_has_nothing_to_delete() {
    let n = node(None, InfraKind::Host, "zbx-proxy-1");
    let (mut v, _rt, _) = shown(vec![n.clone()], Vec::new());
    let _ = v.apply(M::SelectNode(n.id));
    assert!(v.model.update(M::Delete(1)).is_empty());
    assert!(sees(&v, CONFIRM));
    assert_eq!(v.model.update(M::Delete(1)), vec![Effect::DeleteNode(n.id)]);
    let _ = v.model.update(M::Done(Err("the node is gone".into())));
    assert!(v.model.notice.as_ref().unwrap().error);
    let _ = v.apply(M::NewNode);
    assert!(v.model.update(M::Delete(1)).is_empty());
    let _ = v.apply(M::Cancel);
    assert_eq!(v.model.form, None);
}

#[test]
fn a_tool_form_parses_secrets_and_refuses_what_ops_refuses() {
    let repo = RepoId::new();
    let mut f = ToolForm::of(&tool(repo, "zabbix"));
    assert_eq!(f.secrets, "Authorization=zbx");
    f.secrets = "Authorization=zbx, X-Api-Key=acme-org".into();
    let t = f.tool(repo).unwrap();
    assert_eq!(t.secrets.len(), 2);
    assert_eq!(t.secrets[1].var, "X-Api-Key");
    f.secrets = "zbx".into();
    assert!(f.tool(repo).unwrap_err().contains("VAR=vault-name"));
    f.secrets = String::new();
    f.kind = ToolKind::McpStdio;
    f.target = "acme-mcp".into();
    assert!(f.tool(repo).unwrap_err().contains("absolute"));
    f.target = "/usr/bin/acme-mcp".into();
    f.args = " --read-only  -v ".into();
    assert_eq!(f.tool(repo).unwrap().args, ["--read-only", "-v"]);
}

#[test]
fn tools_list_their_kind_and_access_names_the_monos() {
    let t = tool(RepoId::new(), "zabbix");
    let mut off = tool(RepoId::new(), "old-api");
    off.enabled = false;
    let (mut v, _rt, _) = shown(Vec::new(), vec![t.clone(), off]);
    let _ = v.apply(M::Pane(Pane::Tools));
    assert!(sees(&v, "HTTP API") && sees(&v, "off"));
    let _ = v.apply(M::Pane(Pane::Access));
    assert_eq!(v.model.access_line(), "sessions of acme · Monos Laya");
    assert!(sees(
        &v,
        "Tools reach every session of this project and its Monos."
    ));
    let msgs = messages(&v, |ui| {
        ui.click("zabbix").unwrap();
    });
    assert!(matches!(msgs.as_slice(), [Msg::Model(M::SelectTool(id))] if *id == t.id));
    for m in msgs {
        let _ = v.update(m);
    }
    assert!(sees(&v, secret_hint(ToolKind::HttpApi)));
    let _ = v.apply(M::ToolKind(ToolKind::McpStdio));
    let _ = v.apply(M::Enabled(false));
    let _ = v.apply(M::Edit(Field::Args, "--x".into()));
    let _ = v.apply(M::Edit(Field::Logs, "ignored for a tool".into()));
    assert!(sees(&v, field_meta(Field::Args).1));
    let Some(Form::Tool(f)) = &v.model.form else {
        panic!("no tool form");
    };
    assert_eq!(
        (f.kind, f.enabled, f.args.as_str()),
        (ToolKind::McpStdio, false, "--x")
    );
    let _ = v.apply(M::NewTool);
    assert_eq!(v.model.pane, Pane::Tools);
}

#[test]
fn picking_a_project_resets_and_reads_it() {
    let (mut v, _rt, repo) = shown(Vec::new(), Vec::new());
    let other = RepoId::new();
    v.set_projects(vec![(repo, "acme".into()), (other, "beta".into())], None);
    let _ = v.apply(M::NewNode);
    assert!(v.model.update(M::Pick(repo)).is_empty());
    let fx = v.model.update(M::Pick(other));
    assert_eq!(
        fx,
        vec![Effect::Load {
            generation: 2,
            repo: other
        }]
    );
    assert_eq!(v.model.form, None);
    assert!(v.model.doc.get().is_none());
    let _ = v.model.update(M::Loaded {
        generation: 2,
        repo: other,
        result: Err("the project is gone".into()),
    });
    assert!(v.model.notice.as_ref().unwrap().error);
    let _ = v.model.update(M::Dismiss);
    assert_eq!(v.model.notice, None);
}

#[test]
fn list_and_form_never_overlap_wide_or_stacked() {
    let n = node(None, InfraKind::Host, "zbx-proxy-1");
    let (mut v, _rt, _) = shown(vec![n.clone()], Vec::new());
    let _ = v.apply(M::SelectNode(n.id));
    let l = Look::DEFAULT;
    assert!(!stacked(l, 1600.0) && stacked(l, 500.0));
    for width in [1600.0, 500.0] {
        let size = iced::Size::new(width, 900.0);
        let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(l));
        let row_at = ui.find("teleport role ops").unwrap().bounds();
        let save = ui.find("Save").unwrap().bounds();
        assert!(crate::testing::geometry::disjoint(row_at, save), "{width}");
    }
}

#[test]
fn jobs_write_read_and_refuse_against_a_real_store() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("mono.db");
    let store = mono_core::store::Store::open(&db).unwrap();
    let r = mono_core::domain::Repo {
        id: RepoId::new(),
        path: "/src/acme".into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: mono_core::domain::RepoMeta::default(),
    };
    mono_core::store::repos::insert(store.conn(), &r).unwrap();
    let mut m = mono_core::domain::Mono {
        id: mono_core::domain::MonoId::new(),
        name: "Laya".into(),
        soul: String::new(),
        profile: None,
        model: None,
        effort: None,
        projects: vec![r.id],
        memory_dir: None,
        created_at: time::OffsetDateTime::UNIX_EPOCH,
        archived: false,
    };
    mono_core::store::monos::insert(store.conn(), &m).unwrap();
    m.id = mono_core::domain::MonoId::new();
    m.name = "Elsewhere".into();
    m.projects = Vec::new();
    mono_core::store::monos::insert(store.conn(), &m).unwrap();
    let db = Some(db.as_path());
    let mut n = node(Some(r.id), InfraKind::Host, "zbx-proxy-1");
    assert_eq!(jobs::save_node(db, &n).unwrap(), "saved zbx-proxy-1");
    n.location = "dc-2".into();
    jobs::save_node(db, &n).unwrap();
    let mut twin = node(None, InfraKind::Host, "zbx-proxy-1");
    twin.id = InfraNodeId::new();
    assert!(jobs::save_node(db, &twin).unwrap_err().contains("exists"));
    let t = tool(r.id, "zabbix");
    jobs::save_tool(db, &t).unwrap();
    jobs::save_tool(db, &t).unwrap();
    let mut clash = tool(r.id, "ZABBIX");
    clash.id = ToolId::new();
    assert!(jobs::save_tool(db, &clash).unwrap_err().contains("exists"));
    let doc = jobs::load(db, r.id).unwrap();
    assert_eq!(doc.nodes[0].location, "dc-2");
    assert_eq!(doc.tools, vec![t.clone()]);
    assert_eq!(
        doc.users
            .iter()
            .map(|u| u.name.as_str())
            .collect::<Vec<_>>(),
        ["Laya"]
    );
    assert!(jobs::delete_tool(db, t.id).is_ok());
    assert!(jobs::delete_tool(db, t.id).is_err());
    assert!(jobs::delete_node(db, n.id).is_ok());
    assert!(jobs::delete_node(db, n.id).is_err());
    assert!(jobs::load(db, RepoId::new()).is_err());
}

#[test]
fn the_page_runs_its_jobs_in_the_pool_and_reports_back() {
    let (pool, _rt) = pool();
    let mut v = InfraView::new(pool, None);
    let repo = RepoId::new();
    v.set_projects(vec![(repo, "acme".into())], None);
    let read = drain(v.open());
    assert!(matches!(
        read.as_slice(),
        [Msg::Model(M::Loaded { result: Err(_), .. })]
    ));
    for e in [
        Effect::SaveNode(Box::new(node(None, InfraKind::Host, "h"))),
        Effect::DeleteNode(InfraNodeId::new()),
        Effect::SaveTool(Box::new(tool(repo, "t"))),
        Effect::DeleteTool(ToolId::new()),
    ] {
        let out = drain(v.effect(e));
        assert!(matches!(out.as_slice(), [Msg::Model(M::Done(Err(_)))]));
    }
    let port = crate::widgets::virtual_list::Port {
        offset: 0.0,
        height: 100.0,
        width: 100.0,
        content: 0.0,
    };
    assert!(drain(v.update(Msg::Scrolled(port))).is_empty());
    v.follow(Look::DEFAULT);
}

#[test]
fn a_sessions_scope_is_its_project_then_its_monos() {
    use super::harness::scope;
    let (a, b) = (RepoId::new(), RepoId::new());
    assert_eq!(scope(Some(a), None), vec![a]);
    assert!(scope(None, None).is_empty());
    let start = crate::views::monos::start::MonoStart {
        mono: mono_core::domain::Mono {
            id: mono_core::domain::MonoId::new(),
            name: "Laya".into(),
            soul: String::new(),
            profile: None,
            model: None,
            effort: None,
            projects: vec![b, a],
            memory_dir: None,
            created_at: time::OffsetDateTime::UNIX_EPOCH,
            archived: false,
        },
        repo: a,
        profile: None,
        files: Vec::new(),
        parent: None,
        run: None,
    };
    assert_eq!(scope(Some(a), Some(&start)), vec![a, b]);
    let store = mono_core::store::Store::open_in_memory().unwrap();
    assert!(super::harness::enabled(&store, &[a]).is_empty());
}

#[test]
fn a_tool_form_sets_env_delivery_and_json_rpc_reads() {
    let repo = RepoId::new();
    let mut f = ToolForm::of(&tool(repo, "zabbix"));
    assert!(!f.rpc);
    assert_eq!(f.rpc_reads, "*.get, apiinfo.version");
    f.rpc = true;
    let t = f.tool(repo).unwrap();
    assert_eq!(
        t.rpc_reads,
        Some(vec!["*.get".to_owned(), "apiinfo.version".to_owned()])
    );
    assert_eq!(ToolForm::of(&t).rpc_reads, "*.get, apiinfo.version");
    f.rpc_reads = " , ".into();
    assert!(f.tool(repo).unwrap_err().contains("read method"));
    f.kind = ToolKind::McpStdio;
    f.target = "/usr/bin/acme-k8s".into();
    f.secrets = "KUBE_TOKEN=k8s, KUBE_CA=acme.ca".into();
    f.env = "k8s".into();
    let t = f.tool(repo).unwrap();
    assert_eq!(t.rpc_reads, None, "only an HTTP API is JSON-RPC");
    let env: Vec<bool> = t.secrets.iter().map(|s| s.env).collect();
    assert_eq!(env, [true, false]);
    assert_eq!(ToolForm::of(&t).env, "k8s");
}

#[test]
fn the_tool_form_shows_env_for_stdio_and_json_rpc_for_apis() {
    let (mut v, _rt, _) = shown(Vec::new(), Vec::new());
    let _ = v.apply(M::NewTool);
    assert!(sees(&v, "JSON-RPC") && !sees(&v, field_meta(Field::RpcReads).1));
    let _ = v.apply(M::Rpc(true));
    let _ = v.apply(M::Edit(Field::RpcReads, "*.get".into()));
    assert!(sees(&v, field_meta(Field::RpcReads).1));
    let _ = v.apply(M::ToolKind(ToolKind::McpStdio));
    let _ = v.apply(M::Edit(Field::EnvNames, "k8s".into()));
    assert!(sees(&v, field_meta(Field::EnvNames).1) && !sees(&v, "JSON-RPC"));
    let Some(Form::Tool(f)) = &v.model.form else {
        panic!("no tool form");
    };
    assert_eq!(
        (f.env.as_str(), f.rpc_reads.as_str(), f.rpc),
        ("k8s", "*.get", true)
    );
}
