use super::{DiskStamp, External};

#[derive(Clone, Debug)]
pub(super) struct DiskState {
    pub(super) disk: Option<DiskStamp>,
    pub(super) seen: Option<DiskStamp>,
    pub(super) unreadable: bool,
    pub(super) force: bool,
    pub(super) checked_at: u64,
    pub(super) external: External,
}
