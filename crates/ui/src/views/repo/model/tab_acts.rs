use super::{Closing, Effect, RepoModel, SplitAct, Tab};

impl RepoModel {
    pub(super) fn split_or_ask(&mut self, act: SplitAct) -> Vec<Effect> {
        if matches!(act, SplitAct::Press { .. } | SplitAct::FocusGroup(_)) {
            self.explorer.focused = false;
        }
        let closing = match act {
            SplitAct::Close { group, ix } => self
                .tabs
                .layout()
                .group(group)
                .and_then(|g| g.tabs.get(ix))
                .map(|tab| Closing::Tab {
                    group,
                    tab: tab.clone(),
                }),
            SplitAct::CloseGroup => Some(Closing::Group(self.tabs.focus_group())),
            SplitAct::CloseOthers { group, ix } => self
                .tabs
                .layout()
                .group(group)
                .and_then(|g| g.tabs.get(ix))
                .map(|keep| Closing::Others {
                    group,
                    keep: keep.clone(),
                }),
            _ => None,
        };
        if closing.is_some_and(|c| self.asks(c)) {
            return Vec::new();
        }
        self.split_act(act)
    }

    pub(super) fn focus_tab(&mut self, tab: &Tab) -> Vec<Effect> {
        if self.tabs.focus(tab) {
            self.activated()
        } else {
            Vec::new()
        }
    }

    pub(super) fn close_or_ask(&mut self, tab: &Tab) -> Vec<Effect> {
        if !matches!(tab, Tab::Page(_))
            && self.tabs.shows(tab)
            && self.asks(Closing::Tab {
                group: self.tabs.group_of(tab),
                tab: tab.clone(),
            })
        {
            return Vec::new();
        }
        self.close_tab(tab)
    }
}
