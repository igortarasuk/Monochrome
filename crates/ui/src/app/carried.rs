use super::{RepoId, views};

pub(super) struct Carried {
    pub(super) reveal: Option<(RepoId, String)>,
    pub(super) handoff: Option<views::calendar::model::detail::Handoff>,
    pub(super) mono_handoff: Option<views::monos::page::Handoff>,
}
