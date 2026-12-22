use super::{Highlights, InputEdit, Lang, Symbols, Tree};

#[derive(Clone, Debug)]
pub(super) struct SyntaxState {
    pub(super) lang: Option<Lang>,
    pub(super) tree: Option<Tree>,
    pub(super) tree_version: u64,
    pub(super) pending: Vec<(u64, InputEdit)>,
    pub(super) parsing: bool,
    pub(super) highlights: Option<Highlights>,
    pub(super) symbols: Option<Symbols>,
}
