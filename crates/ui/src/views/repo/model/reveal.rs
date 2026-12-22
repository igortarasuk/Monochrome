use super::super::log::ChipKind;
use super::{Effect, ErrorCard, RepoModel};

impl RepoModel {
    pub(super) fn reveal_branch(&mut self, branch: String) -> Vec<Effect> {
        self.branch_state.reveal = Some(branch);
        self.reveal_pending()
    }

    #[cfg(test)]
    pub(crate) fn revealing(&self) -> Option<&str> {
        self.branch_state.reveal.as_deref()
    }

    pub(super) fn reveal_pending(&mut self) -> Vec<Effect> {
        let Some(log) = self.log.live(self.latest()).cloned() else {
            return Vec::new();
        };
        let Some(name) = self.branch_state.reveal.take() else {
            return Vec::new();
        };
        let row = log.refs.iter().position(|chips| {
            chips
                .iter()
                .any(|c| matches!(c.kind, ChipKind::Branch { .. }) && c.text == name)
        });
        let Some(ix) = row else {
            self.error(ErrorCard::plain(
                "Branch not in the history",
                format!("{name} is not among the commits the history shows"),
            ));
            return Vec::new();
        };
        self.history_reveal(ix)
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{kinds, log_doc, opened};
    use super::super::{HistoryMsg, Msg};
    use super::*;
    use crate::tabs::Tab;

    #[test]
    fn a_branch_waits_for_the_log_then_its_tip_is_selected_in_the_history() {
        let (mut m, _) = opened();
        assert!(m.update(Msg::RevealBranch("feat/long".into())).is_empty());
        let fx = m.update(Msg::Log(1, Ok(log_doc())));
        assert!(
            fx.iter().any(|e| matches!(e, Effect::RevealHistory(3, 50))),
            "{:?}",
            kinds(&fx)
        );
        let tip = log_doc().commits[3].id.clone();
        assert_eq!(m.history.selected.as_deref(), Some(tip.as_str()));
        assert_eq!(m.tabs.active(), Some(&Tab::History));
        assert!(m.branch_state.reveal.is_none());
    }

    #[test]
    fn a_reveal_clears_the_query_so_its_row_is_in_the_table() {
        let (mut m, _) = opened();
        m.update(Msg::Log(1, Ok(log_doc())));
        m.update(Msg::History(HistoryMsg::Query("nothing like it".into())));
        assert_eq!(m.history_rows(), Some(&[][..]));
        m.update(Msg::RevealBranch("feat/long".into()));
        assert!(m.history_rows().is_none());
    }

    #[test]
    fn a_branch_the_history_lacks_is_an_error_card() {
        let (mut m, _) = opened();
        m.update(Msg::Log(1, Ok(log_doc())));
        assert!(m.update(Msg::RevealBranch("origin/main".into())).is_empty());
        assert_eq!(m.errors.last().unwrap().title, "Branch not in the history");
        assert!(m.branch_state.reveal.is_none());
        let fx = m.update(Msg::RevealBranch("main".into()));
        assert!(fx.iter().any(|e| matches!(e, Effect::RevealHistory(0, _))));
    }
}
