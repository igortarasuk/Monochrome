use iced::alignment::Vertical;
use iced::font::{Style as FontStyle, Weight};
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{button, container, row, space};
use iced::{Border, Element, Length};

use super::{slanted, tone};

use crate::icons::ui::{self, Ui};
use crate::kit;
use crate::kit::avatar::Face;
use crate::theme::{self, Look, color};
use crate::views::repo::diff;
use crate::views::repo::diff_view;
use crate::views::session::Msg;
use crate::views::session::model::TabId;
use crate::views::session::transcript::{self, CardRow, CardState, Laid, Row, Seg, Tone};

pub(super) fn row_view<'a>(
    l: Look,
    id: TabId,
    laid: &'a Laid,
    ix: usize,
    (project, initials): (Face, Option<&'a str>),
) -> Element<'a, Msg> {
    let body = threaded(l, id, laid, ix);
    transcript::draw::row_in(l, laid, ix, body, |side| face(l, side, project, initials))
}

pub(super) fn face<'a>(
    l: Look,
    side: transcript::Side,
    project: Face,
    initials: Option<&str>,
) -> Element<'a, Msg> {
    match side {
        transcript::Side::Model => kit::avatar::view(l, project, kit::avatar::State::Idle),
        transcript::Side::Mine => match initials {
            Some(i) => initials_box(l, i),
            None => ui::bare(Ui::UserCircle, l.icon_sm())
                .color(color(theme::IDLE))
                .into(),
        },
        transcript::Side::Note(_) => space().into(),
    }
}

fn threaded(l: Look, id: TabId, laid: &Laid, ix: usize) -> Element<'_, Msg> {
    let body = row_body(l, id, laid, ix);
    let depth = laid.depth_of(ix);
    if depth == 0 {
        return body;
    }
    let slot = crate::views::session::select::span(l, transcript::NEST_COLS);
    let under_glyph = crate::views::session::select::span(l, transcript::SLOT_COLS) / 2.0;
    let mut r = row![].height(Length::Fill);
    for _ in 0..depth {
        r = r.push(
            container(kit::line::vline(l))
                .width(slot)
                .height(Length::Fill)
                .padding(iced::Padding::ZERO.left(under_glyph)),
        );
    }
    r.push(body).into()
}

fn command_acts<'a>(l: Look, id: TabId, entry: usize) -> Element<'a, Msg> {
    let act = |label: &str, tip: &str, msg: Msg| {
        kit::button::with_tip(
            l,
            kit::button::mini(l, kit::button::Kind::Secondary, label, Some(msg)),
            tip.to_owned(),
            iced::widget::tooltip::Position::Top,
        )
    };
    row![
        act(
            "Check",
            crate::views::session::model::CHECK_TIP,
            Msg::CheckCommand(id, entry)
        ),
        act(
            "Stop",
            crate::views::session::model::STOP_TIP,
            Msg::StopCommand(id, entry)
        ),
        space().width(6),
    ]
    .spacing(4)
    .align_y(Vertical::Center)
    .into()
}

fn card_view<'a>(l: Look, id: TabId, c: &CardRow) -> Element<'a, Msg> {
    let cw = crate::views::session::term_view::cell(l).0;
    let slot = crate::views::session::select::span(l, transcript::SLOT_COLS);
    let mono = |s: &str, tone: u32| {
        l.text(s.to_owned())
            .font(theme::mono_font())
            .size(l.mono)
            .color(color(tone))
            .wrapping(Wrapping::None)
    };
    let raised = l.raised();
    let chip = |s: &str| {
        container(mono(s, theme::TEXT_MUTED)).style(move |_| container::Style {
            background: Some(color(raised).into()),
            ..Default::default()
        })
    };
    let glyph = |g: Ui, tone: u32| {
        container(ui::bare(g, l.icon_sm()).color(color(tone)))
            .width(slot)
            .align_x(iced::alignment::Horizontal::Center)
    };
    let mut r = row![
        glyph(c.icon, theme::TEXT_MUTED),
        mono(&c.title, theme::TEXT_STRONG)
    ]
    .spacing(cw)
    .height(Length::Fill)
    .align_y(Vertical::Center);
    if let Some(m) = &c.model {
        r = r.push(chip(m));
    }
    if let Some(s) = &c.steps {
        r = r.push(mono(s, theme::TEXT_MUTED));
    }
    if let Some(f) = &c.failed {
        r = r.push(mono(f, theme::REMOVED));
    }
    let state = match c.state {
        CardState::Running => theme::WORKING,
        CardState::Done => theme::IDLE,
        CardState::Failed => theme::FAILED,
    };
    r = r.push(mono(c.state.word(), state));
    if let Some(b) = &c.background {
        r = r.push(chip(b));
    }
    let chevron = if c.open {
        Ui::CaretDown
    } else {
        Ui::CaretRight
    };
    let r = r
        .push(space().width(Length::Fill))
        .push(c.acts.then(|| command_acts(l, id, c.entry)))
        .push(glyph(chevron, theme::TEXT_FAINT));
    button(container(r).width(Length::Fill).clip(true))
        .padding(0)
        .width(Length::Fill)
        .style(button::text)
        .on_press(Msg::Toggle(id, c.entry))
        .into()
}

fn row_body<'a>(l: Look, id: TabId, laid: &'a Laid, ix: usize) -> Element<'a, Msg> {
    let lead = crate::views::session::select::lead(l, laid, ix);
    let small = laid.rows.get(ix).is_some_and(transcript::small);
    let size = if small {
        transcript::prose::work_size(l)
    } else {
        l.mono
    };
    let piece = move |text: String, t: Tone| {
        l.text(text)
            .font(slant(theme::mono_font(), slanted(t)))
            .size(size)
            .color(color(tone(t)))
            .wrapping(Wrapping::None)
    };
    let line = move |text: String, t: Tone| -> Element<'a, Msg> {
        container(piece(text, t))
            .padding(iced::Padding::ZERO.left(lead))
            .height(Length::Fill)
            .width(Length::Fill)
            .align_y(Vertical::Center)
            .clip(true)
            .into()
    };
    let press = move |body: Element<'a, Msg>, msg: Msg| -> Element<'a, Msg> {
        button(body)
            .padding(0)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |th, st| work_button(l, th, st))
            .on_press(msg)
            .into()
    };
    let fold = move |label: &str, open: bool, t: Tone, msg: Msg| -> Element<'a, Msg> {
        let mark = if open { "▾" } else { "▸" };
        if t == Tone::Answered {
            let head = piece(format!("{mark} "), Tone::Muted).color(color(theme::QUESTION));
            let body = row![head, piece(label.to_owned(), t)]
                .height(Length::Fill)
                .padding(iced::Padding::ZERO.left(lead))
                .align_y(Vertical::Center);
            return press(body.into(), msg);
        }
        press(line(format!("{mark} {label}"), t), msg)
    };
    let rich = move |open: bool, bits: Vec<(String, u32, bool)>, msg: Msg| -> Element<'a, Msg> {
        let mark = if open { "▾ " } else { "▸ " };
        let mut r = row![piece(mark.to_owned(), Tone::Muted)]
            .height(Length::Fill)
            .padding(iced::Padding::ZERO.left(lead))
            .align_y(Vertical::Center);
        for (text, ink, masked) in bits {
            let t = piece(text, Tone::Muted).color(color(ink));
            r = r.push(if masked { mask_chip(l, t) } else { t.into() });
        }
        press(container(r).width(Length::Fill).clip(true).into(), msg)
    };
    let Some(r) = laid.rows.get(ix) else {
        return space().into();
    };
    match r {
        Row::Gap => space().height(Length::Fill).into(),
        Row::Tool {
            entry,
            name,
            summary,
            took,
            started,
            mark,
            open,
        } => {
            let running = *mark == "…";
            let bash = running && name == transcript::BASH_TOOL;
            let fold = if *open { "▾ " } else { "▸ " };
            let ink = match *mark {
                "✓" => theme::DONE,
                "✗" => theme::FAILED,
                _ => theme::WORKING,
            };
            let head = piece(fold.to_owned(), Tone::Muted);
            let name = piece(name.clone(), Tone::Plain);
            let said: Element<'a, Msg> = if running {
                kit::activity::shimmer(l, format!("  {summary}"), theme::TEXT_MUTED)
            } else {
                piece(format!("  {summary}"), Tone::Muted).into()
            };
            let rest = container(said).width(Length::Fill).clip(true);
            let took: Element<'a, Msg> = match started {
                Some(since) => transcript::draw::elapsed(l, *since),
                None => piece(format!("{took} "), Tone::Muted)
                    .color(color(theme::TEXT_FAINT))
                    .into(),
            };
            let mark = piece((*mark).to_owned(), Tone::Muted).color(color(ink));
            let acts: Option<Element<'a, Msg>> = bash.then(|| command_acts(l, id, *entry));
            let body = row![head, name, rest]
                .push(acts)
                .push(took)
                .push(mark)
                .height(Length::Fill)
                .padding(iced::Padding::ZERO.left(lead).right(lead))
                .align_y(Vertical::Center);
            if !running {
                return press(body.into(), Msg::Toggle(id, *entry));
            }
            let tint = theme::mix(l.bg(), theme::ACCENT, RUN_TINT);
            let radius = l.radius_row();
            let edge = container(space())
                .width(kit::line::ACCENT_LINE)
                .height(Length::Fill)
                .style(|_| container::Style::default().background(color(theme::ACCENT)));
            let lit = container(row![edge, body])
                .height(Length::Fill)
                .clip(true)
                .style(move |_| container::Style {
                    background: Some(tint.into()),
                    border: Border {
                        radius: radius.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                });
            press(lit.into(), Msg::Toggle(id, *entry))
        }
        Row::Line { text, tone: t, .. } => match transcript::body_edges(laid, ix) {
            Some(edges) => {
                let frame_x = lead - crate::views::session::select::body_inset(l);
                body_frame(l, piece(text.clone(), *t), frame_x, edges)
            }
            None => line(text.clone(), *t),
        },
        Row::Md {
            segs,
            tone: t,
            code,
            ..
        } => match laid.blocks.binary_search_by_key(&ix, |b| b.0) {
            Ok(b) => send_row(l, md_row_in(l, segs, *t, *code), &laid.blocks[b].1),
            Err(_) => md_row_in(l, segs, *t, *code),
        },
        Row::Fold {
            entry,
            label,
            open,
            tone: t,
        } => fold(label, *open, *t, Msg::Toggle(id, *entry)),
        Row::Run {
            first,
            label,
            open,
            tone: t,
        } => {
            let lead = "→ API · ";
            let (api, rest) = match label.strip_prefix(lead) {
                Some(r) => (true, r),
                None => (false, label.as_str()),
            };
            let split = rest
                .rsplit_once(" · ")
                .filter(|(_, m)| m.ends_with(" masked"));
            if !api && split.is_none() {
                return fold(label, *open, *t, Msg::ToggleRun(id, *first));
            }
            let mut bits = Vec::new();
            if api {
                bits.push(("→ API ".to_owned(), theme::TEXT_FAINT, false));
            }
            match split {
                Some((head, masked)) => {
                    bits.push((format!("{head} · "), tone(*t), false));
                    bits.push((masked.to_owned(), theme::WAITING, true));
                }
                None => bits.push((rest.to_owned(), tone(*t), false)),
            }
            rich(*open, bits, Msg::ToggleRun(id, *first))
        }
        Row::Diff(d) => diff_row(l, laid, d),
        Row::Card(c) => card_view(l, id, c),
        Row::Pass {
            entry,
            label,
            open,
            undone,
        } => {
            let mut bits = crate::views::memory::pass::head_bits(label).into_iter();
            let mark = if *open { "▾ " } else { "▸ " };
            let mut r = row![piece(mark.to_owned(), Tone::Muted)]
                .height(Length::Fill)
                .padding(iced::Padding::ZERO.left(lead))
                .align_y(Vertical::Center);
            if let Some((t, ink)) = bits.next() {
                r = r.push(piece(t, Tone::Muted).color(color(ink)));
            }
            r = r.push(space().width(Length::Fill));
            for (t, ink) in bits {
                r = r.push(piece(t, Tone::Muted).color(color(ink)));
            }
            let head = press(r.into(), Msg::Toggle(id, *entry));
            if *undone {
                return head;
            }
            let undo = kit::button::ghost(
                l,
                crate::views::memory::pass::UNDO,
                Some(Msg::UndoPass(id, *entry)),
            );
            row![container(head).width(Length::Fill).clip(true), undo]
                .height(Length::Fill)
                .align_y(Vertical::Center)
                .into()
        }
    }
}

fn body_frame(
    l: Look,
    text: iced::widget::Text<'_>,
    left: f32,
    (first, last): (bool, bool),
) -> Element<'_, Msg> {
    let k = transcript::scale(l);
    let rim = transcript::draw::RIM;
    let pad = f32::from(transcript::BODY_EDGE_PX) * k - rim;
    let on = |yes: bool| if yes { 1.0 } else { 0.0 };
    let r = l.radius_row();
    let (top, bottom) = (on(first), on(last));
    let radius = move |r: f32| iced::border::Radius {
        top_left: r * top,
        top_right: r * top,
        bottom_right: r * bottom,
        bottom_left: r * bottom,
    };
    let (fill, edge) = (color(l.surface()), color(l.border()));
    let inner = container(text)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_y(Vertical::Center)
        .padding(iced::Padding {
            top: pad * on(first),
            bottom: pad * on(last),
            left: f32::from(transcript::BODY_PAD_PX) * k,
            right: 0.0,
        })
        .clip(true)
        .style(move |_| container::Style {
            background: Some(fill.into()),
            border: Border {
                radius: radius((r - rim).max(0.0)),
                ..Border::default()
            },
            ..container::Style::default()
        });
    let outer = container(inner)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(iced::Padding {
            top: rim * on(first),
            right: rim,
            bottom: rim * on(last),
            left: rim,
        })
        .style(move |_| container::Style {
            background: Some(edge.into()),
            border: Border {
                radius: radius(r),
                ..Border::default()
            },
            ..container::Style::default()
        });
    container(outer)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(iced::Padding::ZERO.left(left))
        .into()
}

fn pill_chip<'a, M: 'a>(
    l: Look,
    body: iced::widget::Text<'a>,
    pill: transcript::Pill,
) -> Element<'a, M> {
    let (fill, rim) = match pill {
        transcript::Pill::Kind(tone) => (theme::mix(l.raised(), tone, KIND_TINT), None),
        transcript::Pill::File => (color(l.surface()), Some(color(l.border()))),
    };
    container(body)
        .padding([0.0, transcript::prose::chip_pad(l)])
        .style(move |_| container::Style {
            background: Some(fill.into()),
            border: Border {
                color: rim.unwrap_or(iced::Color::TRANSPARENT),
                width: if rim.is_some() { 1.0 } else { 0.0 },
                radius: l.radius_row().into(),
            },
            ..Default::default()
        })
        .into()
}

pub(crate) fn mask_chip<'a, M: 'a>(l: Look, body: iced::widget::Text<'a>) -> Element<'a, M> {
    container(body)
        .padding([0.0, transcript::prose::chip_pad(l)])
        .style(move |_| container::Style {
            background: Some(theme::mix(l.bg(), theme::WAITING, MASK_TINT).into()),
            border: Border {
                color: theme::mix(l.bg(), theme::WAITING, MASK_RING),
                width: 1.0,
                radius: l.radius_row().into(),
            },
            ..container::Style::default()
        })
        .into()
}

fn work_button(l: Look, th: &iced::Theme, st: button::Status) -> button::Style {
    let base = button::text(th, st);
    match st {
        button::Status::Hovered => button::Style {
            background: Some(color(l.raised()).into()),
            border: Border {
                radius: l.radius_row().into(),
                ..Border::default()
            },
            ..base
        },
        _ => base,
    }
}

fn send_row<'a>(l: Look, body: Element<'a, Msg>, text: &str) -> Element<'a, Msg> {
    let send = kit::button::icon_button_small(l, Ui::Terminal, Some(Msg::SendText(text.into())));
    let send = kit::button::with_tip(l, send, TERMINAL_TIP.to_owned(), Position::Left);
    let send = container(send).padding(iced::Padding::ZERO.right(kit::row::SCROLLBAR));
    row![body, send]
        .height(Length::Fill)
        .align_y(Vertical::Center)
        .into()
}

fn md_piece<'a, M: 'a>(
    l: Look,
    s: &'a Seg,
    base: u32,
    (italic, prose): (bool, bool),
    small: bool,
) -> Element<'a, M> {
    let sans = prose && !s.code && !s.mono && s.pill.is_none();
    let face = if sans {
        theme::ui_font()
    } else {
        theme::mono_font()
    };
    let font = iced::Font {
        weight: if s.bold {
            Weight::Semibold
        } else {
            Weight::Normal
        },
        ..slant(face, s.italic || italic)
    };
    let ink = if s.strike {
        theme::TEXT_FAINT
    } else {
        s.color.unwrap_or(base)
    };
    let size = match (sans, s.code || s.pill.is_some() || small) {
        (true, _) => l.ui,
        (false, true) => transcript::prose::work_size(l),
        (false, false) => l.mono,
    };
    let t = l
        .text(s.text.as_str())
        .font(font)
        .size(size)
        .color(color(if s.code { theme::TEXT_STRONG } else { ink }))
        .wrapping(Wrapping::None);
    if let Some(pill) = s.pill {
        return pill_chip(l, t, pill);
    }
    if !s.code {
        return t.into();
    }
    let chip = l.selected();
    let radius = l.radius_row();
    container(t)
        .padding([0.0, transcript::prose::chip_pad(l)])
        .style(move |_| container::Style {
            background: Some(color(chip).into()),
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..Default::default()
        })
        .into()
}

pub(crate) fn md_row<'a, M: 'a>(l: Look, segs: &'a [Seg], base: u32, code: bool) -> Element<'a, M> {
    md_row_slanted(l, segs, base, code, (false, false))
}

pub(super) fn md_row_in<'a, M: 'a>(
    l: Look,
    segs: &'a [Seg],
    t: Tone,
    code: bool,
) -> Element<'a, M> {
    let prose = !code && !segs.iter().any(|s| s.mono);
    md_row_slanted(l, segs, tone(t), code, (slanted(t), prose))
}

pub(super) fn slant(font: iced::Font, italic: bool) -> iced::Font {
    iced::Font {
        style: if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
        ..font
    }
}

fn md_row_slanted<'a, M: 'a>(
    l: Look,
    segs: &'a [Seg],
    base: u32,
    code: bool,
    style: (bool, bool),
) -> Element<'a, M> {
    let raised = l.raised();
    let small = segs.iter().any(|s| s.pill.is_some());
    let piece = move |s| md_piece(l, s, base, style, small);
    container(row(segs.iter().map(piece)).align_y(Vertical::Center))
        .height(Length::Fill)
        .align_y(Vertical::Center)
        .width(Length::Fill)
        .clip(true)
        .style(move |_| container::Style {
            background: code.then(|| color(raised).into()),
            ..Default::default()
        })
        .into()
}

fn diff_row<'a>(l: Look, laid: &'a Laid, d: &diff::Row) -> Element<'a, Msg> {
    match d {
        diff::Row::FileHeader {
            file,
            added,
            removed,
        } => {
            let path = laid.diff_paths.get(*file).cloned().unwrap_or_default();
            row![
                l.text(path)
                    .color(color(theme::TEXT_STRONG))
                    .wrapping(Wrapping::None),
                l.text(format!("+{added}")).color(color(theme::ADDED)),
                l.text(format!("−{removed}")).color(color(theme::REMOVED)),
            ]
            .spacing(6)
            .height(Length::Fill)
            .align_y(iced::alignment::Vertical::Center)
            .clip(true)
            .into()
        }
        diff::Row::Line {
            kind,
            old,
            new,
            line,
        } => {
            let text = laid.diff_lines.get(*line).cloned().unwrap_or_default();
            let code = l
                .text(text)
                .font(theme::mono_font())
                .size(l.mono)
                .color(color(theme::TEXT))
                .wrapping(Wrapping::None);
            let bg = diff_view::line_bg(*kind);
            container(
                row![
                    diff_view::bar(l, diff_view::bar_tone(*kind, false)),
                    diff_view::number(l, *old, diff_view::number_tone(*kind)),
                    diff_view::number(l, *new, diff_view::number_tone(*kind)),
                    container(code).clip(true).width(Length::Fill),
                ]
                .align_y(iced::alignment::Vertical::Center),
            )
            .height(Length::Fill)
            .width(Length::Fill)
            .clip(true)
            .style(move |_| container::Style {
                background: bg.map(Into::into),
                ..Default::default()
            })
            .into()
        }
        diff::Row::Rule => diff_view::rule(l),
        _ => space().height(Length::Fill).into(),
    }
}

pub(super) fn faint<'a>(l: Look, s: &str) -> Element<'a, Msg> {
    container(
        l.text(s.to_owned())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::WordOrGlyph),
    )
    .padding(theme::MAX_PAD)
    .into()
}

pub(crate) fn initials_box<'a, M: 'a>(l: Look, initials: &str) -> Element<'a, M> {
    let side = (l.icon() * 20.0 / 16.0).round();
    let (fill, rim) = (l.selected(), l.border_strong());
    container(
        l.text(initials.to_owned())
            .size((10.0 * l.ui / 13.0).round())
            .font(iced::Font {
                weight: Weight::Semibold,
                ..theme::ui_font()
            })
            .color(color(theme::TEXT_STRONG))
            .wrapping(Wrapping::None),
    )
    .width(side)
    .height(side)
    .center_x(side)
    .center_y(side)
    .style(move |_| container::Style {
        background: Some(color(fill).into()),
        border: Border {
            color: color(rim),
            width: 1.0,
            radius: l.radius_row().into(),
        },
        ..container::Style::default()
    })
    .into()
}

const KIND_TINT: f32 = 0.10;

const RUN_TINT: f32 = 0.10;

const MASK_TINT: f32 = 0.16;

const MASK_RING: f32 = 0.35;

pub(crate) const TERMINAL_TIP: &str = "Send to Terminal";
