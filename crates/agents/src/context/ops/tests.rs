use std::path::PathBuf;

use mono_core::domain::{
    Author, InfraKind, InfraNodeId, Provenance, Repo, RepoMeta, ToolId, ToolKind, ToolSecret,
};

use super::*;

fn repo(s: &Store, path: &str) -> Repo {
    let r = Repo {
        id: RepoId::new(),
        path: PathBuf::from(path),
        name: path.rsplit('/').next().unwrap_or(path).into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(s.conn(), &r).unwrap();
    r
}

fn node(repo: Option<RepoId>, name: &str) -> InfraNode {
    InfraNode {
        id: InfraNodeId::new(),
        kind: InfraKind::Host,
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
        notes: "# Spams alerts\nwhen its queue grows".into(),
    }
}

#[test]
fn gather_reads_trees_nodes_tools_once_each() {
    let s = Store::open_in_memory().unwrap();
    let (a, b) = (repo(&s, "/src/acme"), repo(&s, "/src/beta"));
    infra::insert(s.conn(), &node(Some(a.id), "zbx-proxy-1")).unwrap();
    infra::insert(s.conn(), &node(None, "example.com")).unwrap();
    let t = Tool {
        id: ToolId::new(),
        repo: b.id,
        name: "zabbix".into(),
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
    };
    tools::insert(s.conn(), &t).unwrap();
    let o = gather(&s, &[a.id, b.id, RepoId::new()]).unwrap();
    assert_eq!(o.projects.len(), 2);
    assert_eq!(o.projects[0], ("acme".into(), "/src/acme".into()));
    let names: Vec<&str> = o.nodes.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, ["example.com", "zbx-proxy-1"]);
    assert_eq!(o.tools, vec![t]);
    assert!(o.memory.is_empty());
}

#[test]
fn the_block_names_each_fact_and_defangs_notes() {
    let o = Ops {
        projects: vec![("acme".into(), "/src/acme".into())],
        nodes: vec![node(None, "zbx-proxy-1")],
        tools: Vec::new(),
        memory: vec![(
            "gotcha".into(),
            "restart the proxy after a config push".into(),
        )],
    };
    let b = block(&o);
    assert!(
        b.starts_with("## Projects (git trees)\n- acme: /src/acme"),
        "{b}"
    );
    assert!(b.contains(
        "- host zbx-proxy-1 · runs on: dc-1 · access: teleport role ops \
         · logs: journalctl -u zabbix-proxy · notes: \\# Spams alerts when its queue grows"
    ));
    assert!(b.contains("## Tools (infra_tools lists how to call each)\nnone"));
    assert!(b.contains("- gotcha: restart the proxy after a config push"));
}

#[test]
fn many_nodes_shorten_within_the_cap() {
    let o = Ops {
        nodes: (0..400).map(|i| node(None, &format!("host-{i}"))).collect(),
        ..Ops::default()
    };
    let b = block(&o);
    assert!(b.chars().count() <= CAP, "{}", b.chars().count());
    assert!(b.contains("… and "));
    assert!(b.contains("## Recent memory"));
}

#[test]
fn a_monos_recent_memory_is_its_own_profiles_only() {
    use mono_core::memory::{Draft, Kind, Source};
    use mono_core::store::profiles::Profiled;
    let s = Store::open_in_memory().unwrap();
    let a = repo(&s, "/src/acme");
    let add = |text: &str, profile: &str| {
        let d = Draft {
            id: memory::clock(s.conn()).unwrap().tick(),
            parent: None,
            session: None,
            kind: Kind::Gotcha,
            source: Source::Agent,
            text: text.into(),
            links: vec![],
            evidence: vec![],
        };
        let id = memory::insert(s.conn(), a.id, time::OffsetDateTime::UNIX_EPOCH, &[d]).unwrap();
        s.conn()
            .execute(
                "UPDATE memory SET profile = ?2 WHERE clock = ?1",
                rusqlite::params![i64::try_from(id[0].clock).unwrap(), profile],
            )
            .unwrap();
    };
    add("work: restart the proxy", "/home/acme/.claude-work");
    add("home: rebuild the blog", "/home/acme/.claude");
    let work = Profiled::Only(Some("/home/acme/.claude-work".into()));
    let o = gather_as(&s, &[a.id], &work).unwrap();
    let texts: Vec<&str> = o.memory.iter().map(|(_, t)| t.as_str()).collect();
    assert_eq!(texts, ["work: restart the proxy"]);
}
