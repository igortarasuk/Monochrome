use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::BuildHasher;
use std::sync::Arc;

use mono_git::state::{Change, ChangeKind, Snapshot};

use crate::widgets::tree::{Expanded, Node, Row, flatten};

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub(crate) enum Section {
    Conflicted,
    Staged,
    Unstaged,
    Untracked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Group {
    Changes,
    Staged,
}

impl Group {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Group::Changes => "Changes",
            Group::Staged => "Staged",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Layout {
    #[default]
    Tree,
    List,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TreeId {
    Section(Group),
    Dir(Group, String),
    File {
        section: Section,
        path: String,
        marker: &'static str,
        note: Option<String>,
    },
}

fn change_marker(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "A",
        ChangeKind::Modified => "M",
        ChangeKind::Deleted => "D",
        ChangeKind::Renamed => "R",
        ChangeKind::TypeChanged => "T",
    }
}

fn weight(marker: &str) -> u8 {
    match marker {
        "C" => 6,
        "D" => 5,
        "A" => 4,
        "M" | "R" | "T" => 3,
        "U" => 2,
        _ => 1,
    }
}

#[derive(Default)]
struct DirBuild {
    dirs: BTreeMap<String, DirBuild>,
    files: Vec<(String, TreeId)>,
}

impl DirBuild {
    fn insert(&mut self, path: &str, id: TreeId) {
        let mut node = self;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                node.files.push((part.to_owned(), id));
                return;
            }
            node = node.dirs.entry(part.to_owned()).or_default();
        }
    }

    fn into_nodes(self, group: Group, prefix: &str) -> Vec<Node<TreeId>> {
        let mut out = Vec::new();
        for (name, dir) in self.dirs {
            let full = join(prefix, &name);
            let children = dir.into_nodes(group, &full);
            out.push(Node {
                id: TreeId::Dir(group, full),
                label: name,
                children,
            });
        }
        let mut files = self.files;
        files.sort_by(|a, b| a.0.cmp(&b.0));
        out.extend(files.into_iter().map(|(label, id)| Node {
            id,
            label,
            children: Vec::new(),
        }));
        out
    }
}

fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}/{name}")
    }
}

type Entry = (String, Section, &'static str, Option<String>);

fn entries(snapshot: &Snapshot) -> Vec<Entry> {
    let changes = |list: &[Change], section: Section| {
        list.iter()
            .map(|c| {
                let note = c.from.as_ref().map(|f| format!("from {f}"));
                (c.path.clone(), section, change_marker(c.kind), note)
            })
            .collect::<Vec<_>>()
    };
    let mut out: Vec<Entry> = snapshot
        .conflicted
        .iter()
        .map(|c| {
            let note = Some(c.kind.label().to_owned());
            (c.path.clone(), Section::Conflicted, "C", note)
        })
        .collect();
    out.extend(changes(&snapshot.unstaged, Section::Unstaged));
    out.extend(
        snapshot
            .untracked
            .iter()
            .map(|p| (p.clone(), Section::Untracked, "U", None)),
    );
    out.extend(changes(&snapshot.staged, Section::Staged));
    out
}

fn file_id((path, section, marker, note): Entry) -> TreeId {
    TreeId::File {
        section,
        path,
        marker,
        note,
    }
}

fn root(group: Group, children: Vec<Node<TreeId>>) -> Node<TreeId> {
    Node {
        id: TreeId::Section(group),
        label: group.title().to_owned(),
        children,
    }
}

fn flat(list: Vec<Entry>) -> Vec<Node<TreeId>> {
    let mut list = list;
    list.sort_by(|a, b| a.0.cmp(&b.0));
    list.into_iter()
        .map(|(path, section, marker, note)| {
            let (dir, name) = path.rsplit_once('/').unwrap_or(("", path.as_str()));
            let label = name.to_owned();
            let note = note.or_else(|| (!dir.is_empty()).then(|| dir.to_owned()));
            Node {
                id: file_id((path, section, marker, note)),
                label,
                children: Vec::new(),
            }
        })
        .collect()
}

pub(crate) fn build_tree(snapshot: &Snapshot, layout: Layout) -> Vec<Node<TreeId>> {
    let all = entries(snapshot);
    if all.is_empty() {
        return Vec::new();
    }
    match layout {
        Layout::Tree => {
            let mut seen = HashSet::new();
            let mut b = DirBuild::default();
            for e in all {
                if seen.insert(e.0.clone()) {
                    let path = e.0.clone();
                    b.insert(&path, file_id(e));
                }
            }
            vec![root(Group::Changes, b.into_nodes(Group::Changes, ""))]
        }
        Layout::List => {
            let (staged, rest): (Vec<Entry>, Vec<Entry>) =
                all.into_iter().partition(|e| e.1 == Section::Staged);
            let mut out = Vec::new();
            if !rest.is_empty() {
                out.push(root(Group::Changes, flat(rest)));
            }
            if !staged.is_empty() {
                out.push(root(Group::Staged, flat(staged)));
            }
            out
        }
    }
}

pub(crate) fn tree_rows<S: BuildHasher>(
    nodes: &[Node<TreeId>],
    collapsed: &HashSet<TreeId, S>,
) -> Vec<Row<TreeId>> {
    fn ids(nodes: &[Node<TreeId>], out: &mut Vec<TreeId>) {
        for n in nodes {
            if !n.children.is_empty() {
                out.push(n.id.clone());
                ids(&n.children, out);
            }
        }
    }
    let mut all = Vec::new();
    ids(nodes, &mut all);
    let expanded: Expanded<TreeId> = all.into_iter().filter(|i| !collapsed.contains(i)).collect();
    flatten(nodes, &expanded)
}

fn marks(nodes: &[Node<TreeId>]) -> (HashMap<TreeId, &'static str>, Vec<(Group, usize)>) {
    fn walk(n: &Node<TreeId>, dots: &mut HashMap<TreeId, &'static str>) -> (&'static str, usize) {
        if let TreeId::File { marker, .. } = &n.id {
            return (marker, 1);
        }
        let mut best = "";
        let mut count = 0;
        for c in &n.children {
            let (m, k) = walk(c, dots);
            count += k;
            if weight(m) > weight(best) {
                best = m;
            }
        }
        if matches!(n.id, TreeId::Dir(..)) {
            dots.insert(n.id.clone(), best);
        }
        (best, count)
    }
    let mut dots = HashMap::new();
    let mut groups = Vec::new();
    for n in nodes {
        let (_, count) = walk(n, &mut dots);
        if let TreeId::Section(g) = n.id {
            groups.push((g, count));
        }
    }
    (dots, groups)
}

pub(crate) fn first_file(nodes: &[Node<TreeId>]) -> Option<(Section, String)> {
    nodes.iter().find_map(|n| match &n.id {
        TreeId::File { section, path, .. } => Some((*section, path.clone())),
        _ => first_file(&n.children),
    })
}

pub(crate) fn in_snapshot(snapshot: &Snapshot, section: Section, path: &str) -> bool {
    match section {
        Section::Conflicted => snapshot.conflicted.iter().any(|c| c.path == path),
        Section::Staged => snapshot.staged.iter().any(|c| c.path == path),
        Section::Unstaged => snapshot.unstaged.iter().any(|c| c.path == path),
        Section::Untracked => snapshot.untracked.iter().any(|p| p == path),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TreeDoc {
    pub nodes: Arc<Vec<Node<TreeId>>>,
    pub rows: Vec<Row<TreeId>>,
    pub dots: Arc<HashMap<TreeId, &'static str>>,
    pub groups: Arc<Vec<(Group, usize)>>,
    pub layout: Layout,
}

impl TreeDoc {
    pub(crate) fn count(&self, group: Group) -> usize {
        self.groups
            .iter()
            .find(|(g, _)| *g == group)
            .map_or(0, |(_, n)| *n)
    }

    pub(crate) fn dot(&self, id: &TreeId) -> Option<&'static str> {
        self.dots.get(id).copied()
    }
}

pub(crate) fn tree_doc<S: BuildHasher>(
    snapshot: &Snapshot,
    collapsed: &HashSet<TreeId, S>,
    layout: Layout,
) -> TreeDoc {
    let nodes = build_tree(snapshot, layout);
    let (dots, groups) = marks(&nodes);
    let rows = tree_rows(&nodes, collapsed);
    TreeDoc {
        nodes: Arc::new(nodes),
        rows,
        dots: Arc::new(dots),
        groups: Arc::new(groups),
        layout,
    }
}

pub(crate) fn refold<S: BuildHasher>(doc: &TreeDoc, collapsed: &HashSet<TreeId, S>) -> TreeDoc {
    TreeDoc {
        rows: tree_rows(&doc.nodes, collapsed),
        ..doc.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{at, snap};
    use super::*;

    fn labels(rows: &[Row<TreeId>]) -> Vec<(usize, String)> {
        rows.iter().map(|r| (r.depth, r.label.clone())).collect()
    }

    fn want(rows: &[(usize, &str)]) -> Vec<(usize, String)> {
        rows.iter().map(|(d, l)| (*d, (*l).to_owned())).collect()
    }

    fn markers(rows: &[Row<TreeId>]) -> Vec<(Section, &'static str, Option<&str>)> {
        rows.iter()
            .filter_map(|r| match &r.id {
                TreeId::File {
                    section,
                    marker,
                    note,
                    ..
                } => Some((*section, *marker, note.as_deref())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_tree_lists_each_path_once_with_its_unstaged_side_first() {
        let s = snap();
        let doc = tree_doc(&s, &HashSet::new(), Layout::Tree);
        assert_eq!(
            labels(&doc.rows),
            want(&[
                (0, "Changes"),
                (1, "crates"),
                (2, "ui"),
                (3, "src"),
                (4, "views"),
                (5, "x.rs"),
                (1, "src"),
                (2, "a.rs"),
                (2, "new.rs"),
                (1, "c.txt"),
                (1, "notes.txt"),
            ])
        );
        assert_eq!(
            markers(&doc.rows),
            [
                (Section::Unstaged, "D", None),
                (Section::Unstaged, "M", None),
                (Section::Staged, "R", Some("from src/old.rs")),
                (Section::Conflicted, "C", Some("deleted by them")),
                (Section::Untracked, "U", None),
            ]
        );
        assert_eq!(doc.count(Group::Changes), 5);
        assert_eq!(doc.count(Group::Staged), 0);
        for r in &doc.rows {
            if let TreeId::File { section, path, .. } = &r.id {
                assert!(in_snapshot(&s, *section, path), "{path}");
            }
        }
    }

    #[test]
    fn a_folder_dot_takes_its_loudest_child() {
        let doc = tree_doc(&snap(), &HashSet::new(), Layout::Tree);
        let dir = |p: &str| TreeId::Dir(Group::Changes, p.into());
        assert_eq!(doc.dot(&dir("crates/ui/src/views")), Some("D"));
        assert_eq!(doc.dot(&dir("crates")), Some("D"), "every level");
        assert_eq!(doc.dot(&dir("src")), Some("M"));
        assert_eq!(doc.dot(&TreeId::Section(Group::Changes)), None);
        let order = ["C", "D", "A", "M", "U", "?"];
        for w in order.windows(2) {
            assert!(weight(w[0]) > weight(w[1]), "{w:?}");
        }
        assert_eq!(weight("R"), weight("M"));
    }

    #[test]
    fn a_list_has_changes_then_staged_with_the_folder_as_a_note() {
        let doc = tree_doc(&snap(), &HashSet::new(), Layout::List);
        assert_eq!(
            labels(&doc.rows),
            want(&[
                (0, "Changes"),
                (1, "c.txt"),
                (1, "x.rs"),
                (1, "notes.txt"),
                (1, "a.rs"),
                (0, "Staged"),
                (1, "a.rs"),
                (1, "new.rs"),
            ])
        );
        let notes: Vec<Option<&str>> = markers(&doc.rows).iter().map(|m| m.2).collect();
        assert_eq!(
            notes,
            [
                Some("deleted by them"),
                Some("crates/ui/src/views"),
                None,
                Some("src"),
                Some("src"),
                Some("from src/old.rs"),
            ]
        );
        assert_eq!(
            (doc.count(Group::Changes), doc.count(Group::Staged)),
            (4, 2)
        );
        assert!(doc.dots.is_empty());
    }

    #[test]
    fn collapsing_hides_children_and_clean_tree_is_empty() {
        let s = snap();
        let nodes = build_tree(&s, Layout::Tree);
        let collapsed: HashSet<TreeId> = [TreeId::Dir(Group::Changes, "src".into())].into();
        let rows = tree_rows(&nodes, &collapsed);
        assert!(!rows.iter().any(|r| r.label == "new.rs"));
        assert_eq!(
            first_file(&nodes),
            Some((Section::Unstaged, "crates/ui/src/views/x.rs".into()))
        );
        let mut clean = s;
        clean.staged.clear();
        clean.unstaged.clear();
        clean.untracked.clear();
        clean.conflicted.clear();
        for layout in [Layout::Tree, Layout::List] {
            assert!(build_tree(&clean, layout).is_empty());
        }
        assert_eq!(first_file(&build_tree(&clean, Layout::Tree)), None);
        assert_eq!(Group::Staged.title(), "Staged");
    }

    #[test]
    fn refold_keeps_nodes_and_changes_rows() {
        let t = tree_doc(&at(1), &HashSet::new(), Layout::Tree);
        let folded = refold(&t, &[TreeId::Section(Group::Changes)].into());
        assert!(Arc::ptr_eq(&t.nodes, &folded.nodes));
        assert!(folded.rows.len() < t.rows.len());
        assert_eq!(folded.groups, t.groups);
    }
}
