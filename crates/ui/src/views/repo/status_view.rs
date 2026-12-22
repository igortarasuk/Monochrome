use crate::views::repo::terminal::TermPane;
use iced::Element;

use super::model::{self, severity_icon, severity_tone};
use super::{Msg, RepoView, chrome};
use crate::icons::ui::Ui;
use crate::kit::status::{self, Part};
use crate::theme::{self, Look};

pub(crate) const TERMINAL: &str = "Terminal";

impl RepoView {
    pub(crate) fn status_left(&self, l: Look) -> Vec<Element<'_, Msg>> {
        let mut out = vec![status::item(
            l,
            Part::muted(l, Some(Ui::GitBranch), self.model.status_branch()),
        )];
        if let Some(sync) = self.model.status_sync() {
            let parts = vec![Part::muted(l, Some(Ui::ArrowsClockwise), sync)];
            let item = match self.model.status_sync_act() {
                Some((act, tip)) => {
                    let generation = self.model.latest();
                    let press = Msg::Model(model::Msg::Primary { generation, act });
                    crate::kit::tip::with_tip(
                        l,
                        status::pressable(l, parts, Some(press)),
                        tip,
                        iced::widget::tooltip::Position::Top,
                    )
                }
                None => status::pressable(l, parts, None),
            };
            out.push(item);
        }
        out.extend(self.ci_item(l));
        out.extend(self.usage_item(l));
        if self.session_shown()
            && let Some(g) = self.session_page.model.gauge()
        {
            out.push(crate::views::session::transcript::draw::status_gauge(
                l,
                (&g, self.session_page.model.active_cache()),
                Msg::ToggleContext,
            ));
        }
        out
    }

    pub(crate) fn status_notice(&self, l: Look) -> Option<Element<'_, Msg>> {
        if let Some(text) = self.model.warning() {
            return Some(status::item(
                l,
                Part::muted(l, Some(Ui::Warning), text).all_in(theme::ERROR),
            ));
        }
        let (_, rel) = self.model.focused_file()?;
        let doc = self.model.editors.model(&rel)?.doc();
        let line = doc.line_col(doc.selection().head).0;
        let (severity, text) = self.model.lint_message(&rel, line)?;
        let part = Part::muted(l, Some(severity_icon(severity)), text);
        Some(status::item(l, part.icon_in(severity_tone(severity))))
    }

    pub(crate) fn status_right(&self, l: Look) -> Vec<Element<'_, Msg>> {
        let mut out: Vec<Element<'_, Msg>> = chrome::lint_item(l, self.model.lint.lint_totals())
            .into_iter()
            .collect();
        if let Some((_, rel)) = self.model.focused_file()
            && let Some(doc) = self.model.editors.model(&rel)
        {
            out.extend(chrome::loading_item(l, doc));
            out.extend(chrome::segments(l, doc));
        }
        out.push(self.term.terminal_item(l));
        out
    }
}

impl TermPane {
    pub(crate) fn terminal_item(&self, l: Look) -> Element<'_, Msg> {
        let mut part = Part::muted(l, Some(Ui::Terminal), TERMINAL);
        if self.terminal_open() {
            part = part.all_in(l.ink());
        }
        status::pressable(l, vec![part], Some(Msg::ToggleTerminal))
    }
}

#[cfg(test)]
mod tests;
