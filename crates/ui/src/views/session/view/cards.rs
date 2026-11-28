use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{column, container, row};
use iced::{Border, Element, Length};

use super::{
    ALLOW, ALWAYS, APPROVAL_ID, FULL_INPUT, GAP, PERMIT_ALLOW, PERMIT_DENY, SKIP, TX_TOP,
    shots_label,
};

use crate::icons::ui::{self, Ui};
use crate::kit;
use crate::theme::{self, Look, color};
use crate::views::session::agent::{Answer, EnvAsk};
use crate::views::session::guard::{self, Guard};
use crate::views::session::model::{AgentTab, ApprovalCard, TabId};
use crate::views::session::transcript;
use crate::views::session::{Msg, SessionView};

pub(super) fn ask_tone(card: &ApprovalCard) -> u32 {
    if card.question {
        theme::QUESTION
    } else {
        theme::WAITING
    }
}

pub(crate) fn approval<'a>(
    l: Look,
    id: TabId,
    card: Option<&ApprovalCard>,
) -> Option<Element<'a, Msg>> {
    let card = card?;
    let edge = ask_tone(card);
    let press = |allowed: bool| Some(Msg::Permit(id, card.run, card.request_id.clone(), allowed));
    let mut body = column![
        l.text(card.title())
            .color(color(theme::TEXT_STRONG))
            .wrapping(Wrapping::WordOrGlyph),
        input_block(l, &card.input),
    ]
    .spacing(GAP);
    if card.cut {
        body = body.push(
            l.text(FULL_INPUT)
                .size(l.meta())
                .color(color(theme::TEXT_MUTED))
                .wrapping(Wrapping::WordOrGlyph),
        );
    }
    if !card.description.trim().is_empty() {
        body = body.push(
            l.text(card.description.clone())
                .size(l.meta())
                .color(color(theme::TEXT_MUTED))
                .wrapping(Wrapping::WordOrGlyph),
        );
    }
    for d in &card.details {
        body = body.push(
            l.text(d.text.clone())
                .size(l.meta())
                .color(color(d.tone.colour()))
                .wrapping(Wrapping::WordOrGlyph),
        );
    }
    let buttons = row![
        kit::button::primary(l, PERMIT_ALLOW, press(true)),
        kit::button::secondary(l, PERMIT_DENY, press(false)),
    ]
    .spacing(GAP)
    .align_y(Vertical::Center)
    .wrap();
    Some(
        container(body.push(buttons))
            .id(APPROVAL_ID)
            .padding(kit::card::PAD)
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(color(l.raised()).into()),
                border: Border {
                    color: color(edge),
                    width: 1.0,
                    radius: l.radius_popover().into(),
                },
                ..Default::default()
            })
            .into(),
    )
}

pub(super) fn gate_notice<'a>(l: Look, text: &str) -> Element<'a, Msg> {
    let close = kit::button::with_tip(
        l,
        kit::button::icon_button_small(l, Ui::X, Some(Msg::GateNoticeClose)),
        NOTICE_CLOSE.to_owned(),
        Position::Bottom,
    );
    row![
        l.text(text.to_owned())
            .size(l.meta())
            .color(color(theme::ERROR))
            .wrapping(Wrapping::WordOrGlyph)
            .width(Length::Fill),
        close,
    ]
    .spacing(GAP)
    .align_y(Vertical::Center)
    .padding([4.0, theme::MAX_PAD])
    .into()
}

pub(super) fn refused_notice<'a>(l: Look, r: &crate::views::session::Refused) -> Element<'a, Msg> {
    use crate::views::session::RefusedAct as A;
    let act = |label: &str, a: A| {
        let kind = kit::button::Kind::Secondary;
        kit::button::text_button(l, kind, label, Some(Msg::Refused(a)))
    };
    let close = kit::button::icon_button_small(l, Ui::X, Some(Msg::Refused(A::Dismiss)));
    row![
        l.text(refused_words(r.lines))
            .size(l.meta())
            .color(color(theme::MODIFIED))
            .wrapping(Wrapping::WordOrGlyph)
            .width(Length::Fill),
        act(PASTE_FIRST, A::FirstLine),
        act(PASTE_RUN, A::Run),
        act(PASTE_COPY, A::Copy),
        close,
    ]
    .spacing(GAP)
    .align_y(Vertical::Center)
    .padding([4.0, theme::MAX_PAD])
    .into()
}

pub(crate) fn refused_words(lines: usize) -> String {
    format!("This shell does not take a safe paste: {lines} lines would run.")
}

pub(crate) fn env_lines(ask: &EnvAsk) -> (String, String) {
    let place = match &ask.branch {
        Some(b) => format!("on {b}"),
        None => "on a detached checkout".to_owned(),
    };
    let title = format!("Session variables not allowed {place}");
    let vars = ask
        .vars
        .iter()
        .map(|v| {
            let kind = match v.kind {
                mono_core::settings::EnvKind::Masked => "masked",
                mono_core::settings::EnvKind::Public => "public",
            };
            format!("{} ({kind}, {})", v.name, v.branches.describe())
        })
        .collect::<Vec<_>>()
        .join(" · ");
    (title, vars)
}

pub(super) fn env_card<'a>(l: Look, id: TabId, seq: u64, ask: &EnvAsk) -> Element<'a, Msg> {
    let (title, vars) = env_lines(ask);
    let answer = |a: Answer| Some(Msg::EnvAnswer(id, seq, a));
    let mut buttons = row![kit::button::secondary(l, ALLOW, answer(Answer::Allow))]
        .spacing(GAP)
        .align_y(Vertical::Center);
    if ask.branch.is_some() {
        buttons = buttons.push(kit::button::secondary(l, ALWAYS, answer(Answer::Always)));
    }
    buttons = buttons.push(kit::button::secondary(l, SKIP, answer(Answer::Skip)));
    let body = column![
        l.text(title)
            .color(color(theme::TEXT_STRONG))
            .wrapping(Wrapping::WordOrGlyph),
        l.text(vars)
            .size(l.meta())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::WordOrGlyph),
        buttons,
    ]
    .spacing(GAP);
    container(body)
        .padding(kit::card::PAD)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(color(l.raised()).into()),
            border: Border {
                color: color(theme::WAITING),
                width: 1.0,
                radius: l.radius_popover().into(),
            },
            ..Default::default()
        })
        .into()
}

fn input_block<'a>(l: Look, input: &str) -> Element<'a, Msg> {
    let text = l
        .text(input.to_owned())
        .font(theme::mono_font())
        .size(l.mono)
        .color(color(theme::TEXT))
        .wrapping(Wrapping::WordOrGlyph);
    let scroll = crate::kit::scroll::thin(container(text).padding(l.mono / 4.0))
        .height(Length::Shrink)
        .width(Length::Fill);
    container(scroll)
        .max_height(l.row_h() * CARD_ROWS)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(color(l.bg()).into()),
            ..Default::default()
        })
        .into()
}

pub(super) fn question_card<'a>(
    l: Look,
    id: TabId,
    a: &'a AgentTab,
    c: &ApprovalCard,
    asked: &'a crate::views::session::model::QuestionAsk,
) -> Option<Element<'a, Msg>> {
    let at = asked.given.len();
    let q = asked.questions.get(at)?;
    let (run, rq) = (c.run, c.request_id.clone());
    let answer_with = {
        let rq = rq.clone();
        move |answer: String| Msg::Answer(id, run, rq.clone(), answer)
    };
    let send = transcript::draw::answer_of(&a.picks, &a.typed).map(&answer_with);
    let on = transcript::draw::Answers {
        pick: Box::new(answer_with),
        toggle: Box::new(move |label| Msg::Pick(id, label)),
        text: Box::new(move |t| Msg::Typed(id, t)),
        send,
        deny: Msg::Permit(id, run, rq, false),
    };
    let edge = ask_tone(c);
    Some(transcript::draw::question(
        l,
        q,
        (at + 1, asked.questions.len()),
        (&a.picks, &a.typed),
        on,
        edge,
    ))
}

pub(super) fn notice<'a>(l: Look, why: &str) -> Element<'a, Msg> {
    row![
        ui::bare(Ui::Warning, l.icon_sm()).color(color(theme::ERROR)),
        l.text(why.to_owned())
            .size(l.meta())
            .color(color(theme::ERROR))
            .wrapping(Wrapping::WordOrGlyph),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .padding([4.0, theme::MAX_PAD])
    .into()
}

pub(super) fn refusal<'a>(l: Look, why: &str) -> Element<'a, Msg> {
    row![
        ui::bare(Ui::Warning, l.icon_sm()).color(color(theme::WARNING)),
        l.text(format!("{why} · fix it in {REFUSED_FIX}"))
            .size(l.meta())
            .color(color(theme::WARNING))
            .wrapping(Wrapping::WordOrGlyph),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .padding([4.0, theme::MAX_PAD])
    .into()
}

pub(super) fn lost_line<'a>(l: Look, line: &str) -> Element<'a, Msg> {
    let text = l
        .text(format!("{LOST_MARK} {line}"))
        .font(theme::mono_font())
        .size(transcript::prose::work_size(l))
        .color(color(theme::FAILED))
        .wrapping(Wrapping::WordOrGlyph);
    container(text)
        .padding(iced::Padding {
            top: TX_TOP * transcript::scale(l),
            right: theme::MAX_PAD,
            bottom: 0.0,
            left: theme::MAX_PAD,
        })
        .into()
}

pub(crate) const NOTICE_CLOSE: &str = "Dismiss";

pub(crate) const PASTE_FIRST: &str = "Paste first line";

pub(crate) const PASTE_RUN: &str = "Paste and run";

pub(crate) const PASTE_COPY: &str = "Copy";

const CARD_ROWS: f32 = 5.0;

pub(crate) const REFUSED_FIX: &str = "Settings → Agents";

pub(crate) const LOST_MARK: &str = "✗";

pub(crate) const GUARD_TITLE: &str = "This message looks like it holds a secret";

pub(crate) const GUARD_STORE: &str = "Store in vault and send as $COMPOSER_SECRET_n";

pub(crate) const GUARD_MASKED: &str = "Send masked";

pub(crate) const GUARD_CANCEL: &str = "Cancel";

pub(crate) const IMAGE_TITLE: &str = "An image is sent as it is";

pub(crate) const IMAGE_WHY: &str =
    "Masking reads text. A token, a password or a name on this picture goes to the model whole.";

pub(crate) const IMAGE_SEND: &str = "Send the image";

pub(crate) const IMAGE_DROP: &str = "Remove the image";

pub(super) const THUMB_SIDE: f32 = 48.0;

impl SessionView {
    pub(super) fn guard_card(&self, l: Look, id: TabId) -> Option<Element<'_, Msg>> {
        let (text, found, storing) = match self.guards.get(id)? {
            Guard::Asking { text, found } => (text, found, false),
            Guard::Storing { text, found } => (text, found, true),
            Guard::Scanning(_) => return None,
        };
        let mut rules: Vec<&str> = Vec::new();
        for f in found {
            if !rules.contains(&f.rule.as_str()) {
                rules.push(f.rule.as_str());
            }
        }
        let preview = guard::preview(text, found);
        let vault = crate::wiring::current().gate.is_some() && !storing;
        let store = kit::button::primary(l, GUARD_STORE, vault.then_some(Msg::GuardStore(id)));
        let mut buttons = row![
            store,
            kit::button::secondary(l, GUARD_MASKED, (!storing).then_some(Msg::GuardMasked(id))),
            kit::button::ghost(l, GUARD_CANCEL, Some(Msg::GuardCancel(id))),
        ]
        .spacing(GAP)
        .align_y(Vertical::Center);
        if storing {
            buttons = buttons.push(
                l.text("Storing…")
                    .size(l.meta())
                    .color(color(theme::TEXT_MUTED)),
            );
        }
        let mut body = column![
            l.text(GUARD_TITLE)
                .color(color(theme::TEXT_STRONG))
                .wrapping(Wrapping::WordOrGlyph),
            l.text(format!("{} · {}", rules.join(", "), preview))
                .size(l.meta())
                .color(color(theme::TEXT_MUTED))
                .wrapping(Wrapping::WordOrGlyph),
        ]
        .spacing(GAP);
        if let Some(why) = self.guards.failure(id) {
            body = body.push(
                l.text(why.to_owned())
                    .size(l.meta())
                    .color(color(theme::ERROR))
                    .wrapping(Wrapping::WordOrGlyph),
            );
        }
        let card = container(body.push(buttons))
            .padding(kit::card::PAD)
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(color(l.raised()).into()),
                border: Border {
                    color: color(theme::WAITING),
                    width: 1.0,
                    radius: l.radius_popover().into(),
                },
                ..Default::default()
            });
        Some(card.into())
    }

    pub(super) fn image_card(&self, l: Look, id: TabId) -> Option<Element<'_, Msg>> {
        if !self.asking_image(id) {
            return None;
        }
        let what = shots_label(self.shots_of(id))?;
        let body = column![
            l.text(IMAGE_TITLE)
                .color(color(theme::TEXT_STRONG))
                .wrapping(Wrapping::WordOrGlyph),
            l.text(format!("{IMAGE_WHY} · {what}"))
                .size(l.meta())
                .color(color(theme::TEXT_MUTED))
                .wrapping(Wrapping::WordOrGlyph),
            row![
                kit::button::primary(l, IMAGE_SEND, Some(Msg::ShotSend(id))),
                kit::button::ghost(l, IMAGE_DROP, Some(Msg::Unpaste(id))),
            ]
            .spacing(GAP)
            .align_y(Vertical::Center),
        ]
        .spacing(GAP);
        let card = container(body)
            .padding(kit::card::PAD)
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(color(l.raised()).into()),
                border: Border {
                    color: color(theme::WAITING),
                    width: 1.0,
                    radius: l.radius_popover().into(),
                },
                ..Default::default()
            });
        Some(card.into())
    }
}
