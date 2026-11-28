use super::{Effect, ErrorCard, RepoModel, SplitAct, Tab};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Closing {
    Tab { group: u32, tab: Tab },
    Others { group: u32, keep: Tab },
    Group(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ask {
    pub closing: Closing,
    pub files: Vec<String>,
    pub saving: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Save,
    Discard,
    Cancel,
}

impl RepoModel {
    fn dirty_left(&self, closing: &[(u32, Tab)]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (_, tab) in closing {
            let (Tab::File(rel) | Tab::Preview(rel)) = tab else {
                continue;
            };
            let shows = |t: &Tab| matches!(t, Tab::File(r) | Tab::Preview(r) if r == rel);
            let elsewhere = self.tabs.layout().groups().iter().any(|g| {
                g.tabs
                    .iter()
                    .any(|t| shows(t) && !closing.contains(&(g.id, t.clone())))
            });
            let dirty = self
                .editors
                .model(rel)
                .is_some_and(mono_core::editor::EditorModel::is_dirty);
            if dirty && !elsewhere && !out.contains(rel) {
                out.push(rel.clone());
            }
        }
        out
    }

    fn closing_tabs(&self, closing: &Closing) -> Vec<(u32, Tab)> {
        match closing {
            Closing::Tab { group, tab } => vec![(*group, tab.clone())],
            Closing::Group(g) => self
                .tabs
                .layout()
                .group(*g)
                .map(|grp| grp.tabs.iter().map(|t| (*g, t.clone())).collect())
                .unwrap_or_default(),
            Closing::Others { group, keep } => self
                .tabs
                .layout()
                .group(*group)
                .map(|grp| {
                    grp.tabs
                        .iter()
                        .filter(|t| *t != keep)
                        .map(|t| (*group, t.clone()))
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    pub(super) fn asks(&mut self, closing: Closing) -> bool {
        if self.ask.is_some() {
            return true;
        }
        let files = self.dirty_left(&self.closing_tabs(&closing));
        if files.is_empty() {
            return false;
        }
        self.ask = Some(Ask {
            closing,
            files,
            saving: false,
        });
        true
    }

    pub(super) fn group_of(&self, tab: &Tab) -> u32 {
        let focus = self.tabs.focus_group();
        let has = |g: u32| {
            self.tabs
                .layout()
                .group(g)
                .is_some_and(|grp| grp.tabs.contains(tab))
        };
        if has(focus) {
            focus
        } else {
            self.tabs.layout().find(tab).unwrap_or(focus)
        }
    }

    fn close_now(&mut self, closing: Closing) -> Vec<Effect> {
        match closing {
            Closing::Tab { group, tab } => {
                let ix = self
                    .tabs
                    .layout()
                    .group(group)
                    .and_then(|g| g.tabs.iter().position(|t| *t == tab));
                match ix {
                    Some(ix) => self.split_act(SplitAct::Close { group, ix }),
                    None => Vec::new(),
                }
            }
            Closing::Group(g) => {
                self.tabs.focus_in(g);
                self.split_act(SplitAct::CloseGroup)
            }
            Closing::Others { group, keep } => {
                let ix = self
                    .tabs
                    .layout()
                    .group(group)
                    .and_then(|g| g.tabs.iter().position(|t| *t == keep));
                match ix {
                    Some(ix) => self.split_act(SplitAct::CloseOthers { group, ix }),
                    None => Vec::new(),
                }
            }
        }
    }

    pub(super) fn answer(&mut self, a: Answer) -> Vec<Effect> {
        let Some(ask) = self.ask.as_ref() else {
            return Vec::new();
        };
        if a != Answer::Cancel && !ask.saving {
            let now = self.dirty_left(&self.closing_tabs(&ask.closing));
            if now != ask.files {
                if now.is_empty() {
                    let Some(ask) = self.ask.take() else {
                        return Vec::new();
                    };
                    return self.close_now(ask.closing);
                }
                if let Some(ask) = self.ask.as_mut() {
                    ask.files = now;
                }
                return Vec::new();
            }
        }
        let Some(ask) = self.ask.as_mut() else {
            return Vec::new();
        };
        match a {
            Answer::Cancel => {
                self.ask = None;
                Vec::new()
            }
            Answer::Discard => {
                let Some(ask) = self.ask.take() else {
                    return Vec::new();
                };
                for rel in &ask.files {
                    self.editors.docs.remove(rel);
                }
                self.close_now(ask.closing)
            }
            Answer::Save => {
                if ask.saving {
                    return Vec::new();
                }
                ask.saving = true;
                let files = ask.files.clone();
                let mut fx = Vec::new();
                for rel in &files {
                    let Some(super::Doc::Open(m)) = self.editors.docs.get_mut(rel) else {
                        continue;
                    };
                    match m.save_job(self.editors.trailing) {
                        Ok(job) => fx.extend(job.map(|j| Effect::Save(rel.clone(), j))),
                        Err(e) => {
                            if let Some(ask) = self.ask.as_mut() {
                                ask.saving = false;
                            }
                            self.error(ErrorCard::plain("Cannot save the file", e));
                            return fx;
                        }
                    }
                }
                fx.extend(self.after_save());
                fx
            }
        }
    }

    pub(super) fn after_save(&mut self) -> Vec<Effect> {
        let Some(ask) = self.ask.as_ref().filter(|a| a.saving) else {
            return Vec::new();
        };
        let open = |rel: &String| self.editors.model(rel);
        if ask.files.iter().filter_map(open).all(|m| !m.is_dirty()) {
            let Some(ask) = self.ask.take() else {
                return Vec::new();
            };
            return self.close_now(ask.closing);
        }
        if ask.files.iter().filter_map(open).all(|m| !m.saving())
            && let Some(ask) = self.ask.as_mut()
        {
            ask.saving = false;
        }
        Vec::new()
    }

    pub(crate) fn dirty_files(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .editors
            .docs
            .iter()
            .filter(|(_, d)| matches!(d, super::Doc::Open(m) if m.is_dirty()))
            .map(|(rel, _)| rel.clone())
            .collect();
        out.sort();
        out
    }

    pub(super) fn save_dirty(&mut self) -> Vec<Effect> {
        let mut fx = Vec::new();
        for rel in self.dirty_files() {
            let Some(super::Doc::Open(m)) = self.editors.docs.get_mut(&rel) else {
                continue;
            };
            match m.save_job(self.editors.trailing) {
                Ok(job) => fx.extend(job.map(|j| Effect::Save(rel.clone(), j))),
                Err(e) => self.error(ErrorCard::plain("Cannot save the file", e)),
            }
        }
        fx
    }

    pub(crate) fn saving_any(&self) -> bool {
        self.editors
            .docs
            .values()
            .any(|d| matches!(d, super::Doc::Open(m) if m.saving()))
    }
}

#[cfg(test)]
mod tests;
