use super::{DiffDoc, DiffKey, DiffTabs, ErrorCard, Gen, explorer};

#[derive(Debug, Default)]
pub(crate) struct DiffState {
    pub selection: Option<DiffKey>,
    pub auto: bool,
    pub diff: Gen<DiffDoc>,
    pub diff_tabs: DiffTabs,
    pub(super) diff_error: Option<(DiffKey, ErrorCard)>,
    pub committed: Gen<Option<mono_git::committed::Committed>>,
    pub committed_marks: std::collections::HashMap<String, explorer::Mark>,
}
