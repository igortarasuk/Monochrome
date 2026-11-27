use iced::widget::container;
use iced::{Element, Length, Task};

use super::{App, Message, Overlay};
use crate::keymap::{Chord, Key};
use crate::kit;
use crate::theme::Look;
use crate::views::quick::{Msg, model};

pub(super) const QUICK_CHORD: Chord = Chord::ctrl_shift(Key::Char(' '));
const WIDTH: f32 = 560.0;

impl App {
    pub(super) fn show_quick(&mut self, text: Option<String>) -> Task<Message> {
        self.quick.model.repo = self.rail.model.selected();
        self.overlay = Some(Overlay::Quick);
        self.quick
            .update(Msg::Model(model::Msg::Show(text)))
            .map(Message::Quick)
    }

    pub(super) fn raise_quick(&mut self, text: Option<String>) -> Task<Message> {
        let raise = if text.is_some() {
            iced::window::latest().and_then(|id| {
                let ask = Some(iced::window::UserAttention::Informational);
                iced::window::request_user_attention(id, ask)
            })
        } else {
            iced::window::latest().and_then(iced::window::gain_focus)
        };
        Task::batch([raise, self.show_quick(text)])
    }

    pub(super) fn quick_apply(&mut self, msg: Msg) -> Task<Message> {
        if let Msg::Start(id) = msg {
            return self.mono_run(id);
        }
        self.quick.update(msg).map(Message::Quick)
    }

    pub(super) fn quick_card(&self, l: Look) -> Element<'_, Message> {
        let card = kit::card::card(l, self.quick.view(l).map(Message::Quick));
        container(container(card).width(WIDTH))
            .width(Length::Fill)
            .center_x(Length::Fill)
            .padding(iced::Padding::ZERO.top(l.row_h() * 4.0))
            .into()
    }
}
