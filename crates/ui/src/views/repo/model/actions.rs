use mono_git::ops::OpRequest;
use mono_git::state::Op;

use super::{
    DiffKey, EditorInput, Effect, FoldAct, HunkOp, Input, PreviewMsg, RepoModel, Section, Tab,
    Tabs, Trigger,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum RepoAction {
    Stage,
    Unstage,
    StageHunk,
    UnstageHunk,
    OpenHere,
    CopyPath,
    ToggleDiffMode,
    ToggleCiJobs,
    FoldAtCursor,
    UnfoldAtCursor,
    FoldAll,
    UnfoldAll,
    ToggleSoftWrap,
    PreviewMarkdown,
    SavePreview,
    OpenDiffFile,
    LintNow,
    ToggleTerminal,
    SendToTerminal,
}

impl RepoAction {
    pub(crate) const ALL: [RepoAction; 19] = [
        RepoAction::Stage,
        RepoAction::Unstage,
        RepoAction::StageHunk,
        RepoAction::UnstageHunk,
        RepoAction::OpenHere,
        RepoAction::CopyPath,
        RepoAction::ToggleDiffMode,
        RepoAction::ToggleCiJobs,
        RepoAction::FoldAtCursor,
        RepoAction::UnfoldAtCursor,
        RepoAction::FoldAll,
        RepoAction::UnfoldAll,
        RepoAction::ToggleSoftWrap,
        RepoAction::PreviewMarkdown,
        RepoAction::SavePreview,
        RepoAction::OpenDiffFile,
        RepoAction::LintNow,
        RepoAction::ToggleTerminal,
        RepoAction::SendToTerminal,
    ];

    pub(crate) fn fold_act(self) -> Option<FoldAct> {
        Some(match self {
            RepoAction::FoldAtCursor => FoldAct::Fold,
            RepoAction::UnfoldAtCursor => FoldAct::Unfold,
            RepoAction::FoldAll => FoldAct::FoldAll,
            RepoAction::UnfoldAll => FoldAct::UnfoldAll,
            _ => return None,
        })
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            RepoAction::Stage => "Stage file",
            RepoAction::Unstage => "Unstage file",
            RepoAction::StageHunk => "Stage hunk",
            RepoAction::UnstageHunk => "Unstage hunk",
            RepoAction::OpenHere => "Open file at this line",
            RepoAction::CopyPath => "Copy path",
            RepoAction::ToggleDiffMode => "Toggle diff: mirror / stacked",
            RepoAction::ToggleCiJobs => "Toggle CI jobs",
            RepoAction::FoldAtCursor => "Fold at the cursor",
            RepoAction::UnfoldAtCursor => "Unfold at the cursor",
            RepoAction::FoldAll => "Fold all",
            RepoAction::UnfoldAll => "Unfold all",
            RepoAction::ToggleSoftWrap => "Toggle soft wrap",
            RepoAction::PreviewMarkdown => "Toggle Markdown preview / source",
            RepoAction::SavePreview => "Save the previewed file",
            RepoAction::OpenDiffFile => "Open File",
            RepoAction::LintNow => "Lint now",
            RepoAction::ToggleTerminal => "Toggle terminal",
            RepoAction::SendToTerminal => "Send to Terminal",
        }
    }
}

impl RepoModel {
    fn edit_target(&self, top: usize) -> Option<(String, u32)> {
        self.tabs.file_target(top).or_else(|| self.target(top))
    }

    pub(crate) fn available(&self, a: RepoAction, top: usize) -> bool {
        if a == RepoAction::ToggleCiJobs {
            return self.pipeline().is_some();
        }
        if a == RepoAction::PreviewMarkdown {
            return self.focused_markdown().is_some();
        }
        if a == RepoAction::SavePreview {
            return self.dirty_preview().is_some();
        }
        if a == RepoAction::LintNow {
            return self.snapshot.is_some();
        }
        if a == RepoAction::ToggleTerminal {
            return true;
        }
        let on_file = [RepoAction::ToggleSoftWrap, RepoAction::SendToTerminal];
        if a.fold_act().is_some() || on_file.contains(&a) {
            return self.focused_file().is_some();
        }
        if self.tabs.file_target(top).is_some() {
            return a == RepoAction::CopyPath;
        }
        if !self.diff_shown() {
            return false;
        }
        let allowed = self.allowed();
        let idle = self.pending.is_none();
        match a {
            RepoAction::Stage => {
                idle && matches!(self.diff_state.selected_path(), Some((s, _)) if s != Section::Staged)
                    && allowed.contains(&Op::Stage)
            }
            RepoAction::Unstage => {
                idle && matches!(self.diff_state.selected_path(), Some((Section::Staged, _)))
                    && allowed.contains(&Op::Unstage)
            }
            RepoAction::StageHunk => self
                .diff_state
                .diff
                .get()
                .is_some_and(|d| self.hunk_allowed(d, HunkOp::Stage)),
            RepoAction::UnstageHunk => self
                .diff_state
                .diff
                .get()
                .is_some_and(|d| self.hunk_allowed(d, HunkOp::Unstage)),
            RepoAction::CopyPath => self.edit_target(top).is_some(),
            RepoAction::OpenHere => {
                matches!(self.diff_state.selection, Some(DiffKey::Path { .. }))
                    && self.target(top).is_some()
            }
            RepoAction::ToggleDiffMode => self.diff_state.diff.get().is_some(),
            RepoAction::OpenDiffFile => self
                .selected_file(top)
                .is_some_and(|f| self.diff_state.open_file_refusal(f).is_none()),
            RepoAction::ToggleCiJobs
            | RepoAction::FoldAtCursor
            | RepoAction::UnfoldAtCursor
            | RepoAction::FoldAll
            | RepoAction::UnfoldAll
            | RepoAction::ToggleSoftWrap
            | RepoAction::PreviewMarkdown
            | RepoAction::SavePreview
            | RepoAction::LintNow
            | RepoAction::ToggleTerminal
            | RepoAction::SendToTerminal => false,
        }
    }

    pub(super) fn action(&mut self, a: RepoAction, top: usize) -> Vec<Effect> {
        if !self.available(a, top) {
            return Vec::new();
        }
        match a {
            RepoAction::Stage | RepoAction::Unstage => {
                let Some((_, path)) = self.diff_state.selected_path() else {
                    return Vec::new();
                };
                let paths = vec![path.to_owned()];
                self.file_op(if a == RepoAction::Stage {
                    OpRequest::Stage { paths }
                } else {
                    OpRequest::Unstage { paths }
                })
            }
            RepoAction::StageHunk | RepoAction::UnstageHunk => self
                .current_hunk(top)
                .map(|(f, h)| self.hunk(f, h))
                .unwrap_or_default(),
            RepoAction::CopyPath => self
                .edit_target(top)
                .map(|(p, _)| vec![Effect::Copy(p)])
                .unwrap_or_default(),
            RepoAction::OpenHere => match self.target(top) {
                Some((rel, line)) if self.diff_live() => self.open_at(&rel, line),
                Some(_) => {
                    self.set_notice("the diff changed underneath: look again");
                    Vec::new()
                }
                None => Vec::new(),
            },
            RepoAction::ToggleCiJobs => {
                self.toggle_ci();
                Vec::new()
            }
            RepoAction::PreviewMarkdown => match self.focused_markdown() {
                Some((group, rel, false)) => self.preview_msg(PreviewMsg::Open {
                    rel,
                    group,
                    split: false,
                }),
                Some((group, rel, true)) => self.preview_msg(PreviewMsg::Source {
                    rel,
                    group,
                    split: false,
                }),
                None => Vec::new(),
            },
            RepoAction::SavePreview => self.save_preview(),
            RepoAction::LintNow => self.lint.lint_trigger(Trigger::Palette),
            RepoAction::ToggleTerminal | RepoAction::SendToTerminal => Vec::new(),
            RepoAction::FoldAtCursor
            | RepoAction::UnfoldAtCursor
            | RepoAction::FoldAll
            | RepoAction::UnfoldAll
            | RepoAction::ToggleSoftWrap => {
                let Some((group, rel)) = self.focused_file() else {
                    return Vec::new();
                };
                let input = match a.fold_act() {
                    Some(act) => Input::Fold(act),
                    None => Input::ToggleWrap,
                };
                let view = self.editors.view(group, &rel);
                let input = EditorInput {
                    input,
                    rows: view.rows,
                    cols: view.cols,
                };
                self.edit(group, &rel, input)
            }
            RepoAction::ToggleDiffMode => self.set_layout(self.diff_state.mode().other(), top),
            RepoAction::OpenDiffFile => match self.selected_file(top) {
                Some(f) => self.open_card(f, top),
                None => Vec::new(),
            },
        }
    }
}

impl Tabs {
    fn file_target(&self, top: usize) -> Option<(String, u32)> {
        match self.active() {
            Some(Tab::File(rel)) => Some((rel.clone(), u32::try_from(top + 1).ok()?)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
