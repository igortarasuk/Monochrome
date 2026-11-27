use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, row, space};
use iced::{Border, Element, Length};

use super::Msg;
use crate::icons::ui::{self, Ui};
use crate::kit;
use crate::kit::avatar::{Face, State};
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::ui_width;

pub(crate) const SETTINGS_LINE: &str = "Profiles: Settings → Agents";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Load {
    pub(crate) name: String,
    pub(crate) live: usize,
    pub(crate) waiting: usize,
    pub(crate) question: usize,
    pub(crate) face: Option<(Face, State)>,
}

pub(crate) type Live = (Option<String>, State, Face);

impl Load {
    pub(crate) fn word(&self) -> Option<(String, u32)> {
        if self.question > 0 {
            Some((format!("{} question", self.question), theme::QUESTION))
        } else if self.waiting > 0 {
            Some((format!("{} needs approval", self.waiting), theme::WAITING))
        } else if self.live > 0 {
            Some((format!("{} live", self.live), theme::TEXT_MUTED))
        } else {
            None
        }
    }

    fn urgency(&self) -> (usize, usize, usize) {
        (self.question, self.waiting, self.live)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Bar {
    pub(crate) window: String,
    pub(crate) loads: Vec<Load>,
    pub(crate) open: bool,
}

fn rank(s: State) -> u8 {
    match s {
        State::Question => 2,
        State::Waiting => 1,
        _ => 0,
    }
}

pub(crate) fn loads(names: &[String], live: &[Live]) -> Vec<Load> {
    names
        .iter()
        .map(|name| {
            let mine: Vec<(State, Face)> = live
                .iter()
                .filter(|(p, _, _)| crate::views::session::same_profile(p.as_deref(), name))
                .map(|(_, s, f)| (*s, *f))
                .collect();
            Load {
                name: name.clone(),
                live: mine.len(),
                waiting: mine.iter().filter(|(s, _)| *s == State::Waiting).count(),
                question: mine.iter().filter(|(s, _)| *s == State::Question).count(),
                face: mine
                    .iter()
                    .max_by_key(|(s, _)| rank(*s))
                    .map(|(s, f)| (*f, *s)),
            }
        })
        .collect()
}

impl Bar {
    pub(crate) fn other(&self) -> Option<&Load> {
        self.loads
            .iter()
            .filter(|p| p.name != self.window && p.live > 0)
            .max_by_key(|p| p.urgency())
    }
}

fn frame(l: Look) -> container::Style {
    container::Style {
        border: Border {
            color: color(l.border_strong()),
            width: 1.0,
            radius: l.radius_row().into(),
        },
        ..container::Style::default()
    }
}

fn line<'a>(l: Look, text: String, tone: u32) -> iced::widget::Text<'a> {
    l.text(text).color(color(tone)).wrapping(Wrapping::None)
}

const GAP: f32 = 6.0;
const CARD_PAD: f32 = 4.0;

fn inner(l: Look, width: f32) -> f32 {
    (width - 2.0 * (theme::MAX_PAD + 1.0) - 2.0 * l.icon_sm() - 3.0 * GAP).max(0.0)
}

pub(crate) fn menu_name(l: Look, load: &Load, width: f32) -> String {
    let word = load
        .word()
        .map_or(0.0, |(w, _)| ui_width(&w, l.meta()) + GAP);
    let room = inner(l, width) + l.icon_sm() + GAP - 2.0 * CARD_PAD - word;
    let ui = |t: &str| ui_width(t, l.ui);
    super::cut_name(&load.name, "", room, &ui)
}

pub(crate) fn view<'a>(l: Look, bar: &Bar) -> Element<'a, Msg> {
    let mut head = row![
        ui::bare(Ui::UserCircle, l.icon_sm()).color(color(theme::TEXT_MUTED)),
        line(l, bar.window.clone(), theme::TEXT_STRONG),
    ]
    .spacing(GAP)
    .align_y(Vertical::Center);
    let other: Element<'a, Msg> = match bar.other().and_then(|o| o.face) {
        Some((face, state)) => kit::avatar::view(l, face, state),
        None => space().into(),
    };
    head = head.push(
        container(other)
            .width(Length::Fill)
            .align_x(iced::alignment::Horizontal::Right)
            .clip(true),
    );
    let caret = if bar.open { Ui::CaretUp } else { Ui::CaretDown };
    head = head.push(ui::bare(caret, l.icon_sm()).color(color(theme::TEXT_MUTED)));
    let switch = button(
        container(head)
            .padding([0.0, theme::MAX_PAD])
            .center_y(l.ctrl()),
    )
    .padding(0)
    .width(Length::Fill)
    .style(move |_, _| button::Style {
        background: None,
        text_color: color(theme::TEXT),
        border: frame(l).border,
        ..button::Style::default()
    })
    .on_press(Msg::ProfileMenu);
    switch.into()
}

pub(crate) const MENU_GAP: f32 = 4.0;

pub(crate) fn menu<'a>(l: Look, bar: &Bar, width: f32) -> Element<'a, Msg> {
    let mut menu = column![].spacing(2);
    for p in &bar.loads {
        let on = p.name == bar.window;
        let mut r = row![
            ui::bare(Ui::UserCircle, l.icon_sm()).color(color(theme::TEXT_MUTED)),
            container(line(l, menu_name(l, p, width), theme::TEXT))
                .width(Length::Fill)
                .clip(true),
        ]
        .spacing(GAP)
        .align_y(Vertical::Center);
        if let Some((face, state)) = p.face.filter(|_| !on) {
            r = r.push(kit::avatar::view(l, face, state));
        }
        if let Some((word, tone)) = p.word() {
            r = r.push(line(l, word, tone).size(l.meta()));
        }
        let fill = on.then(|| color(l.selected()));
        menu = menu.push(
            button(
                container(r)
                    .padding([0.0, theme::MAX_PAD])
                    .center_y(l.ctrl()),
            )
            .padding(0)
            .width(Length::Fill)
            .style(move |_, status| {
                let hot = matches!(status, button::Status::Hovered);
                button::Style {
                    background: fill
                        .or_else(|| hot.then(|| color(l.raised())))
                        .map(Into::into),
                    text_color: color(theme::TEXT),
                    border: Border {
                        radius: l.radius_row().into(),
                        ..Border::default()
                    },
                    ..button::Style::default()
                }
            })
            .on_press(Msg::PickProfile(p.name.clone())),
        );
    }
    let settings = button(
        container(
            l.text(SETTINGS_LINE)
                .size(l.meta())
                .color(color(theme::TEXT_MUTED)),
        )
        .padding([4.0, theme::MAX_PAD]),
    )
    .padding(0)
    .style(button::text)
    .on_press(Msg::ProfileSettings);
    container(menu.push(settings))
        .padding(CARD_PAD)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(color(l.raised()).into()),
            shadow: theme::raised_shadow(),
            ..frame(l)
        })
        .into()
}

#[cfg(test)]
mod tests;
