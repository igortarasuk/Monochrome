use super::layout;

pub(super) struct ProfileState {
    pub(super) window_profile: Option<String>,
    pub(super) window_profile_write: layout::Saved,
    pub(super) pages_profile: Option<String>,
    pub(super) leases_sent: Vec<(String, String)>,
    pub(super) profile_menu: bool,
}
