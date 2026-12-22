use iced::widget::text_editor;

use super::{comments_view, diff_view};

#[derive(Default)]
pub(crate) struct DiffPane {
    pub(super) wraps: diff_view::Wraps,
    pub(super) diff_clip: Option<crate::widgets::clip::Open<Option<String>>>,
    pub(super) diff_all: u64,
    pub(super) comment_box: text_editor::Content,
    pub(super) box_seq: Option<u64>,
    pub(super) cards: comments_view::Cards,
}
