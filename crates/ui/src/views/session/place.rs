use iced::Task;

use super::model::TabId;
use super::tab_state::Place;
use super::transcript::{self, Laid};
use super::{Msg, SessionView};
use crate::widgets::virtual_list::{self, Port, VirtualList};

impl SessionView {
    pub(super) fn shown_after(&mut self, before: Option<TabId>) -> Task<Msg> {
        if self.model.active == before {
            return Task::none();
        }
        if let Some(old) = before.filter(|id| self.model.tab(*id).is_some()) {
            let at = (!self.follow).then(|| self.list.offset());
            self.state(old).pin = Some(Place::of(at));
        }
        self.land()
    }

    pub(super) fn land(&mut self) -> Task<Msg> {
        let Some(id) = self.model.active else {
            return Task::none();
        };
        let at = self
            .states
            .get(&id)
            .and_then(|s| s.pin)
            .and_then(Place::offset);
        self.follow = at.is_none();
        self.show(id, at)
    }

    pub(super) fn show(&mut self, id: TabId, at: Option<f32>) -> Task<Msg> {
        let empty = Laid::default();
        let laid = self.model.agent(id).map_or(&empty, |a| &*a.laid);
        let extra = transcript::extra_at(self.look, laid);
        let rows = laid.rows.len();
        self.list.show_source_sparse(id, at, rows, &extra)
    }

    pub(crate) fn restore(&mut self) -> Task<Msg> {
        if let Some(id) = self.model.active {
            let at = (!self.follow).then(|| self.list.offset());
            self.state(id).pin = Some(Place::of(at));
        }
        self.land()
    }

    pub(super) fn keep_place(&mut self, id: TabId, old: &Laid) -> Task<Msg> {
        if self.model.active != Some(id) {
            return Task::none();
        }
        let Some(a) = self.model.agent(id) else {
            return Task::none();
        };
        if self.follow {
            return self.show(id, None);
        }
        let h = self.list.row_height().max(1.0);
        let offset = self.list.offset();
        let (was, now) = (
            transcript::extra_at(self.look, old),
            transcript::extra_at(self.look, &a.laid),
        );
        let (was, now) = (
            virtual_list::Sparse::new(h, &was),
            virtual_list::Sparse::new(h, &now),
        );
        let top = was.range(offset, 0.0, old.rows.len()).start;
        let Some(row) = old.anchor(top).and_then(|at| a.laid.row_of(at)) else {
            return Task::none();
        };
        let moved = now.top(row) + offset - was.top(top);
        if (moved - offset).abs() < 0.5 {
            return Task::none();
        }
        self.show(id, Some(moved))
    }

    pub(super) fn in_split(&self, id: TabId) -> bool {
        self.model.active != Some(id) && self.model.split.is_some_and(|(_, o)| o == id)
    }

    pub(super) fn list_of(&self, id: TabId) -> &VirtualList {
        if self.in_split(id) {
            &self.split_list
        } else {
            &self.list
        }
    }

    pub(super) fn offers_end(&self, id: TabId) -> bool {
        self.model.active == Some(id) && !self.follow && !self.in_split(id)
    }

    pub(super) fn jump_to_end(&mut self, id: TabId) -> Task<Msg> {
        if !self.offers_end(id) {
            return Task::none();
        }
        self.follow = true;
        self.show(id, None)
    }

    pub(super) fn follows(&self, port: Port) -> bool {
        let half = self.list.row_height() / 2.0;
        let end = port.offset + port.height >= port.content - half;
        end || (self.follow && port.offset >= self.list.offset().min(port.content) - half)
    }
}
