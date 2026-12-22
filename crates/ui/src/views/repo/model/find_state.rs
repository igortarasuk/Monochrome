use super::Finder;

#[derive(Debug, Default)]
pub(crate) struct FindState {
    pub(super) finder: Option<Finder>,
    pub(super) recent: Vec<String>,
    pub(super) found: Option<String>,
}
