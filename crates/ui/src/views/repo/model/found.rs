use super::{Effect, Focus, RepoModel};

impl RepoModel {
    pub(super) fn show_found(&mut self, rel: String) -> Vec<Effect> {
        if !super::super::file::inside(&rel) {
            return Vec::new();
        }
        if self.snapshot.is_none() {
            self.finding.found = Some(rel);
            return Vec::new();
        }
        self.show_file(&rel, false);
        let mut fx = self.activated();
        fx.push(Effect::Focus(Focus::Editor(self.tabs.focus_group())));
        fx
    }

    pub(super) fn found_pending(&mut self) -> Vec<Effect> {
        match self.finding.found.take() {
            Some(rel) => self.show_found(rel),
            None => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{at, opened};
    use super::super::{Effect, Focus, Msg, RepoModel};
    use crate::tabs::Tab;

    #[test]
    fn a_found_file_opens_in_the_preview_tab_of_an_open_project() {
        let (mut m, _) = opened();
        let fx = m.update(Msg::ShowFound("src/lib.rs".into()));
        assert_eq!(m.tabs.active(), Some(&Tab::File("src/lib.rs".into())));
        assert!(
            fx.iter()
                .any(|e| matches!(e, Effect::LoadDoc(p) if p == "src/lib.rs"))
        );
        assert!(
            fx.iter()
                .any(|e| matches!(e, Effect::Focus(Focus::Editor(_))))
        );
    }

    #[test]
    fn a_found_file_waits_for_the_first_snapshot() {
        let mut m = RepoModel::default();
        assert!(m.update(Msg::ShowFound("src/lib.rs".into())).is_empty());
        assert_eq!(m.tabs.active(), None);
        let fx = m.update(Msg::Opened {
            snapshot: at(1),
            policy: None,
            watch_error: None,
        });
        assert_eq!(m.tabs.active(), Some(&Tab::File("src/lib.rs".into())));
        assert!(fx.iter().any(|e| matches!(e, Effect::LoadDoc(_))));
        assert!(m.finding.found.is_none());
    }

    #[test]
    fn a_path_outside_the_tree_is_refused() {
        let (mut m, _) = opened();
        for bad in ["../etc/passwd", "/etc/passwd", ""] {
            assert!(m.update(Msg::ShowFound(bad.into())).is_empty(), "{bad:?}");
            assert!(m.finding.found.is_none());
        }
        assert_ne!(m.tabs.active(), Some(&Tab::File("../etc/passwd".into())));
    }
}
