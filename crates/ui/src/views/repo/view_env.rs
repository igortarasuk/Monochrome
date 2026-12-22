use std::sync::Arc;

use mono_agents::forge::RunnerFor;
use mono_core::zone::LocalZone;

pub(super) struct ViewEnv {
    pub(super) lint_runner: Arc<dyn mono_agents::lint::ToolRun>,
    pub(super) lint_stamps: Arc<std::sync::Mutex<Option<mono_agents::lint::Stamps>>>,
    pub(super) runners: RunnerFor,
    pub(super) search_path: Option<std::ffi::OsString>,
    pub(super) launch_env: mono_core::environment::Launch,
    pub(super) zone: LocalZone,
}
