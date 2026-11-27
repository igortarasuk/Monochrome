use iced::widget::{column, row};
use iced::{Element, Length};

use super::model::{self, Model, State};
use super::{INPUT_ID, Msg};
use crate::kit::button::primary;
use crate::kit::chip::choice;
use crate::kit::input::input_submit;
use crate::kit::row::{GAP, PAD};
use crate::theme::{self, Look, color};

pub(crate) fn status(m: &Model) -> (String, u32) {
    match &m.state {
        State::Failed(e) => (e.clone(), theme::ERROR),
        State::Sent => (
            "Started: the answer is in its session tab. Esc closes.".into(),
            theme::TEXT_MUTED,
        ),
        State::Sending => ("sending…".into(), theme::TEXT_MUTED),
        State::Idle if m.monos.is_empty() => (
            "No monos yet. Create one in Settings → Monos.".into(),
            theme::TEXT_MUTED,
        ),
        State::Idle if m.hint => (
            "This text came from outside the app: press Send to run it.".into(),
            theme::MODIFIED,
        ),
        State::Idle => ("Enter sends. Esc closes.".into(), theme::TEXT_FAINT),
    }
}

pub(super) fn page(m: &Model, l: Look) -> Element<'_, Msg> {
    let chips = m.monos.iter().map(|(id, name)| {
        let press = Msg::Model(model::Msg::Pick(*id));
        choice(l, name.as_str(), m.picked == Some(*id), press)
    });
    let ok = m.refusal().is_none();
    let send = ok.then_some(Msg::Model(model::Msg::Send));
    let submit = ok.then_some(Msg::Model(model::Msg::Submit));
    let line = input_submit(
        l,
        INPUT_ID,
        None,
        "Ask a Mono",
        &m.text,
        |t| Msg::Model(model::Msg::Text(t)),
        submit,
    );
    let (said, tone) = status(m);
    column![
        row(chips).spacing(GAP).wrap().vertical_spacing(GAP),
        row![
            iced::widget::container(line).width(Length::Fill),
            primary(l, "Send", send)
        ]
        .spacing(GAP),
        l.text(said).size(l.meta()).color(color(tone)),
    ]
    .spacing(GAP)
    .padding(PAD)
    .into()
}
