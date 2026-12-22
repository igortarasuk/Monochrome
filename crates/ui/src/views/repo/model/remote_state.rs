use mono_agents::forge::Pipeline;

use super::{MrAsk, MrLink};

#[derive(Debug, Default)]
pub(crate) struct RemoteState {
    pub(super) forge: Option<bool>,
    pub(super) confirm_mr: Option<MrAsk>,
    pub(super) mr_link: Option<MrLink>,
    pub(super) pipeline: Option<(u64, Pipeline)>,
    pub(super) ci_open: bool,
    pub(super) ci_folded: std::collections::HashSet<String>,
}
