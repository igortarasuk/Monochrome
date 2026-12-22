use super::agent_tab::ModeBefore;
use crate::views::session::choice::Choice;

#[derive(Debug)]
pub(crate) struct Knobs {
    pub(crate) choice: Choice,
    pub(crate) picked: bool,
    pub(super) asked: Choice,
    pub(super) launched: Choice,
    pub(super) first: Choice,
    pub(crate) reported: Choice,
    pub(super) mode_before: Option<ModeBefore>,
}
