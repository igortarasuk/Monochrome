use super::{HistoryRows, model};

#[derive(Default)]
pub(super) struct Pointer {
    pub(super) history_hover: Option<String>,
    pub(super) history_hover_at: Option<(usize, HistoryRows)>,
    pub(super) explorer_hover: Option<String>,
    pub(super) in_explorer: bool,
    pub(super) changes_hover: Option<(model::Section, String)>,
    pub(super) in_changes: bool,
}

impl Pointer {
    pub(super) fn explorer_row(&mut self, path: String, on: bool) {
        if on {
            self.explorer_hover = Some(path);
        } else if self.explorer_hover.as_ref() == Some(&path) {
            self.explorer_hover = None;
        }
    }

    pub(super) fn explorer_inside(&mut self, inside: bool) {
        self.in_explorer = inside;
        if !inside {
            self.explorer_hover = None;
        }
    }

    pub(super) fn changes_row(&mut self, section: model::Section, path: String, on: bool) {
        let key = (section, path);
        if on {
            self.changes_hover = Some(key);
        } else if self.changes_hover.as_ref() == Some(&key) {
            self.changes_hover = None;
        }
    }

    pub(super) fn changes_inside(&mut self, inside: bool) {
        self.in_changes = inside;
        if !inside {
            self.changes_hover = None;
        }
    }
}
