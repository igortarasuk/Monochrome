use super::{RepoId, layout};

pub(super) struct CodePrefs {
    pub(super) show_ignored: bool,
    pub(super) ignored: layout::Saved,
    pub(super) diff_wrap: bool,
    pub(super) wrap_top: Option<(RepoId, usize)>,
    pub(super) trailing: mono_core::settings::TrailingNewline,
    pub(super) inline_blame: bool,
    pub(super) diff_layout: mono_core::settings::DiffLayout,
    pub(super) soft_wrap: bool,
}
