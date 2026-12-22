#[derive(Default)]
pub(super) struct LastShown {
    pub(super) history_was_shown: bool,
    pub(super) search_was_shown: bool,
    pub(super) session_was_shown: bool,
    pub(super) previews_drawn: std::collections::HashMap<String, Option<u64>>,
}
