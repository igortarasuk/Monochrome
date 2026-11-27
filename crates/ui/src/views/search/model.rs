use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use mono_core::domain::{RepoId, SessionId};
use mono_core::store::sessions::{Found, SessionHit};
use mono_git::search::fuzzy_rank;

pub(crate) const CAP: usize = 200;

pub(crate) const CAPPED: &str = "Results limited to the first matches";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Mode {
    #[default]
    All,
    Sessions,
    Files,
    Projects,
}

impl Mode {
    pub(crate) const ALL: [Mode; 4] = [Mode::All, Mode::Sessions, Mode::Files, Mode::Projects];

    pub(crate) fn title(self) -> &'static str {
        match self {
            Mode::All => "All",
            Mode::Sessions => "Sessions",
            Mode::Files => "Files",
            Mode::Projects => "Projects",
        }
    }

    fn takes(self, kind: Kind) -> bool {
        matches!(
            (self, kind),
            (Mode::All, _)
                | (Mode::Sessions, Kind::Session)
                | (Mode::Files, Kind::File)
                | (Mode::Projects, Kind::Project)
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Project,
    File,
    Session,
}

impl Kind {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Kind::Project => "Projects",
            Kind::File => "Files",
            Kind::Session => "Sessions",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Known {
    pub(crate) id: RepoId,
    pub(crate) name: String,
    pub(crate) group: Option<String>,
    pub(crate) root: PathBuf,
    pub(crate) generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectHit {
    pub(crate) id: RepoId,
    pub(crate) name: String,
    pub(crate) group: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileHit {
    pub(crate) repo: RepoId,
    pub(crate) project: String,
    pub(crate) path: String,
    pub(crate) matched: Vec<usize>,
    pub(crate) generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    Heading(Kind, usize),
    Project(usize),
    File(usize),
    Session(usize),
    Capped,
}

impl Row {
    fn is_result(self) -> bool {
        matches!(self, Row::Project(_) | Row::File(_) | Row::Session(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Project(RepoId),
    File { repo: RepoId, path: String },
    Session { repo: RepoId, id: SessionId },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Nav {
    Up,
    Down,
    Enter,
}

#[derive(Clone, Debug)]
pub(crate) struct RankList {
    pub(crate) repo: RepoId,
    pub(crate) project: String,
    pub(crate) generation: u64,
    pub(crate) files: Arc<Vec<PathBuf>>,
}

#[derive(Clone, Debug)]
pub(crate) struct RankJob {
    pub(crate) seq: u64,
    pub(crate) query: String,
    pub(crate) lists: Vec<RankList>,
    pub(crate) cancel: Arc<AtomicBool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FilesOut {
    pub(crate) hits: Vec<FileHit>,
    pub(crate) capped: bool,
    pub(crate) used: Vec<(RepoId, u64)>,
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Opened,
    Query(String),
    Mode(Mode),
    Changed,
    Clear,
    Key(Nav),
    Press(usize),
    Listed {
        repo: RepoId,
        generation: u64,
        result: Result<Arc<Vec<PathBuf>>, String>,
    },
    Files {
        seq: u64,
        out: Box<FilesOut>,
    },
    Sessions {
        seq: u64,
        result: Result<Found, String>,
    },
    Died(Kind),
    Settled(u64),
}

#[derive(Clone, Debug)]
pub(crate) enum Effect {
    List {
        repo: RepoId,
        generation: u64,
        root: PathBuf,
    },
    Rank(Box<RankJob>),
    Sessions {
        seq: u64,
        query: String,
        cancel: Arc<AtomicBool>,
    },
    Focus,
    Settle(u64),
    Reveal(usize),
    Act(Act),
}

#[derive(Debug, Default)]
struct Job {
    seq: u64,
    cancel: Arc<AtomicBool>,
}

impl Job {
    fn restart(&mut self) -> (u64, Arc<AtomicBool>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.seq += 1;
        (self.seq, self.cancel.clone())
    }

    fn stop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.seq += 1;
    }
}

#[derive(Debug)]
struct Listing {
    generation: u64,
    files: Arc<Vec<PathBuf>>,
}

#[derive(Debug, Default)]
pub(crate) struct SearchModel {
    query: String,
    mode: Mode,
    files_job: Job,
    sessions_job: Job,
    lists: HashMap<RepoId, Listing>,
    listing: HashSet<(RepoId, u64)>,
    projects: Vec<ProjectHit>,
    projects_capped: bool,
    files: Vec<FileHit>,
    files_capped: bool,
    sessions: Vec<SessionHit>,
    sessions_capped: bool,
    files_pending: bool,
    sessions_pending: bool,
    transcripts: (usize, usize),
    settle: u64,
    rows: Vec<Row>,
    selected: usize,
    notice: Option<String>,
    epoch: u64,
}

impl SearchModel {
    pub(crate) fn query(&self) -> &str {
        &self.query
    }

    pub(crate) fn mode(&self) -> Mode {
        self.mode
    }

    pub(crate) fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub(crate) fn selected(&self) -> usize {
        self.selected
    }

    pub(crate) fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }

    #[cfg(test)]
    pub(crate) fn files_seq(&self) -> u64 {
        self.files_job.seq
    }

    #[cfg(test)]
    pub(crate) fn sessions_seq(&self) -> u64 {
        self.sessions_job.seq
    }

    pub(crate) fn has_query(&self) -> bool {
        !self.query.trim().is_empty()
    }

    pub(crate) fn transcripts_note(&self) -> Option<String> {
        let (cut, skipped) = self.transcripts;
        let mut parts = Vec::new();
        if cut > 0 {
            let s = if cut == 1 { "" } else { "s" };
            parts.push(format!("{cut} transcript{s} truncated"));
        }
        if skipped > 0 {
            parts.push(format!("{skipped} unreadable"));
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    #[cfg(test)]
    pub(crate) fn ticket(&self) -> u64 {
        self.settle
    }

    #[cfg(test)]
    pub(crate) fn cached(&self) -> usize {
        self.lists.len()
    }

    pub(crate) fn pending(&self) -> bool {
        self.files_pending || self.sessions_pending
    }

    pub(crate) fn project(&self, ix: usize) -> Option<&ProjectHit> {
        self.projects.get(ix)
    }

    pub(crate) fn file(&self, ix: usize) -> Option<&FileHit> {
        self.files.get(ix)
    }

    pub(crate) fn session(&self, ix: usize) -> Option<&SessionHit> {
        self.sessions.get(ix)
    }

    fn wants(&self, kind: Kind) -> bool {
        self.has_query() && self.mode.takes(kind)
    }

    pub(crate) fn update(&mut self, msg: Msg, known: &[Known]) -> Vec<Effect> {
        match msg {
            Msg::Opened => {
                self.lists.retain(|_, l| l.generation != 0);
                let mut fx = vec![Effect::Focus];
                if self.has_query() {
                    fx.extend(self.run(known));
                }
                fx
            }
            Msg::Query(q) => {
                self.query = q;
                self.typed(known)
            }
            Msg::Mode(m) if m == self.mode => vec![Effect::Focus],
            Msg::Mode(m) => {
                self.mode = m;
                let mut fx = vec![Effect::Focus];
                fx.extend(self.typed(known));
                fx
            }
            Msg::Clear if self.query.is_empty() => Vec::new(),
            Msg::Clear => {
                self.query.clear();
                self.typed(known)
            }
            Msg::Changed if self.wants(Kind::File) => self.run_files(known),
            Msg::Changed => Vec::new(),
            Msg::Key(nav) => self.key(nav, known),
            Msg::Press(ix) => self.press(ix, known),
            Msg::Listed {
                repo,
                generation,
                result,
            } => self.listed(repo, generation, result, known),
            Msg::Files { seq, out } => self.files_in(seq, *out, known),
            Msg::Settled(t) if t != self.settle => Vec::new(),
            Msg::Settled(_) => {
                let fx = self.slow(known);
                self.rebuild();
                fx
            }
            Msg::Died(kind) => {
                self.clear(kind);
                self.rebuild();
                self.refuse(&format!("the {} search died", kind.title().to_lowercase()))
            }
            Msg::Sessions { seq, result } => {
                if seq != self.sessions_job.seq {
                    return Vec::new();
                }
                self.sessions_pending = false;
                match result {
                    Ok(found) => {
                        self.sessions = found.hits;
                        self.sessions_capped = found.capped;
                        self.transcripts = (found.truncated, found.skipped);
                    }
                    Err(e) => {
                        self.clear(Kind::Session);
                        self.notice = Some(format!("sessions: {e}"));
                    }
                }
                self.rebuild();
                Vec::new()
            }
        }
    }

    fn typed(&mut self, known: &[Known]) -> Vec<Effect> {
        self.epoch += 1;
        self.notice = None;
        self.fast(known);
        self.files_job.stop();
        self.sessions_job.stop();
        self.files_pending = self.wants(Kind::File) && !known.is_empty();
        self.sessions_pending = self.wants(Kind::Session);
        self.rebuild();
        self.settle += 1;
        if self.pending() {
            vec![Effect::Settle(self.settle)]
        } else {
            Vec::new()
        }
    }

    fn run(&mut self, known: &[Known]) -> Vec<Effect> {
        self.fast(known);
        let fx = self.slow(known);
        self.rebuild();
        fx
    }

    fn fast(&mut self, known: &[Known]) {
        if !self.wants(Kind::Project) {
            self.clear(Kind::Project);
        }
        if !self.wants(Kind::File) {
            self.files_job.stop();
            self.clear(Kind::File);
        }
        if !self.wants(Kind::Session) {
            self.sessions_job.stop();
            self.clear(Kind::Session);
        }
        if self.wants(Kind::Project) {
            let (hits, capped) = filter_projects(known, self.query.trim());
            self.projects = hits;
            self.projects_capped = capped;
        }
    }

    fn clear(&mut self, kind: Kind) {
        match kind {
            Kind::Project => {
                self.projects.clear();
                self.projects_capped = false;
            }
            Kind::File => {
                self.files.clear();
                self.files_capped = false;
                self.files_pending = false;
            }
            Kind::Session => {
                self.sessions.clear();
                self.sessions_capped = false;
                self.sessions_pending = false;
                self.transcripts = (0, 0);
            }
        }
    }

    fn slow(&mut self, known: &[Known]) -> Vec<Effect> {
        let mut fx = Vec::new();
        if self.wants(Kind::File) {
            fx.extend(self.run_files(known));
        }
        if self.wants(Kind::Session) {
            let (seq, cancel) = self.sessions_job.restart();
            self.sessions_pending = true;
            fx.push(Effect::Sessions {
                seq,
                query: self.query.trim().to_owned(),
                cancel,
            });
        }
        fx
    }

    fn run_files(&mut self, known: &[Known]) -> Vec<Effect> {
        self.lists.retain(|id, _| known.iter().any(|k| k.id == *id));
        let mut fx = Vec::new();
        let mut lists = Vec::new();
        for k in known {
            match self.lists.get(&k.id) {
                Some(l) if l.generation == k.generation => lists.push(RankList {
                    repo: k.id,
                    project: k.name.clone(),
                    generation: k.generation,
                    files: l.files.clone(),
                }),
                _ => {
                    if self.listing.insert((k.id, k.generation)) {
                        fx.push(Effect::List {
                            repo: k.id,
                            generation: k.generation,
                            root: k.root.clone(),
                        });
                    }
                }
            }
        }
        let (seq, cancel) = self.files_job.restart();
        self.files_pending = !known.is_empty();
        if known.is_empty() {
            self.files.clear();
            self.files_capped = false;
            self.rebuild();
        }
        if lists.is_empty() {
            return fx;
        }
        fx.push(Effect::Rank(Box::new(RankJob {
            seq,
            query: self.query.trim().to_owned(),
            lists,
            cancel,
        })));
        fx
    }

    fn listed(
        &mut self,
        repo: RepoId,
        generation: u64,
        result: Result<Arc<Vec<PathBuf>>, String>,
        known: &[Known],
    ) -> Vec<Effect> {
        self.listing.remove(&(repo, generation));
        let files = result.unwrap_or_else(|e| {
            let name = known
                .iter()
                .find(|k| k.id == repo)
                .map_or("project", |k| &k.name);
            self.notice = Some(format!("{name}: {e}"));
            Arc::new(Vec::new())
        });
        if self
            .lists
            .get(&repo)
            .is_none_or(|l| l.generation <= generation)
        {
            self.lists.insert(repo, Listing { generation, files });
        }
        if self.wants(Kind::File) {
            self.run_files(known)
        } else {
            Vec::new()
        }
    }

    fn files_in(&mut self, seq: u64, out: FilesOut, known: &[Known]) -> Vec<Effect> {
        if seq != self.files_job.seq {
            return Vec::new();
        }
        let moved = out
            .used
            .iter()
            .any(|(r, g)| known.iter().any(|k| k.id == *r && k.generation != *g));
        if moved {
            return self.run_files(known);
        }
        self.files = out.hits;
        self.files_capped = out.capped;
        self.files_pending = !self.listing.is_empty();
        self.rebuild();
        Vec::new()
    }

    fn rebuild(&mut self) {
        let mut rows = Vec::new();
        let mut group = |kind, n: usize, row: fn(usize) -> Row| {
            if n > 0 {
                rows.push(Row::Heading(kind, n));
                rows.extend((0..n).map(row));
            }
        };
        group(Kind::Project, self.projects.len(), Row::Project);
        group(Kind::File, self.files.len(), Row::File);
        group(Kind::Session, self.sessions.len(), Row::Session);
        if self.projects_capped || self.files_capped || self.sessions_capped {
            rows.push(Row::Capped);
        }
        self.rows = rows;
        if !self.rows.get(self.selected).is_some_and(|r| r.is_result()) {
            self.selected = self.rows.iter().position(|r| r.is_result()).unwrap_or(0);
        }
    }

    fn key(&mut self, nav: Nav, known: &[Known]) -> Vec<Effect> {
        let step = |from: usize, back: bool| {
            let range: Vec<usize> = if back {
                (0..from).rev().collect()
            } else {
                (from + 1..self.rows.len()).collect()
            };
            range.into_iter().find(|ix| self.rows[*ix].is_result())
        };
        match nav {
            Nav::Enter => self.press(self.selected, known),
            Nav::Up | Nav::Down => match step(self.selected, nav == Nav::Up) {
                Some(ix) => {
                    self.selected = ix;
                    vec![Effect::Reveal(ix)]
                }
                None => Vec::new(),
            },
        }
    }

    fn press(&mut self, ix: usize, known: &[Known]) -> Vec<Effect> {
        let Some(row) = self.rows.get(ix).copied().filter(|r| r.is_result()) else {
            return Vec::new();
        };
        self.selected = ix;
        let has = |id: RepoId| known.iter().any(|k| k.id == id);
        match row {
            Row::Project(i) => match self.projects.get(i) {
                Some(p) if has(p.id) => vec![Effect::Act(Act::Project(p.id))],
                _ => self.refuse("the project is gone"),
            },
            Row::File(i) => {
                let Some(f) = self.files.get(i) else {
                    return Vec::new();
                };
                let live = known
                    .iter()
                    .any(|k| k.id == f.repo && k.generation == f.generation);
                if live {
                    return vec![Effect::Act(Act::File {
                        repo: f.repo,
                        path: f.path.clone(),
                    })];
                }
                self.notice = Some("the project changed underneath: look again".into());
                self.run_files(known)
            }
            Row::Session(i) => {
                let hit = self.sessions.get(i).and_then(|s| Some((s.repo?, s.id)));
                match hit {
                    Some((repo, id)) if has(repo) => vec![Effect::Act(Act::Session { repo, id })],
                    _ => self.refuse("that session has no project to show"),
                }
            }
            Row::Heading(..) | Row::Capped => Vec::new(),
        }
    }

    fn refuse(&mut self, why: &str) -> Vec<Effect> {
        self.notice = Some(why.to_owned());
        Vec::new()
    }
}

fn filter_projects(known: &[Known], query: &str) -> (Vec<ProjectHit>, bool) {
    let names: Vec<PathBuf> = known.iter().map(|k| PathBuf::from(&k.name)).collect();
    let mut order: Vec<usize> = fuzzy_rank(query, &names)
        .into_iter()
        .map(|(ix, _)| ix)
        .collect();
    let q = query.to_lowercase();
    let in_group = |k: &Known| {
        k.group
            .as_ref()
            .is_some_and(|g| g.to_lowercase().contains(&q))
    };
    let by_group: Vec<usize> = known
        .iter()
        .enumerate()
        .filter(|(ix, k)| in_group(k) && !order.contains(ix))
        .map(|(ix, _)| ix)
        .collect();
    order.extend(by_group);
    let capped = order.len() > CAP;
    let hits = order
        .into_iter()
        .take(CAP)
        .map(|ix| ProjectHit {
            id: known[ix].id,
            name: known[ix].name.clone(),
            group: known[ix].group.clone(),
        })
        .collect();
    (hits, capped)
}
