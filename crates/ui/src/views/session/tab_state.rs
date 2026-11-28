use iced::widget::text_editor;

use super::SessionView;
use super::model::TabId;
use crate::clipboard;

/// Where the transcript was left when the tab was last shown.
#[derive(Clone, Copy)]
pub(super) enum Place {
    End,
    At(f32),
}

impl Place {
    pub(super) fn of(offset: Option<f32>) -> Self {
        offset.map_or(Self::End, Self::At)
    }

    pub(super) fn offset(self) -> Option<f32> {
        match self {
            Self::End => None,
            Self::At(at) => Some(at),
        }
    }
}

/// What the view keeps for one tab besides the model. Closing the tab drops
/// the whole struct, so nothing of a closed tab outlives it.
#[derive(Default)]
pub(super) struct TabState {
    pub(super) composer: Option<text_editor::Content>,
    pub(super) shots: Vec<clipboard::Pasted>,
    pub(super) unsent: Option<(String, Vec<clipboard::Pasted>)>,
    pub(super) checking: bool,
    /// What the composer held when a branch check began: the text and the
    /// pictures that belong to the message being checked.
    pub(super) submitted: Option<(Option<String>, Vec<clipboard::Pasted>)>,
    pub(super) checked: bool,
    pub(super) lead: Option<String>,
    pub(super) warned: bool,
    pub(super) cache_ok: Option<time::OffsetDateTime>,
    pub(super) pin: Option<Place>,
    pub(super) queued: Option<String>,
    pub(super) crowded: Option<String>,
}

impl SessionView {
    pub(super) fn state(&mut self, id: TabId) -> &mut TabState {
        self.states.entry(id).or_default()
    }

    pub(super) fn composer_mut(&mut self, id: TabId) -> &mut text_editor::Content {
        self.state(id).composer.get_or_insert_default()
    }

    pub(super) fn set_composer(&mut self, id: TabId, content: text_editor::Content) {
        self.state(id).composer = Some(content);
    }

    pub(super) fn forget(&mut self, id: TabId) {
        self.states.remove(&id);
        self.guards.cancel(id);
        self.refused = self.refused.take().filter(|r| r.tab != id);
        self.asking = self.asking.filter(|t| *t != id);
        self.cache_asking = self.cache_asking.filter(|t| *t != id);
    }
}
