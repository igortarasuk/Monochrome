use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, opaque, responsive, row, space, stack};
use iced::{Element, Length, Padding};

use super::model::{self, CiRow};
use super::{List, Msg, RepoView, faint};
use crate::icons::ui::Ui;
use crate::kit::line::HAIRLINE;
use crate::kit::popover;
use crate::kit::status::{self, Part};
use crate::theme::{self, Look, color};
use crate::widgets::virtual_list::VirtualList;
use mono_agents::forge as model_status;

pub(crate) const CARD_ID: &str = "repo-ci-popover";
const MIN_WIDTH: f32 = 280.0;
const SCROLLBAR: f32 = 12.0;
const GAP: f32 = 4.0;
const HEAD_GAP: f32 = 8.0;
const ROW_GAP: f32 = 6.0;
const INDENT: f32 = 14.0;

impl RepoView {
    pub(crate) fn ci_item(&self, l: Look) -> Option<Element<'_, Msg>> {
        let (_, p) = self.model.pipeline()?;
        let tone = model::ci_tone(&p.stages);
        let part = Part::muted(Some(glyph(tone)), model::chip_text(p)).icon_in(tone);
        Some(status::pressable(
            l,
            vec![part],
            Some(model::Msg::ToggleCi.into()),
        ))
    }

    pub(crate) fn ci_chip_x(&self, l: Look) -> f32 {
        let item = |label: &str| {
            2.0 * status::PAD
                + l.icon_sm()
                + status::GAP
                + measure(label, l.meta(), theme::ui_font())
                + status::SPACING
        };
        let sync = self.model.status_sync();
        status::EDGE + item(&self.model.status_branch()) + sync.map_or(0.0, |s| item(&s))
    }

    pub(crate) fn ci_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        if !self.model.ci_open() {
            return None;
        }
        let (generation, p) = self.model.pipeline()?;
        let generation = *generation;
        let rows = model::ci_rows_folded(p, self.model.ci_folded());
        let number = format!("Pipeline #{}", p.number);
        let (url, branch) = (p.url.clone(), p.branch.clone());
        let at = self.ci_chip_x(l);
        let wide = width(l, &rows, &number, &branch);
        let list = &self.ci_list;
        let close: Msg = model::Msg::ToggleCi.into();
        let shade_close = close.clone();
        Some(opaque(responsive(move |window| {
            let bottom = l.status() + HAIRLINE;
            let cap = popover::max_height(window.height, bottom);
            let w = wide.min(window.width);
            let x = popover::left(window.width, at, w);
            let card = popover::card(
                l,
                CARD_ID,
                jobs_column(
                    l,
                    list,
                    &rows,
                    (&number, &url, &branch),
                    generation,
                    cap,
                    &close,
                ),
                w,
                cap,
            );
            let placed = container(opaque(card))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_y(Vertical::Bottom)
                .padding(Padding {
                    left: x,
                    bottom,
                    ..Padding::ZERO
                });
            stack![popover::shade(shade_close.clone()), placed].into()
        })))
    }
}

fn measure(text: &str, size: f32, font: iced::Font) -> f32 {
    use iced::advanced::text::{self as adv, Paragraph as _};
    type Paragraph = <iced::Renderer as adv::Renderer>::Paragraph;
    Paragraph::with_text(adv::Text {
        content: text,
        bounds: iced::Size::INFINITE,
        size: iced::Pixels(size),
        line_height: adv::LineHeight::default(),
        font,
        align_x: adv::Alignment::Left,
        align_y: Vertical::Top,
        shaping: adv::Shaping::Basic,
        wrapping: adv::Wrapping::None,
    })
    .min_width()
}

fn width(l: Look, rows: &[CiRow], number: &str, branch: &str) -> f32 {
    let at = |text: &str, size: f32, font: iced::Font| measure(text, size, font);
    let ui = |text: &str| at(text, l.ui, theme::ui_font());
    let head = ui(number) + 3.0 * HEAD_GAP + at(branch, l.mono, theme::mono_font()) + ui("×") + 8.0;
    let longest = rows.iter().fold(head, |most, r| {
        let line = match r {
            CiRow::Stage {
                name,
                status,
                jobs,
                folded,
            } => ui(&stage_label(name, *status, *jobs, *folded)),
            CiRow::Job { name, status, .. } => {
                INDENT
                    + ui(&status.mark().to_string())
                    + 2.0 * ROW_GAP
                    + ui(name)
                    + at(status.word(), l.meta(), theme::ui_font())
            }
        };
        most.max(line)
    });
    (longest + 2.0 * popover::PAD + 2.0 + SCROLLBAR).max(MIN_WIDTH)
}

fn jobs_column<'a>(
    l: Look,
    list: &VirtualList,
    rows: &[CiRow],
    (number, url, branch): (&str, &str, &str),
    generation: u64,
    cap: f32,
    close: &Msg,
) -> Element<'a, Msg> {
    let n = rows.len();
    let open = move |url: &str| -> Msg {
        model::Msg::OpenCi {
            generation,
            url: url.to_owned(),
        }
        .into()
    };
    let link = |text: String, tone: u32, url: &str| -> Element<'a, Msg> {
        let label = l.text(text).color(color(tone)).wrapping(Wrapping::None);
        if url.is_empty() {
            return label.into();
        }
        button(label)
            .padding(0)
            .style(button::text)
            .on_press(open(url))
            .into()
    };
    let head = row![
        link(number.to_owned(), theme::ACCENT, url),
        l.text(branch.to_owned())
            .size(l.mono)
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::None),
        space::horizontal(),
        button(l.text("×").color(color(theme::TEXT_MUTED)))
            .padding([0, 4])
            .style(button::text)
            .on_press(close.clone()),
    ]
    .spacing(HEAD_GAP)
    .align_y(Vertical::Center);
    let body: Element<'a, Msg> = if n == 0 {
        faint(l, "no jobs")
    } else {
        let view = list.view(
            n,
            |ix| match &rows[ix] {
                CiRow::Stage {
                    name,
                    status,
                    jobs,
                    folded,
                } => {
                    let label = l
                        .text(stage_label(name, *status, *jobs, *folded))
                        .color(color(model::status_tone(*status)))
                        .wrapping(Wrapping::None);
                    let fold: Msg = model::Msg::FoldCiStage(name.clone()).into();
                    button(container(label).width(Length::Fill))
                        .padding([0, 4])
                        .width(Length::Fill)
                        .style(move |_, st| row_style(l, st))
                        .on_press(fold)
                        .into()
                }
                CiRow::Job { name, status, url } => {
                    let tone = model::status_tone(*status);
                    let mark = l.text(status.mark().to_string()).color(color(tone));
                    let text = l
                        .text(name.clone())
                        .color(color(theme::TEXT))
                        .wrapping(Wrapping::None);
                    let word = l
                        .text(status.word())
                        .size(l.meta())
                        .color(color(tone))
                        .wrapping(Wrapping::None);
                    let job_line =
                        row![space().width(INDENT), mark, text, space::horizontal(), word]
                            .spacing(ROW_GAP)
                            .align_y(Vertical::Center);
                    let face = button(job_line)
                        .padding([0, 4])
                        .width(Length::Fill)
                        .style(move |_, st| row_style(l, st));
                    match url.as_deref() {
                        Some(u) => face.on_press(open(u)).into(),
                        None => face.into(),
                    }
                }
            },
            |v| Msg::Scrolled(List::Ci, v),
        );
        let chrome = 2.0 * popover::PAD + 2.0 + l.row_h() + GAP;
        let h = popover::list_height(list.row_height(), n, cap, chrome);
        container(view).height(Length::Fixed(h)).into()
    };
    column![head, body].spacing(GAP).into()
}

pub(crate) fn stage_label(
    name: &str,
    status: model_status::Status,
    jobs: usize,
    folded: bool,
) -> String {
    let fold = if folded { '▸' } else { '▾' };
    let count = match jobs {
        0 => String::new(),
        1 => " · 1 job".to_owned(),
        n => format!(" · {n} jobs"),
    };
    format!("{fold} {} {name} · {}{count}", status.mark(), status.word())
}

fn row_style(l: Look, status: button::Status) -> button::Style {
    let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: hot.then(|| color(l.raised()).into()),
        text_color: color(theme::TEXT),
        border: iced::Border {
            radius: l.radius_row().into(),
            ..iced::Border::default()
        },
        ..button::Style::default()
    }
}

fn glyph(tone: u32) -> Ui {
    match tone {
        theme::ERROR => Ui::XCircle,
        theme::ADDED => Ui::CheckCircle,
        theme::ACCENT => Ui::ArrowsClockwise,
        _ => Ui::Clock,
    }
}

#[cfg(test)]
mod tests;
