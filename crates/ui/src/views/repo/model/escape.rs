use super::{Answer, BarAct, DiffMsg, Effect, FindAct, Nav, RepoModel};

impl RepoModel {
    pub(super) fn escape(&mut self) -> Vec<Effect> {
        if self.ask.is_some() {
            return self.answer(Answer::Cancel);
        }
        if self.diff_state.diff_tabs.find.open && self.diff_shown() {
            return self.diff_msg(DiffMsg::Find(FindAct::Close));
        }
        if self.finding.finder.take().is_some() {
            return Vec::new();
        }
        if self.explorer_escape() {
            return Vec::new();
        }
        if self.menu.take().is_some()
            || self.branch_state.attach_menu.take().is_some()
            || self.history.menu.take().is_some()
            || self.changes.changes_menu.take().is_some()
        {
            self.menu_nav = Nav::default();
            return Vec::new();
        }
        if self.pop_escape() {
            return Vec::new();
        }
        if self.remote.confirm_mr.take().is_some() {
            return Vec::new();
        }
        if self.ci_open() {
            self.remote.ci_open = false;
            return Vec::new();
        }
        let group = self.tabs.focus_group();
        if self.editors.bars.contains_key(&group) {
            return self.bar(group, BarAct::Close);
        }
        Vec::new()
    }
}
