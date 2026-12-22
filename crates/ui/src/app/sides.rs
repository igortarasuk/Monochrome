use super::{Panes, Splitter, layout};

pub(super) struct Sides {
    pub(super) panes: Panes,
    pub(super) splitter: Splitter,
    pub(super) width: layout::Saved,
    pub(super) rail_splitter: Splitter,
    pub(super) rail_width: layout::Saved,
}
