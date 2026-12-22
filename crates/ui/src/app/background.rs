use super::{
    Arc, AtomicBool, DiagnosticsCache, Lints, PipelineCache, Pipelines, Refresher, RunnerFor,
    refresher,
};

pub(super) struct Background {
    pub(super) runners: RunnerFor,
    pub(super) refresh: Option<refresher::Period>,
    pub(super) refresher: Refresher,
    pub(super) pipeline_cache: Arc<PipelineCache>,
    pub(super) pipelines: Pipelines,
    pub(super) pipeline_refresher: Refresher,
    pub(super) diag_cache: Arc<DiagnosticsCache>,
    pub(super) lints: Lints,
    pub(super) lint_cancel: Arc<AtomicBool>,
}
