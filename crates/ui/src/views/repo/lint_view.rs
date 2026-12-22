use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, mouse_area, row};
use iced::{Element, Length};
use mono_core::diagnostics::Severity;

use super::model::{self, ProblemRow, severity_tone};
use super::{List, Msg, PROBLEMS_LIST, RepoView};
use crate::icons::ui::Ui;
use crate::kit;
use crate::kit::block::{self, Level};
use crate::theme::{self, Look, color};
use crate::views::session::view::Lead;

#[cfg(test)]
pub(super) const PROBLEMS: &str = crate::views::session::view::PROBLEMS_TAB;

const ROW_PAD: [f32; 2] = [2.0, 8.0];
const GAP: f32 = 2.0;

pub(crate) fn severity_word(s: Severity) -> &'static str {
    match s {
        Severity::Error => "error",
        Severity::Warning => "warn",
        Severity::Info => "info",
    }
}

impl RepoView {
    pub(crate) fn problems_lead(&self, l: Look) -> Option<Lead> {
        let m = &self.model;
        let rows = m.lint.problem_rows();
        if rows.is_empty() && m.lint.lint_note().is_none() {
            return None;
        }
        let count = rows
            .iter()
            .filter(|r| matches!(r, ProblemRow::Item { .. }))
            .count();
        let t = m.lint.lint_totals();
        let tone = if t.errors > 0 {
            theme::ERROR
        } else if t.warnings > 0 {
            theme::MODIFIED
        } else {
            l.ink_muted()
        };
        Some(Lead {
            count,
            tone,
            on: self.term.problems,
        })
    }

    pub(crate) fn problems_shown(&self) -> bool {
        self.term.open && self.problems_lead(Look::DEFAULT).is_some_and(|x| x.on)
    }

    pub(super) fn problems_section(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let again =
            (!m.lint.lint_running()).then(|| model::Msg::Lint(model::Trigger::Refresh).into());
        let tools = row![
            container(
                l.text(m.lint.lint_note().unwrap_or_default())
                    .size(l.meta())
                    .color(color(l.ink_muted()))
                    .wrapping(Wrapping::None)
            )
            .width(Length::Fill)
            .clip(true),
            kit::tip::with_tip(
                l,
                kit::button::icon_button_small(l, Ui::ArrowsClockwise, again),
                "Run the linters again".to_owned(),
                iced::widget::tooltip::Position::Left,
            ),
        ]
        .align_y(iced::alignment::Vertical::Center)
        .height(l.row_h());
        let generation = m.lint.problems_generation();
        let mut list = column![].spacing(GAP);
        for found in m.lint.problem_rows() {
            list = list.push(problem_row(l, found, generation));
        }
        let body = column![
            tools,
            kit::scroll::vertical(list)
                .id(PROBLEMS_LIST)
                .on_scroll(|v| Msg::Scrolled(List::Problems, v.into()))
                .height(Length::Fill)
        ]
        .padding([0.0, ROW_PAD[1]]);
        block::block(l, Level::Body, body)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}

fn mono<'a>(l: Look, text: String, tone: u32) -> iced::widget::Text<'a> {
    l.text(text)
        .size(l.meta())
        .font(theme::mono_font())
        .color(color(tone))
}

fn problem_row(l: Look, found: &ProblemRow, generation: u64) -> Element<'_, Msg> {
    match found {
        ProblemRow::Tool { tone, .. } => {
            container(mono(l, found.label(), l.themed(*tone)).wrapping(Wrapping::WordOrGlyph))
                .padding([ROW_PAD[0] + GAP, 0.0])
                .into()
        }
        ProblemRow::Item {
            rel,
            line,
            col,
            severity,
            code,
            message,
            url,
        } => {
            let word = severity_word(*severity);
            let mut cells = row![
                mono(l, format!("{word:<5}"), severity_tone(*severity)).wrapping(Wrapping::None),
                mono(l, format!("{rel}:{}", found.place()), l.ink_strong())
                    .wrapping(Wrapping::Glyph),
                mono(l, message.clone(), l.ink())
                    .wrapping(Wrapping::WordOrGlyph)
                    .width(Length::Fill),
            ]
            .spacing(ROW_PAD[1])
            .align_y(iced::alignment::Vertical::Top);
            if !code.is_empty() {
                cells = cells.push(mono(l, code.clone(), l.ink_faint()).wrapping(Wrapping::None));
            }
            let open = model::Msg::OpenProblem {
                generation,
                rel: rel.clone(),
                line: *line,
                col: *col,
            };
            let mut line_row = row![
                mouse_area(cells)
                    .on_press(open.into())
                    .interaction(iced::mouse::Interaction::Pointer)
            ]
            .spacing(ROW_PAD[1])
            .align_y(iced::alignment::Vertical::Top);
            if let Some(url) = url {
                let to = model::Msg::OpenProblemUrl {
                    generation,
                    url: url.clone(),
                };
                line_row = line_row.push(
                    button(
                        l.text("docs")
                            .size(l.meta())
                            .color(color(theme::ACCENT))
                            .wrapping(Wrapping::None),
                    )
                    .padding(0)
                    .style(button::text)
                    .on_press(to.into()),
                );
            }
            container(line_row)
                .padding(ROW_PAD)
                .width(Length::Fill)
                .into()
        }
    }
}

#[cfg(test)]
mod tests;
