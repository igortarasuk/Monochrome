use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row, space};
use iced::{Element, Length};
use std::collections::BTreeMap;

use mono_core::store::shares::RemoteSession;
use mono_sync::control::RemotePlace;

use crate::icons::ui::{self, Ui};
use crate::kit;
use crate::kit::avatar::{self, Face};
use crate::theme::{self, Look, color};

pub(crate) const HEAD: &str = "On other devices";
pub(crate) const CONTINUE: &str = "Continue here";
pub(crate) const CARRY: &str = "cache may not carry over to another device";
pub(crate) const ELSEWHERE: &str =
    "continued into another project; open it from that project's sessions";

pub(crate) fn device_of(r: &RemoteSession) -> String {
    let origin = r.origin.as_deref().unwrap_or("another device");
    origin
        .rsplit_once(" · ")
        .map_or(origin, |(_, d)| d)
        .to_owned()
}

pub(crate) fn live(r: &RemoteSession) -> bool {
    r.state == "live"
}

pub(crate) fn title(r: &RemoteSession, place: Option<&RemotePlace>) -> String {
    place
        .and_then(|p| p.title.clone())
        .unwrap_or_else(|| format!("session {}", r.session.chars().take(8).collect::<String>()))
}

pub(crate) fn meta(r: &RemoteSession, place: Option<&RemotePlace>) -> String {
    let at = crate::views::settings::sync::hhmm(&r.at);
    let mut out = if live(r) {
        format!("{} · live", device_of(r))
    } else {
        format!("{} · {} {at}", device_of(r), r.state)
    };
    if let Some(b) = place.and_then(|p| p.branch.as_deref()) {
        out.push_str(" · ");
        out.push_str(b);
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Placed {
    #[default]
    Unread,
    Here {
        places: BTreeMap<String, RemotePlace>,
        mine: Vec<String>,
    },
    Shut(String),
}

pub(crate) struct Shown<'a> {
    pub(crate) rows: Vec<(&'a RemoteSession, Option<&'a RemotePlace>)>,
    pub(crate) note: Option<&'a str>,
}

pub(crate) fn shown<'a>(remote: &'a [RemoteSession], placed: &'a Placed) -> Shown<'a> {
    match placed {
        Placed::Here { places, mine } => Shown {
            rows: remote
                .iter()
                .filter_map(|r| {
                    let p = places.get(&r.session)?;
                    let here = p.project.as_ref().is_some_and(|x| mine.contains(x));
                    here.then_some((r, Some(p)))
                })
                .collect(),
            note: None,
        },
        Placed::Shut(why) => Shown {
            rows: remote.iter().map(|r| (r, None)).collect(),
            note: Some(why.as_str()),
        },
        Placed::Unread => Shown {
            rows: remote.iter().map(|r| (r, None)).collect(),
            note: None,
        },
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Pick(String),
    Continue(String),
}

#[derive(Debug, Default)]
pub(crate) struct Picks {
    pub(crate) pick: Option<String>,
    pub(crate) refused: BTreeMap<String, String>,
    pub(crate) busy: Option<String>,
}

pub(crate) const RESTORING: &str = "restoring…";

pub(crate) fn off_reason(r: &RemoteSession, p: &Picks) -> Option<String> {
    if live(r) {
        return Some(format!("live on {}", device_of(r)));
    }
    if p.busy.as_deref() == Some(r.session.as_str()) {
        return Some(RESTORING.to_owned());
    }
    p.refused.get(&r.session).cloned()
}

pub(crate) fn shows_button(r: &RemoteSession, p: &Picks) -> bool {
    live(r) || p.pick.as_deref() == Some(r.session.as_str())
}

pub(crate) fn shows_carry(r: &RemoteSession, p: &Picks) -> bool {
    !live(r) && p.pick.as_deref() == Some(r.session.as_str())
}

const PAD_Y: f32 = 4.0;
const GAP: f32 = 4.0;

fn line(l: Look) -> f32 {
    l.mini()
}

fn first_h(l: Look) -> f32 {
    line(l).max(avatar::side(l))
}

pub(crate) fn head_h(l: Look) -> f32 {
    line(l) + 2.0 * PAD_Y
}

pub(crate) fn row_h(l: Look, r: &RemoteSession, p: &Picks) -> f32 {
    let action = if shows_button(r, p) {
        GAP + l.mini()
    } else {
        0.0
    };
    let carry = if shows_carry(r, p) {
        GAP + line(l)
    } else {
        0.0
    };
    2.0 * PAD_Y + first_h(l) + GAP + line(l) + action + carry
}

pub(crate) fn height(l: Look, s: &Shown<'_>, p: &Picks) -> f32 {
    let note = if s.note.is_some() { line(l) } else { 0.0 };
    head_h(l) + note + s.rows.iter().map(|(r, _)| row_h(l, r, p)).sum::<f32>()
}

fn fixed<'a, M: 'a>(content: impl Into<Element<'a, M>>, h: f32) -> Element<'a, M> {
    container(content)
        .height(h)
        .width(Length::Fill)
        .clip(true)
        .align_y(Vertical::Center)
        .into()
}

fn faint<'a, M: 'a>(l: Look, t: String, tone: u32) -> Element<'a, M> {
    l.text(t)
        .size(l.meta())
        .color(color(tone))
        .wrapping(Wrapping::None)
        .into()
}

fn one<'a, M: Clone + 'a>(
    l: Look,
    (r, place): (&RemoteSession, Option<&RemotePlace>),
    (p, face): (&Picks, Face),
    on: &dyn Fn(Act) -> M,
) -> Element<'a, M> {
    let tone = if live(r) {
        theme::TEXT_MUTED
    } else {
        theme::TEXT_FAINT
    };
    let first = row![
        avatar::view(l, face, avatar::State::Ended),
        l.text(title(r, place))
            .color(color(theme::TEXT))
            .wrapping(Wrapping::None),
        space().width(Length::Fill),
        l.text(r.state.clone())
            .size(l.meta())
            .color(color(tone))
            .wrapping(Wrapping::None),
    ]
    .spacing(GAP + 2.0)
    .align_y(Vertical::Center);
    let second = row![
        ui::bare(Ui::Laptop, l.icon_sm()).color(color(theme::TEXT_MUTED)),
        faint(l, meta(r, place), theme::TEXT_MUTED),
    ]
    .spacing(4)
    .align_y(Vertical::Center);
    let mut col = column![fixed(first, first_h(l)), fixed(second, line(l))].spacing(GAP);
    if shows_button(r, p) {
        let why = off_reason(r, p);
        let press = why.is_none().then(|| on(Act::Continue(r.session.clone())));
        let action = row![kit::button::mini(
            l,
            kit::button::Kind::Primary,
            CONTINUE,
            press
        )]
        .push(why.map(|w| faint(l, w, theme::TEXT_MUTED)))
        .spacing(6)
        .align_y(Vertical::Center);
        col = col.push(fixed(action, l.mini()));
    }
    if shows_carry(r, p) {
        let carry = row![
            ui::bare(Ui::Clock, l.icon_sm()).color(color(theme::TEXT_MUTED)),
            faint(l, CARRY.to_owned(), theme::TEXT_MUTED),
        ]
        .spacing(4)
        .align_y(Vertical::Center);
        col = col.push(fixed(carry, line(l)));
    }
    let on_row = p.pick.as_deref() == Some(r.session.as_str());
    let face = container(col)
        .padding([PAD_Y, kit::row::PAD])
        .width(Length::Fill)
        .height(row_h(l, r, p))
        .style(move |_| container::Style {
            background: on_row.then(|| color(l.selected()).into()),
            border: iced::Border {
                radius: l.radius_row().into(),
                ..iced::Border::default()
            },
            ..container::Style::default()
        });
    iced::widget::mouse_area(face)
        .on_press(on(Act::Pick(r.session.clone())))
        .into()
}

pub(crate) fn view<'a, M: Clone + 'a>(
    l: Look,
    s: &Shown<'_>,
    (p, face): (&Picks, Face),
    on: impl Fn(Act) -> M,
) -> Option<Element<'a, M>> {
    if s.rows.is_empty() {
        return None;
    }
    let head = container(kit::section::label_text(l, HEAD.to_owned()))
        .padding([0.0, kit::row::PAD])
        .height(head_h(l))
        .align_y(Vertical::Center);
    let mut col = column![head];
    if let Some(why) = s.note {
        let note =
            container(faint(l, why.to_owned(), theme::TEXT_MUTED)).padding([0.0, kit::row::PAD]);
        col = col.push(fixed(note, line(l)));
    }
    for row in &s.rows {
        col = col.push(one(l, *row, (p, face), &on));
    }
    Some(col.height(height(l, s, p)).into())
}

#[cfg(test)]
mod tests;
