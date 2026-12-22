use super::{Generate, commit_chain, primary};

#[derive(Debug, Default)]
pub(crate) struct CommitFlow {
    pub(super) push_after: Option<commit_chain::After>,
    pub(super) generating: Option<Generate>,
    pub(super) generate_note: Option<(Generate, String)>,
    pub(super) commit_ask: Option<commit_chain::CommitAsk>,
    pub(super) confirm_push: Option<primary::PushAsk>,
}
