use super::{HashMap, RepoId, StripState, Tab, strip};

pub(super) struct TabStrip {
    pub(super) tab_hover: Option<(strip::TabSlot, Tab)>,
    pub(super) strip_menu: Option<strip::StripMenu>,
    pub(super) strips: HashMap<(RepoId, u32), StripState>,
    pub(super) strip_sig: strip::StripSig,
}
