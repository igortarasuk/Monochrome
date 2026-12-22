use std::collections::HashMap;
use std::sync::Arc;

use mono_core::layout::splits::Axis;
use mono_core::syntax::{Lang, detect};

use super::markdown::{self, LinkTo, MdDoc};
use super::{Doc, Effect, ErrorCard, RepoModel, SplitAct, Tab, Tabs};

#[derive(Debug, Default)]
pub(crate) struct Preview {
    pub doc: Option<Arc<MdDoc>>,
    pub version: Option<u64>,
    asking: Option<u64>,
    failed: Option<u64>,
    pub scroll: f32,
    pub notice: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Previews {
    map: HashMap<String, Preview>,
}

impl Previews {
    pub(crate) fn get(&self, rel: &str) -> Option<&Preview> {
        self.map.get(rel)
    }

    pub(super) fn rename(&mut self, f: impl Fn(&str) -> Option<String>) {
        self.map = std::mem::take(&mut self.map)
            .into_iter()
            .map(|(k, mut v)| match f(&k) {
                Some(new) => {
                    v.asking = None;
                    (new, v)
                }
                None => (k, v),
            })
            .collect();
    }
}

type Source = Arc<dyn Fn() -> String + Send + Sync>;

#[derive(Clone)]
pub(crate) struct PreviewJob {
    pub rel: String,
    pub version: u64,
    source: Source,
}

impl std::fmt::Debug for PreviewJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewJob")
            .field("rel", &self.rel)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl PreviewJob {
    pub(crate) fn run(&self) -> MdDoc {
        markdown::parse(&(self.source)())
    }
}

#[derive(Clone, Debug)]
pub(crate) enum PreviewMsg {
    Open {
        rel: String,
        group: u32,
        split: bool,
    },
    Source {
        rel: String,
        group: u32,
        split: bool,
    },
    Parsed {
        rel: String,
        version: u64,
        doc: Option<Arc<MdDoc>>,
    },
    Link {
        rel: String,
        url: String,
    },
    Checked {
        rel: String,
        target: String,
        file: bool,
    },
    Scrolled {
        rel: String,
        y: f32,
    },
}

impl PreviewMsg {
    pub(crate) fn is_plain_toggle(&self) -> bool {
        matches!(
            self,
            PreviewMsg::Open { split: false, .. } | PreviewMsg::Source { split: false, .. }
        )
    }

    #[must_use]
    pub(crate) fn split(self) -> PreviewMsg {
        match self {
            PreviewMsg::Open { rel, group, .. } => PreviewMsg::Open {
                rel,
                group,
                split: true,
            },
            PreviewMsg::Source { rel, group, .. } => PreviewMsg::Source {
                rel,
                group,
                split: true,
            },
            other => other,
        }
    }
}

pub(crate) fn is_markdown(rel: &str) -> bool {
    detect(rel, None) == Some(Lang::Markdown)
}

impl RepoModel {
    pub(super) fn preview_msg(&mut self, msg: PreviewMsg) -> Vec<Effect> {
        match msg {
            PreviewMsg::Open { rel, group, split } => self.open_preview(&rel, group, split),
            PreviewMsg::Source { rel, group, split } => self.open_source(&rel, group, split),
            PreviewMsg::Parsed { rel, version, doc } => {
                self.preview_parsed(&rel, version, doc);
                Vec::new()
            }
            PreviewMsg::Link { rel, url } => self.preview_link(&rel, &url),
            PreviewMsg::Checked { rel, target, file } => {
                if !self.previews.map.contains_key(&rel) {
                    return Vec::new();
                }
                if file {
                    return self.open_found(&target, 1, 1, false);
                }
                self.previews
                    .preview_notice(&rel, format!("{target} is not a file in this repository"));
                Vec::new()
            }
            PreviewMsg::Scrolled { rel, y } => {
                if let Some(p) = self.previews.map.get_mut(&rel) {
                    p.scroll = y;
                }
                Vec::new()
            }
        }
    }

    pub(crate) fn dirty_preview(&self) -> Option<String> {
        let Some(Tab::Preview(rel)) = self.tabs.active() else {
            return None;
        };
        let dirty = self.editors.model(rel)?.is_dirty();
        dirty.then(|| rel.clone())
    }

    pub(super) fn save_preview(&mut self) -> Vec<Effect> {
        let Some(rel) = self.dirty_preview() else {
            return Vec::new();
        };
        let trailing = self.editors.trailing;
        let Some(Doc::Open(m)) = self.editors.docs.get_mut(&rel) else {
            return Vec::new();
        };
        match m.save_job(trailing) {
            Ok(job) => {
                let mut fx: Vec<Effect> = job
                    .map(|j| Effect::Save(rel.clone(), j))
                    .into_iter()
                    .collect();
                fx.extend(self.searches_of(&rel));
                fx
            }
            Err(e) => {
                self.error(ErrorCard::plain("Cannot save the file", e));
                Vec::new()
            }
        }
    }

    fn open_preview(&mut self, rel: &str, group: u32, split: bool) -> Vec<Effect> {
        if !is_markdown(rel) {
            return Vec::new();
        }
        let tab = Tab::Preview(rel.to_owned());
        if self.tabs.shows(&tab) {
            self.tabs.focus(&tab);
            return self.activated();
        }
        let file = Tab::File(rel.to_owned());
        if !self.tabs.group_holds(group, &file) {
            return Vec::new();
        }
        self.tabs.focus_in(group);
        if !split {
            if !self.tabs.replace_in(group, &file, tab) {
                return Vec::new();
            }
            self.previews.map.entry(rel.to_owned()).or_default();
            self.explorer.focused = false;
            return self.activated();
        }
        let mut fx = self.split_act(SplitAct::Split(Axis::Row));
        self.tabs.open(tab);
        let new = self.tabs.focus_group();
        let copy = self.tabs.layout().group(new).and_then(|g| {
            let ix = g.tabs.iter().position(|t| *t == file)?;
            (g.tabs.len() > 1).then_some(ix)
        });
        if let Some(ix) = copy {
            self.tabs.act(SplitAct::Close { group: new, ix });
        }
        self.previews.map.entry(rel.to_owned()).or_default();
        self.explorer.focused = false;
        fx.extend(self.activated());
        fx
    }

    fn open_source(&mut self, rel: &str, group: u32, split: bool) -> Vec<Effect> {
        let file = Tab::File(rel.to_owned());
        if self.tabs.shows(&file) {
            self.tabs.focus(&file);
            return self.activated();
        }
        let preview = Tab::Preview(rel.to_owned());
        if !self.tabs.group_holds(group, &preview) {
            return Vec::new();
        }
        self.tabs.focus_in(group);
        if !split {
            if !self.tabs.replace_in(group, &preview, file) {
                return Vec::new();
            }
            self.explorer.focused = false;
            return self.activated();
        }
        let mut fx = self.split_act(SplitAct::Split(Axis::Row));
        self.tabs.open(file.clone());
        let new = self.tabs.focus_group();
        let copy = self.tabs.layout().group(new).and_then(|g| {
            let ix = g.tabs.iter().position(|t| *t == preview)?;
            (g.tabs.len() > 1).then_some(ix)
        });
        if let Some(ix) = copy {
            self.tabs.act(SplitAct::Close { group: new, ix });
        }
        self.explorer.focused = false;
        fx.extend(self.activated());
        fx
    }

    fn preview_parsed(&mut self, rel: &str, version: u64, doc: Option<Arc<MdDoc>>) {
        let Some(p) = self.previews.map.get_mut(rel) else {
            return;
        };
        if p.asking == Some(version) {
            p.asking = None;
        }
        let Some(doc) = doc else {
            p.failed = Some(p.failed.map_or(version, |f| f.max(version)));
            self.error(ErrorCard::died());
            return;
        };
        if p.version.is_none_or(|v| version > v) {
            p.doc = Some(doc);
            p.version = Some(version);
        }
    }

    fn preview_link(&mut self, rel: &str, url: &str) -> Vec<Effect> {
        let Some(p) = self.previews.map.get_mut(rel) else {
            return Vec::new();
        };
        p.notice = None;
        match markdown::route(rel, url) {
            LinkTo::Web(u) => self.open_url(u),
            LinkTo::File(target) if super::super::file::inside(&target) => {
                vec![Effect::PreviewCheck {
                    rel: rel.to_owned(),
                    target,
                }]
            }
            LinkTo::File(target) => {
                self.previews
                    .preview_notice(rel, format!("cannot open {target}"));
                Vec::new()
            }
            LinkTo::Nowhere(why) => {
                self.previews.preview_notice(rel, why);
                Vec::new()
            }
        }
    }

    pub(super) fn previews_pass(&mut self) -> Vec<Effect> {
        let shown: Vec<String> = self
            .tabs
            .layout()
            .groups()
            .iter()
            .flat_map(|g| &g.tabs)
            .filter_map(|t| match t {
                Tab::Preview(rel) => Some(rel.clone()),
                _ => None,
            })
            .collect();
        let mut fx = Vec::new();
        let mut open = Vec::new();
        for rel in shown {
            if is_markdown(&rel) {
                open.push(rel);
                continue;
            }
            let tab = Tab::Preview(rel.clone());
            let file = Tab::File(rel);
            let slot = self.tabs.layout().find(&tab);
            match slot {
                Some(group) if !self.tabs.shows(&file) => {
                    self.tabs.replace_in(group, &tab, file);
                    fx.extend(self.activated());
                }
                _ => fx.extend(self.close_tab(&tab)),
            }
        }
        let kept: Vec<String> = self
            .previews
            .map
            .keys()
            .filter(|rel| is_markdown(rel) && self.tabs.file_open(rel))
            .cloned()
            .collect();
        self.previews.map.retain(|rel, _| kept.contains(rel));
        for rel in open {
            if !self.editors.docs.contains_key(&rel) {
                fx.extend(self.ensure_doc(&rel));
            }
            let p = self.previews.map.entry(rel.clone()).or_default();
            let Some(m) = self.editors.model(&rel) else {
                continue;
            };
            let version = m.version();
            let lost = p.failed.is_some_and(|f| version <= f);
            if lost || p.asking.is_some() || p.version == Some(version) {
                continue;
            }
            let rope = m.doc().text().clone();
            p.asking = Some(version);
            fx.push(Effect::PreviewParse(PreviewJob {
                rel,
                version,
                source: Arc::new(move || rope.to_string()),
            }));
        }
        fx
    }
}

impl Tabs {
    fn group_holds(&self, group: u32, tab: &Tab) -> bool {
        let layout = self.layout();
        layout.group(group).is_some_and(|g| g.tabs.contains(tab))
    }
}

impl Previews {
    fn preview_notice(&mut self, rel: &str, why: String) {
        if let Some(p) = self.map.get_mut(rel) {
            p.notice = Some(why);
        }
    }
}

#[cfg(test)]
mod tests;
