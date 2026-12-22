use std::sync::Arc;

use crate::views::session::transcript::Laid;

#[derive(Debug)]
pub(crate) struct PageLayout {
    pub(crate) laid: Arc<Laid>,
    pub(super) laid_rev: u64,
    pub(super) rev: u64,
    pub(super) laying: Option<u64>,
    pub(crate) cols: usize,
}
