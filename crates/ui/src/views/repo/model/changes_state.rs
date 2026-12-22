use std::collections::HashSet;

use super::{ChangesOpen, DiscardAsk, Gen, Layout, TreeId};

#[derive(Debug, Default)]
pub(crate) struct ChangesState {
    pub collapsed: HashSet<TreeId>,
    pub(crate) changes_menu: Option<ChangesOpen>,
    pub changes_layout: Layout,
    pub discard_ask: Option<DiscardAsk>,
    pub(super) changes_focused: bool,
    pub dirty: Gen<(u64, u64)>,
}
