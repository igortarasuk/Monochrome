mod act;
pub(crate) mod menu;
pub(crate) mod ops;

pub(crate) use act::{ExplorerKey, Line, Prompt, PromptKind, lines};

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use mono_git::parse::ignore::IgnoreRule;
use mono_git::read::DirEntry;
use mono_git::state::{ChangeKind, Snapshot};

use super::error::ErrorCard;
use super::generation::Gen;
use super::{Effect, RepoModel};
use crate::widgets::tree::Row;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Mark {
    Conflicted,
    Deleted,
    Modified,
    Renamed,
    TypeChanged,
    Added,
    Untracked,
}

impl Mark {
    pub(crate) fn letter(self) -> &'static str {
        match self {
            Mark::Conflicted => "!",
            Mark::Deleted => "D",
            Mark::Modified => "M",
            Mark::Renamed => "R",
            Mark::TypeChanged => "T",
            Mark::Added => "A",
            Mark::Untracked => "?",
        }
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Mark::Conflicted => "conflicted",
            Mark::Deleted => "deleted",
            Mark::Modified => "modified",
            Mark::Renamed => "renamed",
            Mark::TypeChanged => "type changed",
            Mark::Added => "added",
            Mark::Untracked => "untracked",
        }
    }

    pub(crate) fn of(kind: ChangeKind) -> Self {
        match kind {
            ChangeKind::Added => Mark::Added,
            ChangeKind::Modified => Mark::Modified,
            ChangeKind::Deleted => Mark::Deleted,
            ChangeKind::Renamed => Mark::Renamed,
            ChangeKind::TypeChanged => Mark::TypeChanged,
        }
    }
}

fn strongest(a: Option<Mark>, b: Mark) -> Mark {
    a.map_or(b, |a| a.min(b))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Counts {
    pub conflicted: u32,
    pub deleted: u32,
    pub modified: u32,
    pub renamed: u32,
    pub type_changed: u32,
    pub added: u32,
    pub untracked: u32,
}

impl Counts {
    fn add(&mut self, mark: Mark) {
        let n = match mark {
            Mark::Conflicted => &mut self.conflicted,
            Mark::Deleted => &mut self.deleted,
            Mark::Modified => &mut self.modified,
            Mark::Renamed => &mut self.renamed,
            Mark::TypeChanged => &mut self.type_changed,
            Mark::Added => &mut self.added,
            Mark::Untracked => &mut self.untracked,
        };
        *n += 1;
    }

    pub(crate) fn text(self) -> Option<String> {
        let parts: Vec<String> = [
            (self.conflicted, "conflicted"),
            (self.deleted, "deleted"),
            (self.modified, "modified"),
            (self.renamed, "renamed"),
            (self.type_changed, "type changed"),
            (self.added, "added"),
            (self.untracked, "untracked"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, w)| format!("{n} {w}"))
        .collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

fn key(path: &str) -> &str {
    path.trim_end_matches('/')
}

fn file_marks(snapshot: &Snapshot) -> HashMap<String, Mark> {
    let mut out: HashMap<String, Mark> = HashMap::new();
    let mut put = |path: &str, mark: Mark| {
        let m = out.entry(key(path).to_owned()).or_insert(mark);
        *m = strongest(Some(*m), mark);
    };
    for c in &snapshot.conflicted {
        put(&c.path, Mark::Conflicted);
    }
    for c in snapshot.staged.iter().chain(&snapshot.unstaged) {
        put(&c.path, Mark::of(c.kind));
    }
    for p in &snapshot.untracked {
        put(p, Mark::Untracked);
    }
    out
}

pub(super) fn committed_marks(c: &mono_git::committed::Committed) -> HashMap<String, Mark> {
    change_marks(&c.changes)
}

pub(crate) fn change_marks(changes: &[mono_git::state::Change]) -> HashMap<String, Mark> {
    let mut out: HashMap<String, Mark> = HashMap::new();
    for ch in changes {
        let mark = Mark::of(ch.kind);
        let mut p = key(&ch.path);
        loop {
            let m = out.entry(p.to_owned()).or_insert(mark);
            *m = strongest(Some(*m), mark);
            match p.rfind('/') {
                Some(ix) => p = &p[..ix],
                None => break,
            }
        }
    }
    out
}

pub(crate) fn rollup(snapshot: &Snapshot) -> (HashMap<String, Mark>, HashMap<String, Counts>) {
    let files = file_marks(snapshot);
    let mut marks = files.clone();
    let mut counts: HashMap<String, Counts> = HashMap::new();
    for (path, mark) in &files {
        let mut p = path.as_str();
        while let Some(ix) = p.rfind('/') {
            p = &p[..ix];
            let m = marks.entry(p.to_owned()).or_insert(*mark);
            *m = strongest(Some(*m), *mark);
            counts.entry(p.to_owned()).or_default().add(*mark);
        }
    }
    (marks, counts)
}

#[cfg(test)]
pub(crate) fn marks(snapshot: &Snapshot) -> HashMap<String, Mark> {
    rollup(snapshot).0
}

pub(crate) fn removed_paths(prev: Option<&Snapshot>, next: &Snapshot) -> HashSet<String> {
    let untracked: HashSet<&str> = next.untracked.iter().map(String::as_str).collect();
    let mut out = HashSet::new();
    for c in &next.unstaged {
        if c.kind == ChangeKind::Deleted {
            out.insert(c.path.clone());
        }
    }
    for c in &next.staged {
        if c.kind == ChangeKind::Deleted && !untracked.contains(c.path.as_str()) {
            out.insert(c.path.clone());
        }
        if c.kind == ChangeKind::Renamed
            && let Some(from) = &c.from
            && !untracked.contains(from.as_str())
        {
            out.insert(from.clone());
        }
    }
    if let Some(prev) = prev {
        let mentioned: HashSet<&str> = next
            .staged
            .iter()
            .chain(&next.unstaged)
            .map(|c| c.path.as_str())
            .chain(next.conflicted.iter().map(|c| c.path.as_str()))
            .chain(untracked.iter().copied())
            .collect();
        for p in &prev.untracked {
            if !mentioned.contains(p.as_str()) {
                out.insert(p.clone());
            }
        }
    }
    out
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ExplorerId {
    pub path: String,
    pub dir: bool,
    pub ignored: bool,
    pub lossy: bool,
    pub mark: Option<Mark>,
    pub counts: Option<Counts>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Listing {
    pub generation: u64,
    pub seq: u64,
    pub entries: Arc<Vec<DirEntry>>,
    pub base: Option<Arc<Snapshot>>,
}

#[derive(Clone, Debug)]
pub(crate) struct LayoutInput {
    pub generation: u64,
    pub seq: u64,
    pub snapshot: Arc<Snapshot>,
    pub listings: HashMap<String, Listing>,
    pub expanded: BTreeSet<String>,
    pub show_ignored: bool,
}

fn snapshot_paths(s: &Snapshot) -> impl Iterator<Item = &str> {
    s.staged
        .iter()
        .chain(&s.unstaged)
        .flat_map(|c| std::iter::once(c.path.as_str()).chain(c.from.as_deref()))
        .chain(s.conflicted.iter().map(|c| c.path.as_str()))
        .chain(s.untracked.iter().map(String::as_str))
}

#[derive(Default)]
struct Gone {
    paths: HashSet<String>,
    dirs: HashSet<String>,
}

impl Gone {
    fn new(base: Option<&Snapshot>, next: &Snapshot) -> Self {
        let paths = removed_paths(base, next);
        let mut seen: HashSet<&str> = HashSet::new();
        let mut live: HashSet<&str> = HashSet::new();
        let all = base
            .into_iter()
            .flat_map(snapshot_paths)
            .chain(snapshot_paths(next));
        for p in all {
            let gone = paths.contains(p);
            let mut d = p;
            while let Some(ix) = d.rfind('/') {
                d = &d[..ix];
                seen.insert(d);
                if !gone {
                    live.insert(d);
                }
            }
        }
        let dirs = seen.difference(&live).map(|d| (*d).to_owned()).collect();
        Self { paths, dirs }
    }

    fn hides(&self, path: &str, dir: bool) -> bool {
        self.paths.contains(path) || (dir && self.dirs.contains(path))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ExplorerDoc {
    pub seq: u64,
    pub rows: Vec<Row<ExplorerId>>,
}

impl ExplorerDoc {
    pub(crate) fn row(&self, path: &str) -> Option<&Row<ExplorerId>> {
        self.rows.iter().find(|r| r.id.path == path)
    }
}

pub(crate) fn layout(input: &LayoutInput) -> ExplorerDoc {
    fn walk(
        input: &LayoutInput,
        marks: &HashMap<String, Mark>,
        counts: &HashMap<String, Counts>,
        gone: &mut HashMap<u64, Gone>,
        dir: &str,
        depth: usize,
        out: &mut Vec<Row<ExplorerId>>,
    ) {
        let Some(listing) = input.listings.get(dir) else {
            return;
        };
        let stale = listing.generation < input.generation;
        if stale {
            let key = listing.base.as_ref().map_or(0, |b| b.generation);
            gone.entry(key)
                .or_insert_with(|| Gone::new(listing.base.as_deref(), &input.snapshot));
        }
        for e in listing.entries.iter() {
            let path = join(dir, &e.name);
            let key = listing.base.as_ref().map_or(0, |b| b.generation);
            if stale && gone.get(&key).is_some_and(|g| g.hides(&path, e.dir)) {
                continue;
            }
            if e.ignored && !input.show_ignored {
                continue;
            }
            let open = e.dir && input.expanded.contains(&path);
            out.push(Row {
                id: ExplorerId {
                    mark: marks.get(&path).copied(),
                    counts: counts.get(&path).copied(),
                    path: path.clone(),
                    dir: e.dir,
                    ignored: e.ignored,
                    lossy: e.lossy,
                },
                label: e.name.clone(),
                depth,
                has_children: e.dir,
                expanded: open,
            });
            if open {
                walk(input, marks, counts, gone, &path, depth + 1, out);
            }
        }
    }
    let (marks, counts) = rollup(&input.snapshot);
    let mut gone = HashMap::new();
    let mut rows = Vec::new();
    walk(input, &marks, &counts, &mut gone, "", 0, &mut rows);
    ExplorerDoc {
        seq: input.seq,
        rows,
    }
}

const RECENT: usize = 8;

#[derive(Debug)]
pub(crate) struct Explorer {
    pub expanded: BTreeSet<String>,
    pub listings: HashMap<String, Listing>,
    pub pending: HashMap<String, u64>,
    pub doc: Gen<ExplorerDoc>,
    recent: Vec<Arc<Snapshot>>,
    seq: u64,
    shown: u64,
    pub error: Option<ErrorCard>,
    rules: HashMap<String, (u64, Arc<HashMap<String, IgnoreRule>>)>,
    pub show_ignored: bool,
    pub selected: Option<String>,
    pub focused: bool,
    pub prompt: Option<Prompt>,
    pub clipboard: Option<(ops::ClipMode, Vec<String>)>,
    pub menu: Option<menu::Open>,
    pub confirm_delete: Option<String>,
    pub notice: Option<String>,
    asked: u64,
}

impl Default for Explorer {
    fn default() -> Self {
        Self {
            expanded: [String::new()].into(),
            listings: HashMap::new(),
            pending: HashMap::new(),
            doc: Gen::default(),
            recent: Vec::new(),
            seq: 0,
            shown: 0,
            error: None,
            rules: HashMap::new(),
            show_ignored: true,
            selected: None,
            focused: false,
            prompt: None,
            clipboard: None,
            menu: None,
            confirm_delete: None,
            notice: None,
            asked: 0,
        }
    }
}

impl Explorer {
    fn next_ask(&mut self) -> u64 {
        self.asked += 1;
        self.asked
    }

    pub(crate) fn rule_of(&self, path: &str) -> Option<&IgnoreRule> {
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        self.rules.get(dir)?.1.get(name)
    }

    pub(crate) fn tooltip(&self, id: &ExplorerId) -> Option<String> {
        if id.ignored {
            return Some(match self.rule_of(&id.path) {
                Some(rule) => format!("ignored by {}", rule.describe()),
                None => "ignored".to_owned(),
            });
        }
        if let Some(text) = id.counts.and_then(Counts::text) {
            return Some(text);
        }
        id.mark.map(|m| m.word().to_owned())
    }

    pub(crate) fn open_dirs(&self) -> Vec<String> {
        self.expanded
            .iter()
            .filter(|d| {
                let mut p = d.as_str();
                while let Some(ix) = p.rfind('/') {
                    p = &p[..ix];
                    if !self.expanded.contains(p) {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn settled(&self) -> bool {
        self.pending.is_empty() && self.doc.get().is_some() && self.shown == self.seq
    }
}

impl RepoModel {
    pub(crate) fn explorer_live(&self) -> bool {
        self.explorer.doc.live(self.latest()).is_some()
    }

    fn layout_explorer(&mut self) -> Vec<Effect> {
        let Some(snapshot) = self.snapshot.clone() else {
            return Vec::new();
        };
        let x = &mut self.explorer;
        x.seq += 1;
        vec![Effect::LayoutExplorer(Box::new(LayoutInput {
            generation: snapshot.generation,
            seq: x.seq,
            snapshot,
            listings: x.listings.clone(),
            expanded: x.expanded.clone(),
            show_ignored: x.show_ignored,
        }))]
    }

    fn list(&mut self, dir: String) -> Effect {
        let g = self.latest();
        self.explorer.pending.insert(dir.clone(), g);
        Effect::ListDir(g, self.explorer.next_ask(), dir)
    }

    pub(super) fn explorer_snapshot(&mut self) -> Vec<Effect> {
        if let Some(s) = &self.snapshot {
            let recent = &mut self.explorer.recent;
            recent.push(s.clone());
            if recent.len() > RECENT {
                recent.remove(0);
            }
        }
        self.explorer.pending.clear();
        let mut fx: Vec<Effect> = self
            .explorer
            .open_dirs()
            .into_iter()
            .map(|d| self.list(d))
            .collect();
        fx.extend(self.layout_explorer());
        fx
    }

    fn live_row(&self, path: &str) -> Option<&Row<ExplorerId>> {
        self.explorer
            .doc
            .live(self.latest())
            .and_then(|d| d.row(path))
            .filter(|r| !r.id.lossy)
    }

    pub(super) fn expand_dir(&mut self, dir: &str) -> Vec<Effect> {
        if !self.live_row(dir).is_some_and(|r| r.id.dir) {
            return Vec::new();
        }
        self.explorer.selected = Some(dir.to_owned());
        self.explorer.focused = true;
        let mut fx = Vec::new();
        if !self.explorer.expanded.remove(dir) {
            self.explorer.expanded.insert(dir.to_owned());
            let latest = self.latest();
            let below = format!("{dir}/");
            let stale: Vec<String> = self
                .explorer
                .open_dirs()
                .into_iter()
                .filter(|d| d == dir || d.starts_with(&below))
                .filter(|d| {
                    self.explorer
                        .listings
                        .get(d)
                        .is_none_or(|l| l.generation < latest)
                })
                .collect();
            for d in stale {
                self.explorer.pending.insert(d.clone(), latest);
                fx.push(Effect::ListDir(latest, self.explorer.next_ask(), d));
            }
        }
        fx.extend(self.layout_explorer());
        fx
    }

    pub(super) fn listed(
        &mut self,
        generation: u64,
        seq: u64,
        dir: String,
        result: Result<Option<Arc<Vec<DirEntry>>>, ErrorCard>,
    ) -> Vec<Effect> {
        let x = &mut self.explorer;
        if x.pending
            .get(&dir)
            .is_some_and(|asked| generation >= *asked)
        {
            x.pending.remove(&dir);
        }
        if x.listings
            .get(&dir)
            .is_some_and(|l| (l.seq, l.generation) > (seq, generation))
        {
            return Vec::new();
        }
        let close = |x: &mut Explorer| {
            let below = format!("{dir}/");
            let under = |d: &String| *d == dir || d.starts_with(&below);
            x.listings.retain(|d, _| !under(d));
            if !dir.is_empty() {
                x.expanded.retain(|d| !under(d));
            }
        };
        let mut asks = Vec::new();
        match result {
            Ok(Some(entries)) => {
                x.error = None;
                let base = x
                    .recent
                    .iter()
                    .find(|s| s.generation == generation)
                    .cloned();
                let ignored: Vec<(String, bool)> = entries
                    .iter()
                    .filter(|e| e.ignored && !e.lossy)
                    .map(|e| (e.name.clone(), e.dir))
                    .collect();
                if !ignored.is_empty() {
                    asks.push(Effect::IgnoreRules(generation, dir.clone(), ignored));
                }
                x.listings.insert(
                    dir,
                    Listing {
                        generation,
                        seq,
                        entries,
                        base,
                    },
                );
            }
            Ok(None) => close(x),
            Err(e) => {
                close(x);
                x.error = Some(e);
            }
        }
        let mut fx = asks;
        fx.extend(self.layout_explorer());
        fx
    }

    pub(super) fn ignore_rules(
        &mut self,
        generation: u64,
        dir: String,
        rules: Vec<(String, IgnoreRule)>,
    ) {
        let newer = self
            .explorer
            .rules
            .get(&dir)
            .is_none_or(|(g, _)| generation >= *g);
        if newer {
            self.explorer
                .rules
                .insert(dir, (generation, Arc::new(rules.into_iter().collect())));
        }
    }

    pub(super) fn set_show_ignored(&mut self, show: bool) -> Vec<Effect> {
        if self.explorer.show_ignored == show {
            return Vec::new();
        }
        self.explorer.show_ignored = show;
        self.layout_explorer()
    }

    pub(super) fn explorer_laid(&mut self, generation: u64, doc: Arc<ExplorerDoc>) {
        let x = &mut self.explorer;
        let seq = doc.seq;
        if seq > x.shown && x.doc.offer_newer(generation, doc) {
            x.shown = seq;
        }
    }

    pub(super) fn open_worktree(&mut self, rel: &str) -> Vec<Effect> {
        if !super::super::file::inside(rel) {
            return Vec::new();
        }
        self.show_file(rel, false);
        self.activated()
    }

    pub(super) fn open_file(&mut self, rel: &str) -> Vec<Effect> {
        if self.live_row(rel).is_none_or(|r| r.id.dir) {
            return Vec::new();
        }
        self.explorer.focused = true;
        self.show_file(rel, false);
        self.activated()
    }
}

#[cfg(test)]
mod tests {
    use super::super::Msg;
    use super::super::fixtures::{at, opened, snap};
    use super::*;
    use crate::tabs::Tab;
    use mono_git::state::{Change, Conflict, ConflictKind};

    fn e(name: &str, dir: bool, ignored: bool) -> DirEntry {
        DirEntry {
            name: name.into(),
            dir,
            ignored,
            lossy: false,
        }
    }

    #[test]
    fn marks_are_letters_and_ordered_by_strength() {
        let all = [
            (Mark::Conflicted, "!"),
            (Mark::Deleted, "D"),
            (Mark::Modified, "M"),
            (Mark::Renamed, "R"),
            (Mark::TypeChanged, "T"),
            (Mark::Added, "A"),
            (Mark::Untracked, "?"),
        ];
        for (ix, (m, l)) in all.iter().enumerate() {
            assert_eq!(m.letter(), *l);
            for (n, _) in &all[ix..] {
                assert_eq!(strongest(Some(*n), *m), *m, "{m:?} beats {n:?}");
                assert_eq!(strongest(Some(*m), *n), *m);
            }
        }
        assert_eq!(strongest(None, Mark::Added), Mark::Added);
        for (k, m) in [
            (ChangeKind::Added, Mark::Added),
            (ChangeKind::Modified, Mark::Modified),
            (ChangeKind::Deleted, Mark::Deleted),
            (ChangeKind::Renamed, Mark::Renamed),
            (ChangeKind::TypeChanged, Mark::TypeChanged),
        ] {
            assert_eq!(Mark::of(k), m);
        }
    }

    #[test]
    fn a_folder_carries_the_strongest_mark_below_it() {
        let m = marks(&snap());
        let table = [
            ("src", Some(Mark::Modified)),
            ("src/a.rs", Some(Mark::Modified)),
            ("src/new.rs", Some(Mark::Renamed)),
            ("crates", Some(Mark::Deleted)),
            ("crates/ui/src/views", Some(Mark::Deleted)),
            ("crates/ui/src/views/x.rs", Some(Mark::Deleted)),
            ("notes.txt", Some(Mark::Untracked)),
            ("c.txt", Some(Mark::Conflicted)),
            ("docs", None),
            ("", None),
        ];
        for (path, want) in table {
            assert_eq!(m.get(path).copied(), want, "{path}");
        }
        let mut s = snap();
        s.conflicted.push(Conflict {
            path: "src/deep/c.rs".into(),
            kind: ConflictKind::BothModified,
        });
        assert_eq!(marks(&s).get("src"), Some(&Mark::Conflicted));
    }

    #[test]
    fn removed_paths_are_what_the_snapshot_shows_gone() {
        let ch = |p: &str, kind, from: Option<&str>| Change {
            path: p.into(),
            kind,
            from: from.map(Into::into),
        };
        let mut prev = snap();
        prev.untracked = vec!["gone.txt".into(), "added.txt".into(), "kept.txt".into()];
        let mut next = snap();
        next.unstaged = vec![ch("del.rs", ChangeKind::Deleted, None)];
        next.staged = vec![
            ch("rm.rs", ChangeKind::Deleted, None),
            ch("cached.rs", ChangeKind::Deleted, None),
            ch("new.rs", ChangeKind::Renamed, Some("old.rs")),
            ch("added.txt", ChangeKind::Added, None),
        ];
        next.untracked = vec!["cached.rs".into(), "kept.txt".into()];
        next.conflicted.clear();
        let got = removed_paths(Some(&prev), &next);
        let want: HashSet<String> = ["del.rs", "rm.rs", "old.rs", "gone.txt"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(got, want);
        let first = removed_paths(None, &next);
        assert!(first.contains("del.rs") && !first.contains("gone.txt"));
    }

    fn listing(generation: u64, entries: Vec<DirEntry>) -> Listing {
        Listing {
            generation,
            seq: 0,
            entries: Arc::new(entries),
            base: None,
        }
    }

    fn input(generation: u64) -> LayoutInput {
        let mut s = snap();
        s.generation = generation;
        LayoutInput {
            generation,
            seq: 1,
            snapshot: Arc::new(s),
            listings: [
                (
                    String::new(),
                    listing(
                        generation,
                        vec![
                            e("src", true, false),
                            e("target", true, true),
                            e("c.txt", false, false),
                            e("notes.txt", false, false),
                        ],
                    ),
                ),
                (
                    "src".to_owned(),
                    listing(
                        generation,
                        vec![e("a.rs", false, false), e("lib.rs", false, false)],
                    ),
                ),
            ]
            .into(),
            expanded: [String::new(), "src".to_owned()].into(),
            show_ignored: true,
        }
    }

    fn shown(doc: &ExplorerDoc) -> Vec<(usize, &str, Option<&str>)> {
        doc.rows
            .iter()
            .map(|r| (r.depth, r.id.path.as_str(), r.id.mark.map(Mark::letter)))
            .collect()
    }

    #[test]
    fn layout_walks_open_directories_with_marks() {
        let doc = layout(&input(3));
        assert_eq!(
            shown(&doc),
            [
                (0, "src", Some("M")),
                (1, "src/a.rs", Some("M")),
                (1, "src/lib.rs", None),
                (0, "target", None),
                (0, "c.txt", Some("!")),
                (0, "notes.txt", Some("?")),
            ]
        );
        assert!(doc.rows[0].expanded && doc.rows[0].has_children);
        assert!(doc.rows[3].id.ignored && !doc.rows[3].expanded);
        assert_eq!(
            doc.row("src/lib.rs").map(|r| r.label.as_str()),
            Some("lib.rs")
        );
        assert!(doc.row("nope").is_none());
        let mut closed = input(3);
        closed.expanded.remove("src");
        assert_eq!(layout(&closed).rows.len(), 4);
    }

    fn deep(snapshot: Snapshot) -> LayoutInput {
        let dirs = [
            "",
            "crates",
            "crates/ui",
            "crates/ui/src",
            "crates/ui/src/views",
        ];
        let mut listings = HashMap::new();
        for (ix, d) in dirs.iter().enumerate() {
            let child = dirs
                .get(ix + 1)
                .map_or("repo", |c| c.rsplit('/').next().unwrap());
            listings.insert(
                (*d).to_owned(),
                listing(1, vec![e(child, true, false), e("plain.txt", false, false)]),
            );
        }
        listings.insert(
            "crates/ui/src/views/repo".to_owned(),
            listing(
                1,
                vec![e("editor.rs", false, false), e("mod.rs", false, false)],
            ),
        );
        let mut expanded: BTreeSet<String> = dirs.iter().map(|d| (*d).to_owned()).collect();
        expanded.insert("crates/ui/src/views/repo".into());
        LayoutInput {
            generation: 1,
            seq: 1,
            snapshot: Arc::new(snapshot),
            listings,
            expanded,
            show_ignored: true,
        }
    }

    #[test]
    fn a_changed_file_deep_in_the_tree_and_every_ancestor_are_marked() {
        const FILE: &str = "crates/ui/src/views/repo/editor.rs";
        let kinds = [
            (ChangeKind::Modified, "M"),
            (ChangeKind::Added, "A"),
            (ChangeKind::Deleted, "D"),
            (ChangeKind::Renamed, "R"),
            (ChangeKind::TypeChanged, "T"),
        ];
        for (kind, letter) in kinds {
            let mut s = snap();
            s.staged.clear();
            s.unstaged = vec![Change {
                path: FILE.into(),
                kind,
                from: None,
            }];
            s.untracked.clear();
            s.conflicted.clear();
            let doc = layout(&deep(s));
            let mut path = String::new();
            for part in FILE.split('/') {
                path = if path.is_empty() {
                    part.to_owned()
                } else {
                    format!("{path}/{part}")
                };
                let Some(row) = doc.row(&path) else {
                    panic!("no row {path}");
                };
                assert_eq!(
                    row.id.mark.map(Mark::letter),
                    Some(letter),
                    "{path} {kind:?}"
                );
            }
            assert_eq!(
                doc.row("crates/ui/src/views/repo/mod.rs").unwrap().id.mark,
                None
            );
        }
        let mut s = snap();
        s.staged.clear();
        s.unstaged.clear();
        s.conflicted.clear();
        s.untracked = vec![FILE.into()];
        let doc = layout(&deep(s));
        for p in ["crates", "crates/ui/src/views/repo", FILE] {
            assert_eq!(doc.row(p).unwrap().id.mark, Some(Mark::Untracked), "{p}");
        }
    }

    #[test]
    fn a_stale_listing_never_shows_a_path_the_snapshot_shows_gone() {
        let mut i = input(3);
        for l in i.listings.values_mut() {
            l.generation = 2;
        }
        let mut s = (*i.snapshot).clone();
        s.unstaged.push(Change {
            path: "src/lib.rs".into(),
            kind: ChangeKind::Deleted,
            from: None,
        });
        i.snapshot = Arc::new(s);
        assert!(layout(&i).row("src/lib.rs").is_none(), "no ghost path");
        for l in i.listings.values_mut() {
            l.generation = 3;
        }
        assert!(layout(&i).row("src/lib.rs").is_some());
    }

    #[test]
    fn paths_join_under_the_root_and_a_folder() {
        assert_eq!(join("", "a"), "a");
        assert_eq!(join("a/b", "c"), "a/b/c");
    }

    #[test]
    fn open_dirs_skip_those_under_a_closed_one() {
        let mut x = Explorer::default();
        x.expanded
            .extend(["a".to_owned(), "a/b".to_owned(), "c/d".to_owned()]);
        assert_eq!(x.open_dirs(), ["", "a", "a/b"]);
    }

    pub(super) fn explored() -> RepoModel {
        let (mut m, _) = opened();
        m.explorer.expanded.insert("src".into());
        for (dir, l) in input(1).listings {
            m.update(Msg::Listed(1, 0, dir, Ok(Some(l.entries))));
        }
        let mut i = input(1);
        i.snapshot = at(1);
        i.seq = m.explorer.seq;
        m.update(Msg::ExplorerLaid(1, Arc::new(layout(&i))));
        m
    }

    fn kinds(fx: &[Effect]) -> Vec<&'static str> {
        super::super::fixtures::kinds(fx)
    }

    #[test]
    fn msg_listed_takes_newer_results_and_drops_older_ones() {
        let (mut m, fx) = opened();
        assert!(kinds(&fx).contains(&"list"), "the root is listed at once");
        assert!(m.explorer.pending.contains_key(""));
        let fx = m.update(Msg::Listed(
            1,
            0,
            String::new(),
            Ok(Some(Arc::new(vec![e("a", false, false)]))),
        ));
        assert_eq!(kinds(&fx), ["layout"]);
        assert!(m.explorer.pending.is_empty());
        m.update(Msg::Changed(at(2)));
        m.update(Msg::Listed(
            2,
            0,
            String::new(),
            Ok(Some(Arc::new(vec![e("b", false, false)]))),
        ));
        let older = m.update(Msg::Listed(1, 0, String::new(), Ok(Some(Arc::new(vec![])))));
        assert!(older.is_empty(), "older than the stored listing");
        assert_eq!(m.explorer.listings[""].entries[0].name, "b");
        m.explorer.expanded.insert("gone".into());
        m.update(Msg::Listed(
            2,
            0,
            "gone".into(),
            Err(ErrorCard::plain("Cannot list", "x")),
        ));
        assert!(!m.explorer.expanded.contains("gone"));
        assert_eq!(
            m.explorer.error.as_ref().map(|e| e.detail.as_str()),
            Some("x")
        );
    }

    #[test]
    fn msg_explorer_laid_keeps_the_newest_layout() {
        let mut m = explored();
        assert!(m.explorer_live() && m.explorer.settled());
        let newest = m.explorer.doc.get().unwrap().clone();
        let mut old = (*newest).clone();
        old.seq = 0;
        old.rows.clear();
        m.update(Msg::ExplorerLaid(1, Arc::new(old)));
        assert!(Arc::ptr_eq(m.explorer.doc.get().unwrap(), &newest));
        m.update(Msg::Changed(at(2)));
        assert!(!m.explorer_live() && !m.explorer.settled());
        let mut i = input(2);
        i.snapshot = at(2);
        i.seq = m.explorer.seq;
        m.update(Msg::ExplorerLaid(2, Arc::new(layout(&i))));
        assert!(m.explorer_live());
    }

    #[test]
    fn msg_expand_dir_lists_and_lays_out_only_on_a_live_row() {
        let mut m = explored();
        assert_eq!(kinds(&m.update(Msg::ExpandDir("src".into()))), ["layout"]);
        assert!(!m.explorer.expanded.contains("src"));
        assert_eq!(kinds(&m.update(Msg::ExpandDir("src".into()))), ["layout"]);
        let fx = m.update(Msg::ExpandDir("target".into()));
        assert_eq!(kinds(&fx), ["list", "layout"]);
        assert!(m.update(Msg::ExpandDir("c.txt".into())).is_empty());
        assert!(m.update(Msg::ExpandDir("nope".into())).is_empty());
        m.update(Msg::Changed(at(2)));
        assert!(m.update(Msg::ExpandDir("src".into())).is_empty());
    }

    #[test]
    fn msg_open_file_opens_a_tab_and_reads_it() {
        let mut m = explored();
        let fx = m.update(Msg::OpenFile("src/lib.rs".into()));
        assert_eq!(kinds(&fx), ["load-doc", "read-base"]);
        assert_eq!(m.tabs.active(), Some(&Tab::File("src/lib.rs".into())));
        assert!(
            m.update(Msg::OpenFile("src".into())).is_empty(),
            "a directory"
        );
        m.update(Msg::Changed(at(2)));
        assert!(
            m.update(Msg::OpenFile("c.txt".into())).is_empty(),
            "stale rows"
        );
    }

    #[test]
    fn a_listing_overtaken_by_a_snapshot_still_fills_an_empty_directory() {
        let (mut m, _) = opened();
        m.update(Msg::Changed(at(2)));
        m.update(Msg::Listed(
            1,
            0,
            String::new(),
            Ok(Some(Arc::new(vec![e("a", false, false)]))),
        ));
        assert_eq!(m.explorer.listings.get("").map(|l| l.generation), Some(1));
        assert!(
            m.explorer.pending.contains_key(""),
            "2's answer is still awaited"
        );
        m.update(Msg::Listed(
            2,
            0,
            String::new(),
            Ok(Some(Arc::new(vec![e("b", false, false)]))),
        ));
        assert!(m.explorer.pending.is_empty());
        m.update(Msg::Listed(1, 0, String::new(), Ok(Some(Arc::new(vec![])))));
        assert_eq!(m.explorer.listings[""].entries[0].name, "b");
    }

    #[test]
    fn a_layout_of_an_older_snapshot_is_shown_until_a_newer_one() {
        let mut m = explored();
        m.update(Msg::Changed(at(2)));
        let mut i = input(1);
        i.snapshot = at(1);
        i.seq = m.explorer.seq;
        let shown = m.explorer.doc.get().unwrap().clone();
        m.update(Msg::ExplorerLaid(1, Arc::new(layout(&i))));
        assert!(!Arc::ptr_eq(m.explorer.doc.get().unwrap(), &shown));
        assert!(!m.explorer_live(), "drawn, not acted on");
    }

    #[test]
    fn a_deleted_directory_leaves_a_stale_listing_at_once() {
        let mut i = input(3);
        for l in i.listings.values_mut() {
            l.generation = 2;
        }
        let mut s = (*i.snapshot).clone();
        s.staged.clear();
        s.unstaged = ["src/a.rs", "src/lib.rs"]
            .iter()
            .map(|p| Change {
                path: (*p).into(),
                kind: ChangeKind::Deleted,
                from: None,
            })
            .collect();
        i.snapshot = Arc::new(s);
        assert!(layout(&i).row("src").is_none(), "no ghost directory");
    }

    #[test]
    fn a_deleted_open_directory_closes_without_a_card() {
        let mut m = explored();
        m.explorer.expanded.insert("src/deep".into());
        m.update(Msg::Changed(at(2)));
        m.update(Msg::Listed(2, 0, "src".into(), Ok(None)));
        assert!(m.explorer.error.is_none(), "gone is not an error");
        assert!(!m.explorer.expanded.contains("src"));
        assert!(!m.explorer.expanded.contains("src/deep"));
        assert!(!m.explorer.listings.contains_key("src"));
        assert!(m.explorer.listings.contains_key(""));
    }

    #[test]
    fn an_untracked_file_gone_since_the_listing_is_left_out() {
        let mut i = input(3);
        let mut base = (*i.snapshot).clone();
        base.generation = 1;
        let base = Arc::new(base);
        for l in i.listings.values_mut() {
            l.generation = 1;
            l.base = Some(base.clone());
        }
        let mut next = (*i.snapshot).clone();
        next.untracked.clear();
        i.snapshot = Arc::new(next);
        assert!(layout(&i).row("notes.txt").is_none(), "no ghost file");
        for l in i.listings.values_mut() {
            l.base = None;
        }
        assert!(layout(&i).row("notes.txt").is_some());
    }

    #[test]
    fn a_name_that_is_not_utf8_is_shown_but_never_acted_on() {
        let mut m = explored();
        let odd = DirEntry {
            name: "bad\u{fffd}".into(),
            dir: true,
            ignored: false,
            lossy: true,
        };
        let fx = m.update(Msg::Listed(
            1,
            0,
            String::new(),
            Ok(Some(Arc::new(vec![odd]))),
        ));
        let Some(Effect::LayoutExplorer(input)) = fx.into_iter().next() else {
            panic!("no layout");
        };
        m.update(Msg::ExplorerLaid(1, Arc::new(layout(&input))));
        assert!(
            m.explorer
                .doc
                .get()
                .unwrap()
                .row("bad\u{fffd}")
                .is_some_and(|r| r.id.lossy)
        );
        assert!(m.update(Msg::ExpandDir("bad\u{fffd}".into())).is_empty());
        assert!(m.update(Msg::OpenFile("bad\u{fffd}".into())).is_empty());
    }

    fn ch(path: &str, kind: ChangeKind) -> Change {
        Change {
            path: path.into(),
            kind,
            from: None,
        }
    }

    fn empty() -> Snapshot {
        let mut s = snap();
        s.staged.clear();
        s.unstaged.clear();
        s.untracked.clear();
        s.conflicted.clear();
        s
    }

    #[test]
    fn a_folder_rolls_up_its_files_with_counts_and_the_strongest_mark() {
        let mut s = empty();
        s.unstaged = vec![
            ch("a/x.rs", ChangeKind::Modified),
            ch("a/y.rs", ChangeKind::Modified),
            ch("a/b/z.rs", ChangeKind::Modified),
            ch("a/gone.rs", ChangeKind::Deleted),
            ch("only/new.rs", ChangeKind::Added),
        ];
        s.staged = vec![ch("a/x.rs", ChangeKind::Added)];
        s.untracked = vec!["a/u.txt".into(), "u/only.txt".into()];
        s.conflicted = vec![Conflict {
            path: "c/clash.rs".into(),
            kind: ConflictKind::BothModified,
        }];
        let (marks, counts) = rollup(&s);
        let word = |d: &str| counts.get(d).copied().and_then(Counts::text);
        assert_eq!(
            word("a").as_deref(),
            Some("1 deleted, 3 modified, 1 untracked"),
            "x.rs once (modified beats added), y.rs, b/z.rs, gone.rs, u.txt"
        );
        assert_eq!(word("a/b").as_deref(), Some("1 modified"));
        assert_eq!(word("only").as_deref(), Some("1 added"));
        assert_eq!(word("u").as_deref(), Some("1 untracked"));
        assert_eq!(word("c").as_deref(), Some("1 conflicted"));
        let letter = |p: &str| marks.get(p).map(|m| m.letter());
        assert_eq!(letter("a"), Some("D"));
        assert_eq!(letter("a/b"), Some("M"));
        assert_eq!(letter("only"), Some("A"));
        assert_eq!(letter("u"), Some("?"));
        assert_eq!(letter("c"), Some("!"));
        assert_eq!(letter("a/x.rs"), Some("M"));
        assert_eq!(letter("a/u.txt"), Some("?"));
        assert!(!counts.contains_key("a/x.rs"), "files have no counts");
        assert_eq!(Counts::default().text(), None);
    }

    #[test]
    fn every_kind_of_change_gives_its_file_and_each_folder_above_its_letter() {
        let table = [
            (ChangeKind::Added, "A"),
            (ChangeKind::Modified, "M"),
            (ChangeKind::Deleted, "D"),
            (ChangeKind::Renamed, "R"),
            (ChangeKind::TypeChanged, "T"),
        ];
        for (kind, letter) in table {
            let mut s = empty();
            s.unstaged = vec![ch("d1/d2/f.rs", kind)];
            let (marks, counts) = rollup(&s);
            for p in ["d1", "d1/d2", "d1/d2/f.rs"] {
                assert_eq!(
                    marks.get(p).map(|m| m.letter()),
                    Some(letter),
                    "{p} {kind:?}"
                );
            }
            assert_eq!(counts["d1"], counts["d1/d2"]);
        }
        let mut s = empty();
        s.unstaged = vec![ch("d/dir/", ChangeKind::Modified)];
        assert_eq!(
            marks(&s).get("d/dir").map(|m| m.letter()),
            Some("M"),
            "slash trimmed"
        );
    }

    fn id(path: &str, dir: bool) -> ExplorerId {
        ExplorerId {
            path: path.into(),
            dir,
            ignored: false,
            lossy: false,
            mark: None,
            counts: None,
        }
    }

    fn rule(source: &str, line: u32, pattern: &str) -> IgnoreRule {
        IgnoreRule {
            path: "./x".into(),
            source: source.into(),
            line,
            pattern: pattern.into(),
            negated: false,
        }
    }

    #[test]
    fn the_tooltip_names_the_rule_the_counts_or_the_mark() {
        let (mut m, _) = opened();
        assert_eq!(m.explorer.tooltip(&id("a.rs", false)), None);
        let mut ignored = id("build", true);
        ignored.ignored = true;
        assert_eq!(m.explorer.tooltip(&ignored).as_deref(), Some("ignored"));
        m.update(Msg::IgnoreRules(
            3,
            String::new(),
            vec![("build".into(), rule(".gitignore", 12, "/build/"))],
        ));
        assert_eq!(
            m.explorer.tooltip(&ignored).as_deref(),
            Some("ignored by .gitignore:12 · /build/")
        );
        m.update(Msg::IgnoreRules(
            3,
            "sub".into(),
            vec![(
                "x.swp".into(),
                rule("/home/dev/.config/git/ignore", 1, "*.swp"),
            )],
        ));
        let mut swp = id("sub/x.swp", false);
        swp.ignored = true;
        assert_eq!(
            m.explorer.tooltip(&swp).as_deref(),
            Some("ignored by global excludes:1 · *.swp")
        );
        let mut folder = id("src", true);
        folder.mark = Some(Mark::Modified);
        folder.counts = Some(Counts {
            modified: 3,
            untracked: 1,
            ..Counts::default()
        });
        assert_eq!(
            m.explorer.tooltip(&folder).as_deref(),
            Some("3 modified, 1 untracked")
        );
        let mut file = id("a.rs", false);
        file.mark = Some(Mark::Untracked);
        assert_eq!(m.explorer.tooltip(&file).as_deref(), Some("untracked"));
    }

    #[test]
    fn rules_are_drawn_only_so_the_newest_answer_wins_and_an_older_one_never_replaces_it() {
        let (mut m, _) = opened();
        let r = |n: u32| vec![("build".to_owned(), rule(".gitignore", n, "/build/"))];
        let mut ignored = id("build", true);
        ignored.ignored = true;
        let at = |m: &RepoModel| m.explorer.rule_of("build").map(|r| r.line);
        m.update(Msg::IgnoreRules(5, String::new(), r(1)));
        m.update(Msg::IgnoreRules(4, String::new(), r(2)));
        assert_eq!(at(&m), Some(1), "older ignored");
        m.update(Msg::IgnoreRules(6, String::new(), r(3)));
        assert_eq!(
            at(&m),
            Some(3),
            "newer taken, even if not the latest snapshot"
        );
        m.update(Msg::IgnoreRules(6, String::new(), vec![]));
        assert_eq!(at(&m), None, "the same generation replaces");
        assert_eq!(m.explorer.tooltip(&ignored).as_deref(), Some("ignored"));
    }

    #[test]
    fn a_listing_asks_for_the_rules_of_its_ignored_entries_only() {
        let (mut m, _) = opened();
        let fx = m.update(Msg::Listed(
            1,
            0,
            String::new(),
            Ok(Some(Arc::new(vec![
                e("src", true, false),
                e("target", true, true),
                e("a.log", false, true),
                e("README.md", false, false),
            ]))),
        ));
        let asks: Vec<_> = fx
            .iter()
            .filter_map(|f| match f {
                Effect::IgnoreRules(g, dir, names) => Some((*g, dir.as_str(), names.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            asks,
            [(
                1,
                "",
                vec![("target".to_owned(), true), ("a.log".to_owned(), false)]
            )]
        );
        let fx = m.update(Msg::Listed(
            1,
            0,
            "src".into(),
            Ok(Some(Arc::new(vec![e("lib.rs", false, false)]))),
        ));
        assert!(!kinds(&fx).contains(&"ignore-rules"));
    }

    #[test]
    fn hiding_ignored_entries_leaves_them_out_of_the_layout() {
        let mut i = input(3);
        let shown = layout(&i);
        assert!(shown.row("target").is_some());
        i.show_ignored = false;
        let hidden = layout(&i);
        assert!(hidden.row("target").is_none());
        assert_eq!(hidden.rows.len(), shown.rows.len() - 1);
        let (mut m, _) = opened();
        assert!(m.explorer.show_ignored, "on by default");
        assert!(m.update(Msg::ShowIgnored(true)).is_empty(), "no change");
        m.update(Msg::Changed(at(2)));
        let fx = m.update(Msg::ShowIgnored(false));
        assert_eq!(kinds(&fx), ["layout"]);
        assert!(!m.explorer.show_ignored);
    }

    #[test]
    fn the_header_eye_asks_the_app_to_flip_the_ignored_entries() {
        let (mut m, _) = opened();
        let fx = m.update(Msg::ToggleIgnored);
        assert!(
            matches!(fx[..], [Effect::ShowIgnored(false)]),
            "shown now, so hide: {:?}",
            kinds(&fx)
        );
        assert!(m.explorer.show_ignored, "the app decides, not the press");
        m.update(Msg::ShowIgnored(false));
        let fx = m.update(Msg::ToggleIgnored);
        assert!(matches!(fx[..], [Effect::ShowIgnored(true)]));
    }
}
