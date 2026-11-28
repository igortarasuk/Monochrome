use iced::{Task, window};

use super::{App, Message};
use crate::layout;

#[allow(
    clippy::needless_pass_by_value,
    reason = "the signature iced's listen_with takes"
)]
pub(super) fn drag_event(
    event: iced::Event,
    _status: iced::event::Status,
    _id: window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
            Some(Message::SplitterMoved(position.x))
        }
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left)) => {
            Some(Message::SplitterReleased)
        }
        _ => None,
    }
}

impl App {
    pub(super) fn relayout_selected(&mut self) -> Task<Message> {
        let Some(id) = self.rail.model.selected() else {
            return Task::none();
        };
        self.projects
            .get_mut(&id)
            .map_or_else(Task::none, |v| v.relayout().discard())
    }

    pub(super) fn workspace_released(&mut self) -> Task<Message> {
        let Some(width) = self.splitter.release() else {
            return Task::none();
        };
        let relayout = self.relayout_selected();
        match self.db.clone() {
            Some(db) => {
                self.width_seq += 1;
                let (seq, gate) = (self.width_seq, self.width_gate.clone());
                Task::batch([
                    relayout,
                    self.pool.task(
                        move || layout::write_width(&db, width, seq, &gate),
                        |r| Message::WidthSaved(r.unwrap_or(Err("width writer died".into()))),
                    ),
                ])
            }
            None => relayout,
        }
    }

    pub(super) fn rail_released(&mut self) -> Task<Message> {
        let Some(width) = self.rail_splitter.release() else {
            return Task::none();
        };
        let relayout = self.relayout_selected();
        match self.db.clone() {
            Some(db) => {
                self.rail_width_seq += 1;
                let (seq, gate) = (self.rail_width_seq, self.rail_width_gate.clone());
                Task::batch([
                    relayout,
                    self.pool.task(
                        move || layout::write_rail_width(&db, width, seq, &gate),
                        |r| Message::RailWidthSaved(r.unwrap_or(Err("width writer died".into()))),
                    ),
                ])
            }
            None => relayout,
        }
    }
}
