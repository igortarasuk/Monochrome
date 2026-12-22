use mono_core::domain::RepoId;

use super::{
    BRANCH_LIST, CI_LIST, CONFLICT_LIST, DETAIL_LIST, DIFF_LIST, EXPLORER_LIST, FINDER_LIST,
    FOLLOW_FILES_LIST, FOLLOW_TREE_LIST, HISTORY_LIST, List, MR_FILES_LIST, ORPHAN_LIST, PDF_LIST,
    PROBLEMS_LIST, REVIEW_LIST, SEARCH_LIST, SESSION_LIST, STASH_LIST, TREE_LIST,
};
use crate::kit;
use crate::theme::Look;
use crate::widgets::virtual_list::{Port, VirtualList};

pub(super) struct Lists {
    pub(super) tree: VirtualList,
    pub(super) diff: VirtualList,
    pub(super) history: VirtualList,
    pub(super) detail: VirtualList,
    pub(super) branch: VirtualList,
    pub(super) stash: VirtualList,
    pub(super) conflict: VirtualList,
    pub(super) explorer: VirtualList,
    pub(super) session: VirtualList,
    pub(super) orphan: VirtualList,
    pub(super) mr_files: VirtualList,
    pub(super) ci: VirtualList,
    pub(super) search: VirtualList,
    pub(super) finder: VirtualList,
    pub(super) problems: VirtualList,
    pub(super) review: VirtualList,
    pub(super) pdf: VirtualList,
    pub(super) follow_tree: VirtualList,
    pub(super) follow_files: VirtualList,
}

impl Lists {
    pub(super) fn new(id: RepoId) -> Self {
        Self {
            tree: VirtualList::rows(TREE_LIST).of_project(TREE_LIST, id),
            diff: VirtualList::rows(DIFF_LIST)
                .of_project(DIFF_LIST, id)
                .tracking_width(),
            history: VirtualList::rows(HISTORY_LIST).of_project(HISTORY_LIST, id),
            detail: VirtualList::rows(DETAIL_LIST).of_project(DETAIL_LIST, id),
            branch: VirtualList::token(BRANCH_LIST, Look::row2).of_project(BRANCH_LIST, id),
            stash: VirtualList::token(STASH_LIST, Look::row2).of_project(STASH_LIST, id),
            conflict: VirtualList::rows(CONFLICT_LIST).of_project(CONFLICT_LIST, id),
            explorer: VirtualList::rows(EXPLORER_LIST).of_project(EXPLORER_LIST, id),
            session: VirtualList::token(SESSION_LIST, kit::row::row3).of_project(SESSION_LIST, id),
            orphan: VirtualList::scaled(ORPHAN_LIST, 2.0).of_project(ORPHAN_LIST, id),
            mr_files: VirtualList::rows(MR_FILES_LIST).of_project(MR_FILES_LIST, id),
            ci: VirtualList::rows(CI_LIST).of_project(CI_LIST, id),
            search: VirtualList::rows(SEARCH_LIST).of_project(SEARCH_LIST, id),
            finder: VirtualList::rows(FINDER_LIST).of_project(FINDER_LIST, id),
            problems: VirtualList::rows(PROBLEMS_LIST).of_project(PROBLEMS_LIST, id),
            review: VirtualList::token(REVIEW_LIST, Look::row2).of_project(REVIEW_LIST, id),
            pdf: VirtualList::rows(PDF_LIST)
                .of_project(PDF_LIST, id)
                .tracking_width(),
            follow_tree: VirtualList::rows(FOLLOW_TREE_LIST).of_project(FOLLOW_TREE_LIST, id),
            follow_files: VirtualList::rows(FOLLOW_FILES_LIST).of_project(FOLLOW_FILES_LIST, id),
        }
    }

    pub(super) fn scrolled(&mut self, list: List, v: Port) {
        match list {
            List::Tree => self.tree.scrolled(v),
            List::Diff => self.diff.scrolled(v),
            List::History => self.history.scrolled(v),
            List::HistoryFiles => self.detail.scrolled(v),
            List::Branches => self.branch.scrolled(v),
            List::Stashes => self.stash.scrolled(v),
            List::Conflicts => self.conflict.scrolled(v),
            List::Explorer => self.explorer.scrolled(v),
            List::Sessions => self.session.scrolled(v),
            List::Orphans => self.orphan.scrolled(v),
            List::MrFiles => self.mr_files.scrolled(v),
            List::Ci => self.ci.scrolled(v),
            List::Search => self.search.scrolled(v),
            List::Finder => self.finder.scrolled(v),
            List::Problems => self.problems.scrolled(v),
            List::Review => self.review.scrolled(v),
            List::Pdf => self.pdf.scrolled(v),
            List::FollowTree => self.follow_tree.scrolled(v),
            List::FollowFiles => self.follow_files.scrolled(v),
        }
    }
}
