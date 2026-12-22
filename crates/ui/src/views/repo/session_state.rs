use std::path::PathBuf;
use std::sync::Arc;

use super::{follow, jobs};
use crate::views::session;

#[derive(Default)]
pub(crate) struct SessionState {
    pub(super) follow: Option<follow::Follow>,
    pub(super) follow_epoch: u64,
    pub(super) watched: std::collections::HashMap<mono_core::domain::SessionId, Arc<jobs::Watched>>,
    pub(super) term_dirs: std::collections::HashMap<session::model::TabId, PathBuf>,
    pub(super) session_lines: std::collections::HashMap<session::model::TabId, (u64, u64)>,
    pub(super) lines_reading: std::collections::HashMap<session::model::TabId, bool>,
}
