use iced::Task;

use crate::views::repo::model::Focus;
use crate::views::repo::{
    Msg, PROMPT_ID, RepoView, branch_view, chrome, comments_view, diff_view, editor_id, search_view,
};

impl RepoView {
    pub(super) fn focus(&mut self, focus: Focus) -> Task<Msg> {
        use iced::widget::operation::focus as focus_on;
        match focus {
            Focus::Bar(group, kind) => focus_on(chrome::field_id(group, kind)),
            Focus::Editor(group) => focus_on(editor_id(group)),
            Focus::Prompt => focus_on(PROMPT_ID),
            Focus::DiffFind => focus_on(diff_view::FIND_ID),
            Focus::Comment => focus_on(comments_view::COMMENT_ID),
            Focus::Popover => focus_on(branch_view::BOX_ID),
            Focus::Search(field) => focus_on(search_view::field_id(field)),
            Focus::Finder => {
                self.finder_opened += 1;
                let top = self.lists.finder.set_source(self.finder_opened);
                top.chain(focus_on(search_view::FINDER_BOX_ID))
            }
        }
    }

    pub(super) fn scroll_diff(&mut self, row: usize, n: usize) -> Task<Msg> {
        let extra = self
            .model
            .shown()
            .map(|s| self.diff_extras(&s))
            .unwrap_or_default();
        self.lists.diff.scroll_to_sparse(row, n, &extra)
    }

    pub(super) fn reveal_search(&mut self, row: usize) -> Task<Msg> {
        let n = self.model.search.rows().len();
        self.lists.search.reveal(row, n)
    }

    pub(super) fn copy_path(&self, rel: &str) -> Task<Msg> {
        match &self.session {
            Some(s) if rel.is_empty() => iced::clipboard::write(s.root.display().to_string()),
            Some(s) => iced::clipboard::write(s.root.join(rel).display().to_string()),
            None => Task::none(),
        }
    }

    pub(super) fn explain_ignored(&self, rel: &str) -> Task<Msg> {
        match &self.session {
            Some(s) => Task::done(Msg::Why(s.root.join(rel).display().to_string())),
            None => Task::none(),
        }
    }
}
