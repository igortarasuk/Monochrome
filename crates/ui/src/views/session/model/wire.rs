use mono_agents::harness::Recorder;

use crate::views::session::agent::AgentLink;

#[derive(Debug)]
pub(crate) struct Wire {
    pub(super) link: Option<AgentLink>,
    pub(super) seq: u64,
    pub(super) pid: Option<u32>,
    pub(super) run: u64,
    pub(super) launch: u64,
    pub(super) recorder: Option<Recorder>,
}
