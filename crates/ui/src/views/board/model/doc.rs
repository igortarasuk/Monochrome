use std::collections::{HashMap, HashSet};

use mono_core::domain::{MergeRequestState, Repo, RepoId, Stage, Task, TaskId, Workstream};
use mono_core::rules::stage::rollup;

use crate::widgets::tree::Node;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Chip {
    pub(crate) workstream: Workstream,
    pub(crate) repo_name: String,
}

impl Chip {
    pub(crate) fn mr(&self) -> Option<MergeRequestState> {
        self.workstream.merge_request.as_ref().map(|m| m.state)
    }

    pub(crate) fn merged(&self) -> bool {
        self.workstream.stage >= Stage::Merged || self.mr() == Some(MergeRequestState::Merged)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TaskDoc {
    pub(crate) task: Task,
    pub(crate) stage: Stage,
    pub(crate) chips: Vec<Chip>,
    pub(crate) parts: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct BoardDoc {
    pub(crate) forest: Vec<Node<TaskId>>,
    pub(crate) tasks: HashMap<TaskId, TaskDoc>,
    pub(crate) repos: Vec<Repo>,
}

impl BoardDoc {
    pub(crate) fn task(&self, id: &TaskId) -> Option<&TaskDoc> {
        self.tasks.get(id)
    }

    pub(crate) fn repo(&self, id: RepoId) -> Option<&Repo> {
        self.repos.iter().find(|r| r.id == id)
    }
}

fn open(w: &Workstream) -> bool {
    w.merge_request
        .as_ref()
        .is_none_or(|m| m.state != MergeRequestState::Closed)
}

pub(crate) fn build(tasks: Vec<Task>, workstreams: Vec<Workstream>, repos: Vec<Repo>) -> BoardDoc {
    let known: HashSet<TaskId> = tasks.iter().map(|t| t.id).collect();
    let mut kids: HashMap<TaskId, Vec<TaskId>> = HashMap::new();
    let mut roots = Vec::new();
    for t in &tasks {
        match t.parent.filter(|p| known.contains(p) && *p != t.id) {
            Some(p) => kids.entry(p).or_default().push(t.id),
            None => roots.push(t.id),
        }
    }
    let names: HashMap<RepoId, &str> = repos.iter().map(|r| (r.id, r.name.as_str())).collect();
    let mut by_task: HashMap<TaskId, Vec<Workstream>> = HashMap::new();
    for w in workstreams {
        by_task.entry(w.task).or_default().push(w);
    }
    let rows: HashMap<TaskId, Task> = tasks.into_iter().map(|t| (t.id, t)).collect();
    let order = post_order(&roots, &kids);
    let mut out: HashMap<TaskId, TaskDoc> = HashMap::new();
    let mut nodes: HashMap<TaskId, Node<TaskId>> = HashMap::new();
    for id in order {
        let Some(task) = rows.get(&id) else { continue };
        let children: Vec<Task> = kids
            .get(&id)
            .into_iter()
            .flatten()
            .filter_map(|c| out.get(c))
            .map(|c| Task {
                stage: c.stage,
                ..c.task.clone()
            })
            .collect();
        let below: Vec<Node<TaskId>> = kids
            .get(&id)
            .into_iter()
            .flatten()
            .filter_map(|c| nodes.remove(c))
            .collect();
        let label = task.title.clone();
        nodes.insert(
            id,
            Node {
                id,
                label,
                children: below,
            },
        );
        let ws = by_task.remove(&id).unwrap_or_default();
        let parts = children.len() + ws.iter().filter(|w| open(w)).count();
        let stage = rollup(task, &children, &ws);
        let chips = ws
            .into_iter()
            .map(|w| Chip {
                repo_name: names.get(&w.repo).copied().unwrap_or("?").to_owned(),
                workstream: w,
            })
            .collect();
        out.insert(
            id,
            TaskDoc {
                task: task.clone(),
                stage,
                chips,
                parts,
            },
        );
    }
    let forest = roots.iter().filter_map(|r| nodes.remove(r)).collect();
    BoardDoc {
        forest,
        tasks: out,
        repos,
    }
}

fn post_order(roots: &[TaskId], kids: &HashMap<TaskId, Vec<TaskId>>) -> Vec<TaskId> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut stack: Vec<(TaskId, bool)> = roots.iter().rev().map(|r| (*r, false)).collect();
    while let Some((id, done)) = stack.pop() {
        if done {
            out.push(id);
            continue;
        }
        if !seen.insert(id) {
            continue;
        }
        stack.push((id, true));
        for c in kids.get(&id).into_iter().flatten().rev() {
            stack.push((*c, false));
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use mono_core::domain::{MergeRequest, RepoMeta, TaskSource, WorkstreamId};

    pub(crate) fn task(title: &str, parent: Option<TaskId>) -> Task {
        Task {
            id: TaskId::new(),
            parent,
            source: TaskSource::Local,
            title: title.into(),
            purpose: String::new(),
            stage: Stage::Todo,
            tags: vec![],
            blocked_by: vec![],
        }
    }

    pub(crate) fn repo(name: &str) -> Repo {
        Repo {
            id: RepoId::new(),
            path: format!("/src/{name}").into(),
            name: name.into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: RepoMeta::default(),
        }
    }

    pub(crate) fn ws(task: TaskId, repo: RepoId, branch: &str, stage: Stage) -> Workstream {
        Workstream {
            id: WorkstreamId::new(),
            task,
            repo,
            branch: branch.into(),
            merge_request: None,
            stage,
        }
    }

    fn mr(state: MergeRequestState) -> MergeRequest {
        MergeRequest {
            url: "https://example.com/mr/1".into(),
            number: 1,
            state,
        }
    }

    #[test]
    fn the_forest_keeps_store_order_and_nesting() {
        let root = task("root", None);
        let a = task("a", Some(root.id));
        let a1 = task("a1", Some(a.id));
        let b = task("b", Some(root.id));
        let stray = task("stray", Some(TaskId::new()));
        let doc = build(
            vec![
                root.clone(),
                a.clone(),
                a1.clone(),
                b.clone(),
                stray.clone(),
            ],
            vec![],
            vec![],
        );
        assert_eq!(doc.forest.len(), 2, "a missing parent makes a root");
        assert_eq!(doc.forest[0].id, root.id);
        assert_eq!(doc.forest[1].id, stray.id);
        let kids: Vec<_> = doc.forest[0].children.iter().map(|n| n.id).collect();
        assert_eq!(kids, vec![a.id, b.id]);
        assert_eq!(doc.forest[0].children[0].children[0].id, a1.id);
        assert_eq!(doc.forest[0].children[0].label, "a");
        assert_eq!(doc.tasks.len(), 5);
    }

    #[test]
    fn stages_roll_up_from_grandchildren_and_skip_closed_requests() {
        let r = repo("acme");
        let mut root = task("root", None);
        root.stage = Stage::Verified;
        let mut mid = task("mid", Some(root.id));
        mid.stage = Stage::Verified;
        let leaf = task("leaf", Some(mid.id));
        let mut closed = ws(leaf.id, r.id, "x", Stage::Todo);
        closed.merge_request = Some(mr(MergeRequestState::Closed));
        let mut review = ws(leaf.id, r.id, "y", Stage::Review);
        review.merge_request = Some(mr(MergeRequestState::Open));
        let doc = build(
            vec![root.clone(), mid.clone(), leaf.clone()],
            vec![closed, review],
            vec![r],
        );
        assert_eq!(doc.task(&leaf.id).unwrap().stage, Stage::Review);
        assert_eq!(doc.task(&leaf.id).unwrap().parts, 1, "closed is not open");
        assert_eq!(doc.task(&mid.id).unwrap().stage, Stage::Review);
        assert_eq!(doc.task(&root.id).unwrap().stage, Stage::Review);
        let chips = &doc.task(&leaf.id).unwrap().chips;
        assert_eq!(chips.len(), 2);
        assert_eq!(chips[0].repo_name, "acme");
        assert_eq!(chips[1].mr(), Some(MergeRequestState::Open));
        assert_eq!(chips[0].workstream.branch, "x");
    }

    #[test]
    fn a_task_without_parts_keeps_its_own_stage() {
        let mut t = task("t", None);
        t.stage = Stage::Doing;
        let w = ws(t.id, RepoId::new(), "b", Stage::Todo);
        let doc = build(vec![t.clone()], vec![w], vec![]);
        let d = doc.task(&t.id).unwrap();
        assert_eq!(d.stage, Stage::Todo);
        assert_eq!(d.chips[0].repo_name, "?", "repo not registered");
        assert!(d.chips[0].mr().is_none());
        let alone = build(vec![t.clone()], vec![], vec![]);
        assert_eq!(alone.task(&t.id).unwrap().stage, Stage::Doing);
        assert_eq!(alone.task(&t.id).unwrap().parts, 0);
    }

    #[test]
    fn repos_are_found_by_id_and_a_self_parent_is_a_root() {
        let r = repo("acme");
        let mut t = task("t", None);
        t.parent = Some(t.id);
        let doc = build(vec![t], vec![], vec![r.clone()]);
        assert_eq!(doc.forest.len(), 1);
        assert_eq!(doc.repo(r.id).map(|x| x.name.as_str()), Some("acme"));
        assert!(doc.repo(RepoId::new()).is_none());
        assert!(doc.task(&TaskId::new()).is_none());
    }

    #[test]
    fn a_deep_chain_builds_without_recursion() {
        let mut tasks = vec![task("0", None)];
        for i in 1..2000 {
            let p = tasks[i - 1].id;
            tasks.push(task(&i.to_string(), Some(p)));
        }
        let last = tasks[1999].id;
        let doc = build(tasks, vec![], vec![]);
        let mut n = &doc.forest[0];
        let mut depth = 0;
        while let Some(c) = n.children.first() {
            n = c;
            depth += 1;
        }
        assert_eq!(depth, 1999);
        assert_eq!(n.id, last);
    }
}
