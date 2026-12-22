use super::{AttachMenu, BranchDoc, Gen, Popover, Reload, StashDoc, Stat};

#[derive(Debug, Default)]
pub(crate) struct BranchState {
    pub branches: Gen<BranchDoc>,
    pub(super) pop: Option<Popover>,
    pub(super) stashes: Gen<StashDoc>,
    pub(super) stats: std::collections::HashMap<String, Stat>,
    pub(super) reload: Reload,
    pub(super) reveal: Option<String>,
    pub(super) attach_menu: Option<AttachMenu>,
    pub(super) then_attach: Option<(String, mono_core::domain::TaskId)>,
    pub(super) orphans_folded: bool,
}
