use super::{InputEdit, TrailingNewline};

#[derive(Clone, Debug)]
pub(super) struct SaveState {
    pub(super) saved_step: u64,
    pub(super) saving: Option<u64>,
    pub(super) save_again: bool,
    pub(super) trailing: TrailingNewline,
    pub(super) unsaved: Vec<(u64, InputEdit)>,
    pub(super) unsaved_lost: bool,
    pub(super) save_version: Option<u64>,
}
