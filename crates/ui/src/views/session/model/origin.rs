use std::path::PathBuf;

use mono_agents::harness::Profile;

use crate::views::session::agent::OwnWorktree;

#[derive(Debug)]
pub(crate) struct Origin {
    pub(crate) resolve: bool,
    pub(crate) branch: Option<String>,
    pub(crate) spawn_model: Option<String>,
    pub(crate) profile: Option<String>,
    pub(crate) launch_profile: Option<Profile>,
    pub(crate) resume_id: Option<String>,
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) gone: Option<PathBuf>,
    pub(crate) worktree: Option<OwnWorktree>,
    pub(super) adopted: bool,
    pub(crate) fork: bool,
}
