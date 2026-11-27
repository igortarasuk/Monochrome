use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, row, space, text_input};
use iced::{Border, Element, Length};
use mono_core::editor::find;
use mono_core::editor::{EditorModel, External};

use super::Msg;
use super::model::{self, Bar, BarAct, BarKind, Choice, ExternalAct, LintCounts};
use crate::icons::ui::{self, Ui};
use crate::icons::{self, Icon};
use crate::kit::status;
use crate::theme::{self, Look, color};
use crate::widgets::menu::{self, Item, Nav, Placement, Trigger};

pub(crate) fn crumbs(project: &str, rel: &str) -> Vec<String> {
    std::iter::once(project)
        .chain(rel.split('/').filter(|s| !s.is_empty()))
        .map(str::to_owned)
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Part {
    pub(crate) text: String,
    pub(crate) symbol: Option<usize>,
    pub(crate) file: bool,
    pub(crate) faint: bool,
}

pub(crate) fn parts(crumbs: Vec<String>, symbols: Vec<String>, stale: bool) -> Vec<Part> {
    let n = crumbs.len();
    let path = crumbs.into_iter().enumerate().map(|(i, text)| Part {
        text,
        symbol: None,
        file: i + 1 == n,
        faint: false,
    });
    let syms = symbols.into_iter().enumerate().map(|(i, text)| Part {
        text,
        symbol: Some(i),
        file: false,
        faint: stale,
    });
    path.chain(syms).collect()
}

pub(crate) fn fit(
    parts: &[Part],
    room: f32,
    sep: f32,
    width: &dyn Fn(&Part) -> f32,
) -> (bool, Vec<Part>) {
    let total = |p: &[Part], lead: bool| {
        let gaps = p.len().saturating_sub(1) + usize::from(lead);
        #[allow(clippy::cast_precision_loss, reason = "a few parts")]
        let gaps = gaps as f32 * sep;
        let ell = if lead { width(&ellipsis()) } else { 0.0 };
        p.iter().map(width).sum::<f32>() + gaps + ell
    };
    if total(parts, false) <= room {
        return (false, parts.to_vec());
    }
    for skip in 1..parts.len() {
        if total(&parts[skip..], true) <= room {
            return (true, parts[skip..].to_vec());
        }
    }
    let Some(mut last) = parts.last().cloned() else {
        return (false, Vec::new());
    };
    let name = last.text.clone();
    let mut keep = name.chars().count();
    while keep > 4 && total(std::slice::from_ref(&last), true) > room {
        keep -= 1;
        last.text = crate::layout::elide_start(&name, keep);
    }
    (true, vec![last])
}

fn ellipsis() -> Part {
    Part {
        text: "…".into(),
        symbol: None,
        file: false,
        faint: false,
    }
}

pub(crate) fn crumbs_id() -> iced::widget::Id {
    iced::widget::Id::new("breadcrumb")
}

pub(crate) fn ui_width(text: &str, size: f32) -> f32 {
    width_in(text, size, theme::ui_font())
}

pub(crate) fn mono_width(text: &str, size: f32) -> f32 {
    width_in(text, size, theme::mono_font())
}

pub(crate) fn width_in(text: &str, size: f32, font: iced::Font) -> f32 {
    use iced::advanced::text::{self as adv, Paragraph as _};
    type Paragraph = <iced::Renderer as adv::Renderer>::Paragraph;
    Paragraph::with_text(adv::Text {
        content: text,
        bounds: iced::Size::INFINITE,
        size: iced::Pixels(size),
        line_height: adv::LineHeight::default(),
        font,
        align_x: adv::Alignment::Left,
        align_y: iced::alignment::Vertical::Top,
        shaping: adv::Shaping::Advanced,
        wrapping: adv::Wrapping::None,
    })
    .min_width()
}

pub(crate) type Owner = (u32, String);

pub(crate) fn breadcrumb<'a>(
    l: Look,
    parts: Vec<Part>,
    icon: Icon,
    tail: Option<String>,
    owner: Option<Owner>,
) -> Element<'a, Msg> {
    let size = l.meta();
    let gap = theme::MAX_PAD / 2.0;
    let sep = ui::size(Look { ui: size, ..l }).min(size) + 2.0 * gap;
    let icon_w = ui::size(Look { ui: size, ..l }) + gap;
    let pad = l.meta();
    let line = iced::widget::responsive(move |area| {
        let width_of = |p: &Part| {
            let text = if p.symbol.is_some() {
                mono_width(&p.text, size)
            } else {
                ui_width(&p.text, size)
            };
            text + if p.file { icon_w } else { 0.0 }
        };
        let mut room = area.width - 2.0 * pad;
        let tail = tail
            .clone()
            .filter(|t| room - ui_width(t, size) - theme::MAX_PAD >= 200.0);
        if let Some(t) = &tail {
            room -= ui_width(t, size) + theme::MAX_PAD;
        }
        let (cut, shown) = fit(&parts, room, sep, &width_of);
        let last = shown.len().saturating_sub(1);
        let mut r = row![]
            .spacing(gap)
            .align_y(iced::alignment::Vertical::Center);
        if cut {
            r = r.push(
                l.text("…")
                    .size(size)
                    .color(color(theme::TEXT_MUTED))
                    .wrapping(Wrapping::None),
            );
        }
        for (i, p) in shown.into_iter().enumerate() {
            if i > 0 || cut {
                r = r.push(ui::view(Ui::CaretRight, size).color(color(theme::TEXT_FAINT)));
            }
            if p.file {
                r = r.push(icons::view(l, icon, size, false));
            }
            let tone = match (p.faint, i == last) {
                (true, _) => theme::TEXT_FAINT,
                (false, true) => theme::TEXT,
                (false, false) => theme::TEXT_MUTED,
            };
            let mut t = l.text(p.text).size(size).color(color(tone));
            if p.symbol.is_some() {
                t = t.font(theme::mono_font());
            }
            let t = t.wrapping(Wrapping::None);
            r = match (p.symbol, &owner) {
                (Some(part), Some((group, rel))) => {
                    let (group, rel) = (*group, rel.clone());
                    r.push(Trigger::on_left(t, move |at| {
                        model::Msg::SymbolMenu {
                            group,
                            rel: rel.clone(),
                            part,
                            at,
                        }
                        .into()
                    }))
                }
                _ => r.push(t),
            };
        }
        let mut line = row![container(r).width(Length::Fill).clip(true)]
            .spacing(theme::MAX_PAD)
            .align_y(iced::alignment::Vertical::Center);
        if let Some(t) = tail {
            line = line.push(
                l.text(t)
                    .size(size)
                    .color(color(theme::TEXT_MUTED))
                    .wrapping(Wrapping::None),
            );
        }
        line.into()
    });
    container(line)
        .id(crumbs_id())
        .padding([0.0, pad])
        .height(l.row_h())
        .width(Length::Fill)
        .center_y(l.row_h())
        .into()
}

pub(crate) fn field_id(group: u32, kind: BarKind) -> iced::widget::Id {
    let what = match kind {
        BarKind::Find => "find",
        BarKind::Replace => "replace",
        BarKind::GoTo => "goto",
    };
    iced::widget::Id::from(format!("bar-{what}-{group}"))
}

fn small<'a>(l: Look, label: &str, on: bool, press: Msg) -> Element<'a, Msg> {
    let c = if on { theme::ACCENT } else { theme::TEXT_MUTED };
    button(l.text(label.to_owned()).size(l.mono).color(color(c)))
        .padding([1, 6])
        .style(button::text)
        .on_press(press)
        .into()
}

fn field<'a>(
    l: Look,
    id: iced::widget::Id,
    hint: &str,
    value: &str,
    on_input: impl Fn(String) -> Msg + 'a,
    on_submit: Msg,
) -> Element<'a, Msg> {
    text_input(hint, value)
        .id(id)
        .size(l.mono)
        .padding([2, 6])
        .width(Length::FillPortion(3))
        .on_input(on_input)
        .on_submit(on_submit)
        .into()
}

pub(crate) fn bar<'a>(
    l: Look,
    group: u32,
    rel: &str,
    bar: &'a Bar,
    doc: &EditorModel,
) -> Element<'a, Msg> {
    let act = move |a: BarAct| -> Msg { model::Msg::Bar { group, act: a }.into() };
    let close = small(l, "×", false, act(BarAct::Close));
    if bar.kind == BarKind::GoTo {
        let mut r = row![
            l.text("Go to").size(l.mono).color(color(theme::TEXT_MUTED)),
            field(
                l,
                field_id(group, BarKind::GoTo),
                "line or line:column",
                &bar.line,
                move |t| act(BarAct::Line(t)),
                act(BarAct::GoTo),
            ),
        ]
        .spacing(6)
        .align_y(iced::alignment::Vertical::Center);
        if let Some(e) = &bar.error {
            r = r.push(l.text(e.clone()).size(l.mono).color(color(theme::ERROR)));
        }
        return boxed(l, r.push(space::horizontal()).push(close).into());
    }
    let count = match bar.drawn(rel) {
        _ if bar.query.text.is_empty() => String::new(),
        Some(f) => {
            let live = bar.live(rel, doc.version()).is_some();
            let sel = doc.doc().selection().range();
            let current = live.then(|| find::current(&f.matches, &sel)).flatten();
            find::count_text(current, f.matches.len())
        }
        None => "…".into(),
    };
    let find_row = row![
        field(
            l,
            field_id(group, BarKind::Find),
            "Find",
            &bar.query.text,
            move |t| act(BarAct::Query(t)),
            act(BarAct::Submit),
        ),
        small(l, "Aa", bar.query.case, act(BarAct::Case(!bar.query.case))),
        small(l, "W", bar.query.word, act(BarAct::Word(!bar.query.word))),
        l.text(count)
            .size(l.mono)
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::None)
            .width(Length::FillPortion(1)),
        small(l, "↑", false, act(BarAct::Step { back: true })),
        small(l, "↓", false, act(BarAct::Step { back: false })),
        close,
    ]
    .spacing(4)
    .align_y(iced::alignment::Vertical::Center);
    if bar.kind != BarKind::Replace {
        return boxed(l, find_row.into());
    }
    let replace_row = row![
        field(
            l,
            field_id(group, BarKind::Replace),
            "Replace with",
            &bar.replacement,
            move |t| act(BarAct::Replacement(t)),
            act(BarAct::ReplaceOne),
        ),
        small(l, "Replace", false, act(BarAct::ReplaceOne)),
        small(l, "Replace all", false, act(BarAct::ReplaceAll)),
        space().width(Length::FillPortion(1)),
    ]
    .spacing(4)
    .align_y(iced::alignment::Vertical::Center);
    boxed(l, column![find_row, replace_row].spacing(4).into())
}

fn boxed(l: Look, content: Element<'_, Msg>) -> Element<'_, Msg> {
    container(content)
        .padding([2, 6])
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(color(l.surface()).into()),
            border: Border {
                color: color(l.border()),
                width: 1.0,
                radius: 0.0.into(),
            },
            ..Default::default()
        })
        .into()
}

pub(crate) fn external_bar<'a>(l: Look, rel: &str, state: External) -> Option<Element<'a, Msg>> {
    let act = |a| -> Msg {
        model::Msg::External {
            rel: rel.to_owned(),
            act: a,
        }
        .into()
    };
    let (title, buttons) = match state {
        External::None => return None,
        External::Changed => (
            "Changed on disk",
            [
                ("Reload", ExternalAct::Reload),
                ("Keep mine", ExternalAct::Keep),
            ],
        ),
        External::Deleted => (
            "Deleted on disk",
            [("Close", ExternalAct::Close), ("Keep", ExternalAct::Keep)],
        ),
    };
    let mut r = row![
        l.text(title).size(l.mono).color(color(theme::ERROR)),
        space::horizontal()
    ]
    .spacing(6)
    .align_y(iced::alignment::Vertical::Center);
    for (label, a) in buttons {
        r = r.push(small(l, label, true, act(a)));
    }
    Some(boxed(l, r.into()))
}

pub(crate) fn ask<'a, M: Clone + 'a>(
    l: Look,
    files: &[String],
    saving: bool,
    answer: impl Fn(model::Answer) -> M,
) -> Element<'a, M> {
    let title = match files {
        [one] => format!("Save changes to {}?", one.rsplit('/').next().unwrap_or(one)),
        _ => format!("Save changes to {} files?", files.len()),
    };
    let mut col = column![l.text(title).color(color(theme::TEXT_STRONG))].spacing(6);
    if files.len() > 1 {
        for f in files.iter().take(12) {
            col = col.push(
                l.text(f.clone())
                    .size(l.mono)
                    .color(color(theme::TEXT_MUTED)),
            );
        }
        if files.len() > 12 {
            col = col.push(
                l.text(format!("and {} more", files.len() - 12))
                    .size(l.mono)
                    .color(color(theme::TEXT_MUTED)),
            );
        }
    }
    col = col.push(
        l.text("Your edits are lost unless you save them.")
            .size(l.mono)
            .color(color(theme::TEXT_MUTED)),
    );
    let answers: Element<'a, M> = if saving {
        l.text("saving…").color(color(theme::TEXT_MUTED)).into()
    } else {
        row![
            button(l.text("Save")).on_press(answer(model::Answer::Save)),
            button(l.text("Don't save"))
                .style(button::secondary)
                .on_press(answer(model::Answer::Discard)),
            button(l.text("Cancel"))
                .style(button::text)
                .on_press(answer(model::Answer::Cancel)),
        ]
        .spacing(6)
        .into()
    };
    let card = container(col.push(answers))
        .padding(12)
        .max_width(480)
        .style(move |_| crate::kit::popover::card_style(l));
    container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .center(Length::Fill)
        .into()
}

pub(crate) fn segments<'a>(l: Look, doc: &EditorModel) -> Vec<Element<'a, Msg>> {
    model::segments(doc)
        .into_iter()
        .map(|(seg, label)| {
            status::pressable(
                l,
                vec![status::Part::muted(None, label)],
                Some(model::Msg::Segment(seg).into()),
            )
        })
        .collect()
}

pub(crate) fn loading_item<'a>(l: Look, doc: &EditorModel) -> Option<Element<'a, Msg>> {
    let p = doc.loading()?;
    Some(status::pressable(
        l,
        vec![status::Part::muted(None, model::loading_text(p))],
        None,
    ))
}

pub(crate) fn lint_item<'a>(l: Look, counts: LintCounts) -> Option<Element<'a, Msg>> {
    let parts = lint_parts(counts);
    if parts.is_empty() {
        return None;
    }
    Some(status::pressable(l, parts, Some(Msg::ShowProblems)))
}

fn lint_parts(counts: LintCounts) -> Vec<status::Part> {
    [
        (counts.errors, Ui::XCircle, theme::ERROR),
        (counts.warnings, Ui::Warning, theme::MODIFIED),
    ]
    .into_iter()
    .filter(|(n, ..)| *n > 0)
    .map(|(n, glyph, tone)| status::Part::muted(Some(glyph), n.to_string()).icon_in(tone))
    .collect()
}

pub(crate) fn menu<'a>(
    l: Look,
    items: Vec<Item<Choice, ()>>,
    nav: Nav,
    at: Option<iced::Point>,
) -> Element<'a, Msg> {
    let place = at.map_or(
        Placement::BottomRight {
            right: theme::MAX_PAD,
            bottom: l.status() + 2.0,
        },
        Placement::At,
    );
    menu::view_plain(l, items, nav, place).map(|m| match m {
        menu::Msg::Act(choice) => model::Msg::Pick(choice).into(),
        menu::Msg::Hover(path) | menu::Msg::Open(path) => model::Msg::MenuHover(path).into(),
        menu::Msg::Dismiss => model::Msg::Escape.into(),
    })
}

#[cfg(test)]
mod tests;
