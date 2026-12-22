use super::{Arc, Hunks};

#[derive(Clone, Debug)]
pub(super) struct BaseDiff {
    pub(super) base: Option<(u64, Arc<str>)>,
    pub(super) committed_base: Option<Arc<str>>,
    pub(super) committed_seq: u64,
    pub(super) hunks: Option<Hunks>,
    pub(super) diffing: bool,
}
