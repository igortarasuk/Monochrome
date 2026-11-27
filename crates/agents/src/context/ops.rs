use std::fmt::Write as _;

use mono_core::domain::{InfraNode, RepoId, Tool};
use mono_core::store::{Store, infra, memory, repos, tools};

use super::{NONE, clip, defang, fit, one_line};

pub const CAP: usize = 4_000;
const RECORDS: usize = 5;
const FIELD_MAX: usize = 160;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ops {
    pub projects: Vec<(String, String)>,
    pub nodes: Vec<InfraNode>,
    pub tools: Vec<Tool>,
    pub memory: Vec<(String, String)>,
}

pub fn gather(store: &Store, projects: &[RepoId]) -> mono_core::store::Result<Ops> {
    gather_as(store, projects, &mono_core::store::profiles::Profiled::Any)
}

pub fn gather_as(
    store: &Store,
    projects: &[RepoId],
    who: &mono_core::store::profiles::Profiled,
) -> mono_core::store::Result<Ops> {
    let c = store.conn();
    let mut out = Ops::default();
    for id in projects {
        let Some(r) = repos::get(c, *id)? else {
            continue;
        };
        out.projects
            .push((r.name.clone(), r.path.display().to_string()));
        for n in infra::for_repo(c, *id)? {
            if !out.nodes.iter().any(|m| m.id == n.id) {
                out.nodes.push(n);
            }
        }
        let q = memory::Query {
            text: String::new(),
            paths: Vec::new(),
            limit: RECORDS,
            fresh_only: true,
        };
        for rec in memory::recall_as(c, *id, who, &q)? {
            out.memory.push((rec.kind.as_str().to_owned(), rec.text));
        }
    }
    out.tools = tools::enabled(c, projects)?;
    Ok(out)
}

fn field(label: &str, value: &str) -> String {
    let v = one_line(value);
    if v.is_empty() {
        String::new()
    } else {
        format!(" · {label}: {}", clip(&v, FIELD_MAX))
    }
}

pub fn block(o: &Ops) -> String {
    let mut trees = String::from("## Projects (git trees)");
    for (name, path) in &o.projects {
        let _ = write!(trees, "\n- {}: {}", one_line(name), one_line(path));
    }
    if o.projects.is_empty() {
        let _ = write!(trees, "\n{NONE}");
    }
    let mut nodes = String::from("## Infra (infra_find, infra_get for more)");
    for n in &o.nodes {
        let kind = serde_json::to_value(n.kind)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        let _ = write!(
            nodes,
            "\n- {kind} {}{}{}{}{}",
            one_line(&n.name),
            field("runs on", &n.location),
            field("access", &n.access),
            field("logs", &n.logs),
            field("notes", &defang(&n.notes)),
        );
    }
    if o.nodes.is_empty() {
        let _ = write!(nodes, "\n{NONE}");
    }
    let mut list = String::from("## Tools (infra_tools lists how to call each)");
    for t in &o.tools {
        let names: Vec<&str> = t.secrets.iter().map(|s| s.name.as_str()).collect();
        let _ = write!(list, "\n- {}: {}", one_line(&t.name), one_line(&t.target));
        if !names.is_empty() {
            let _ = write!(list, " · secrets {}", names.join(", "));
        }
    }
    if o.tools.is_empty() {
        let _ = write!(list, "\n{NONE}");
    }
    let mut recent = String::from("## Recent memory (memory_search for more)");
    for (kind, text) in &o.memory {
        let _ = write!(recent, "\n- {kind}: {}", clip(&one_line(text), FIELD_MAX));
    }
    if o.memory.is_empty() {
        let _ = write!(recent, "\n{NONE}");
    }
    fit(&[trees, nodes, list, recent], &[0, 1, 2, 3], CAP)
}

#[cfg(test)]
mod tests;
