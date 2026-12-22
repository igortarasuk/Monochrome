use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use mono_git::search::fuzzy_rank;

use super::{Effect, FindState, Focus, RepoModel};
use crate::widgets::menu::Key;

const RECENT: usize = 100;

#[derive(Clone, Debug)]
pub(crate) struct Ranked {
    pub generation: u64,
    pub files: Arc<Vec<PathBuf>>,
    pub order: Arc<Vec<u32>>,
}

#[derive(Debug, Default)]
pub(crate) struct Finder {
    pub query: String,
    seq: u64,
    pub ranked: Option<Ranked>,
    pub selected: usize,
    pub error: Option<String>,
}

impl Finder {
    pub(crate) fn path(&self, ix: usize) -> Option<&PathBuf> {
        let r = self.ranked.as_ref()?;
        r.files.get(usize::try_from(*r.order.get(ix)?).ok()?)
    }

    pub(crate) fn rows(&self) -> usize {
        self.ranked.as_ref().map_or(0, |r| r.order.len())
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RankJob {
    pub seq: u64,
    pub generation: u64,
    pub query: String,
    pub files: Arc<Vec<PathBuf>>,
    pub recent: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) enum FinderMsg {
    Open,
    Close,
    Query(String),
    Ranked {
        seq: u64,
        generation: u64,
        files: Arc<Vec<PathBuf>>,
        order: Arc<Vec<u32>>,
    },
    Pick {
        generation: u64,
        path: String,
        pin: bool,
    },
    PickSelected {
        pin: bool,
    },
    Lost,
}

pub(crate) fn rank(query: &str, files: &[PathBuf], recent: &[String]) -> Vec<u32> {
    let id = |ix: usize| u32::try_from(ix).unwrap_or(u32::MAX);
    if !query.chars().all(char::is_whitespace) {
        return fuzzy_rank(query, files)
            .into_iter()
            .map(|(ix, _)| id(ix))
            .collect();
    }
    let at: HashMap<&std::path::Path, usize> = files
        .iter()
        .enumerate()
        .map(|(ix, f)| (f.as_path(), ix))
        .collect();
    let mut order: Vec<u32> = recent
        .iter()
        .filter_map(|r| at.get(std::path::Path::new(r)).map(|ix| id(*ix)))
        .collect();
    let first: std::collections::HashSet<u32> = order.iter().copied().collect();
    order.extend((0..files.len()).map(id).filter(|ix| !first.contains(ix)));
    order
}

pub(crate) fn match_positions(query: &str, path: &str) -> Vec<usize> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).collect();
    let p: Vec<char> = path.chars().collect();
    let same = |a: char, b: char| a.to_lowercase().eq(b.to_lowercase());
    if q.is_empty() {
        return Vec::new();
    }
    let name = p.iter().rposition(|c| *c == '/').map_or(0, |i| i + 1);
    let mut out = Vec::new();
    let mut want = q.iter().peekable();
    for (i, c) in p.iter().enumerate().skip(name) {
        match want.peek() {
            Some(w) if same(*c, **w) => {
                out.push(i);
                want.next();
            }
            _ => {}
        }
    }
    if want.peek().is_none() {
        return out;
    }
    let mut out = Vec::new();
    let mut left = q.len();
    for (i, c) in p.iter().enumerate().rev() {
        if left > 0 && same(*c, q[left - 1]) {
            out.push(i);
            left -= 1;
        }
    }
    out.reverse();
    if left == 0 { out } else { Vec::new() }
}

impl RepoModel {
    fn finder_rank(&mut self) -> Vec<Effect> {
        let Some(files) = self.search.files.get().cloned() else {
            return Vec::new();
        };
        let generation = self.search.files.generation();
        let recent = self.finding.recent.clone();
        let Some(f) = &mut self.finding.finder else {
            return Vec::new();
        };
        f.seq += 1;
        vec![Effect::Rank(Box::new(RankJob {
            seq: f.seq,
            generation,
            query: f.query.clone(),
            files,
            recent,
        }))]
    }

    pub(super) fn finder_files(&mut self) -> Vec<Effect> {
        self.finder_rank()
    }

    fn finder_open(&mut self) -> Vec<Effect> {
        self.pop_close();
        self.finding.finder = Some(Finder::default());
        let mut fx = vec![Effect::Focus(Focus::Finder)];
        fx.extend(self.ensure_files());
        fx.extend(self.finder_rank());
        fx
    }

    fn finder_pick(&mut self, generation: u64, path: &str, pin: bool) -> Vec<Effect> {
        if generation != self.latest() || !super::super::file::inside(path) {
            return Vec::new();
        }
        self.finding.finder = None;
        self.show_file(path, pin);
        let mut fx = self.activated();
        fx.push(Effect::Focus(Focus::Editor(self.tabs.focus_group())));
        fx
    }

    fn finder_pick_selected(&mut self, pin: bool) -> Vec<Effect> {
        let Some(f) = &self.finding.finder else {
            return Vec::new();
        };
        let (Some(r), Some(path)) = (&f.ranked, f.path(f.selected)) else {
            return Vec::new();
        };
        let (generation, path) = (r.generation, path.to_string_lossy().into_owned());
        self.finder_pick(generation, &path, pin)
    }

    pub(super) fn finder_key(&mut self, key: Key) -> Vec<Effect> {
        let Some(f) = &mut self.finding.finder else {
            return Vec::new();
        };
        match key {
            Key::Up | Key::Down => {
                let last = f.rows().saturating_sub(1);
                f.selected = match key {
                    Key::Up => f.selected.saturating_sub(1),
                    _ => (f.selected + 1).min(last),
                };
                vec![Effect::RevealFinder(f.selected, f.rows())]
            }
            Key::Enter => self.finder_pick_selected(false),
            _ => Vec::new(),
        }
    }

    pub(super) fn finder_msg(&mut self, msg: FinderMsg) -> Vec<Effect> {
        match msg {
            FinderMsg::Open => self.finder_open(),
            FinderMsg::Close | FinderMsg::Lost => {
                self.finding.finder = None;
                Vec::new()
            }
            FinderMsg::Query(text) => {
                let Some(f) = &mut self.finding.finder else {
                    return Vec::new();
                };
                f.query = text;
                f.selected = 0;
                self.finder_rank()
            }
            FinderMsg::Ranked {
                seq,
                generation,
                files,
                order,
            } => {
                if let Some(f) = &mut self.finding.finder
                    && f.seq == seq
                {
                    f.selected = f.selected.min(order.len().saturating_sub(1));
                    f.ranked = Some(Ranked {
                        generation,
                        files,
                        order,
                    });
                }
                Vec::new()
            }
            FinderMsg::Pick {
                generation,
                path,
                pin,
            } => self.finder_pick(generation, &path, pin),
            FinderMsg::PickSelected { pin } => self.finder_pick_selected(pin),
        }
    }
}

impl FindState {
    pub(crate) fn finder(&self) -> Option<&Finder> {
        self.finder.as_ref()
    }

    pub(super) fn touch_recent(&mut self, rel: &str) {
        self.recent.retain(|r| r != rel);
        self.recent.insert(0, rel.to_owned());
        self.recent.truncate(RECENT);
    }

    pub(super) fn finder_rescoped(&mut self) {
        if let Some(f) = &mut self.finder {
            f.seq += 1;
            f.ranked = None;
            f.selected = 0;
        }
    }
}

#[cfg(test)]
mod tests;
