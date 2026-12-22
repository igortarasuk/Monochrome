use super::{ApprovalCard, QuestionAsk};
use crate::views::session::agent::Paused;

#[derive(Debug)]
pub(crate) struct Asks {
    pub(crate) approval: std::collections::VecDeque<ApprovalCard>,
    pub(crate) questions: std::collections::HashMap<String, QuestionAsk>,
    pub(crate) picks: Vec<String>,
    pub(crate) typed: String,
    pub(crate) waiting: Option<(u64, Box<Paused>)>,
    pub(super) answering: std::collections::VecDeque<(ApprovalCard, bool)>,
}
