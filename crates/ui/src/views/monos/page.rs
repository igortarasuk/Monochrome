use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{column, row};
use iced::{Element, Length};
use mono_core::domain::{Mono, MonoId, RepoId};
use mono_core::store::sessions::Listed;
use time::UtcOffset;

use super::editor::NOT_SET;
use super::jobs::Catalog;
use crate::kit;
use crate::kit::row::RowState;
use crate::theme::{self, Look, color};
use crate::views::projects::monos::{MonoRow, MonoState};
use crate::widgets::virtual_list::{Port, VirtualList};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Handoff {
    pub(crate) repo: RepoId,
    pub(crate) project: String,
    pub(crate) title: String,
    pub(crate) start: Box<super::start::MonoStart>,
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Opened,
    Loaded(u64, Result<Catalog, String>),
    Select(MonoId),
    Sessions(u64, Result<Vec<Listed>, String>),
    NewSession,
    Prepared(Result<Handoff, String>),
    Start(Handoff),
    OpenSettings,
    Scrolled(Port),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    Load(u64),
    Sessions(u64, MonoId),
    Prepare(MonoId),
    Start(Handoff),
}

#[derive(Debug, Default)]
pub(crate) struct PageModel {
    seq: u64,
    catalog: Option<Result<Catalog, String>>,
    selected: Option<MonoId>,
    sessions_seq: u64,
    sessions: Option<Result<Vec<Listed>, String>>,
    starting: bool,
    notice: Option<String>,
}

impl PageModel {
    fn active(&self) -> impl Iterator<Item = &Mono> {
        let monos = match &self.catalog {
            Some(Ok(c)) => c.monos.as_slice(),
            _ => &[],
        };
        monos.iter().filter(|m| !m.archived)
    }

    pub(crate) fn mono(&self) -> Option<&Mono> {
        let id = self.selected?;
        self.active().find(|m| m.id == id)
    }

    fn working(&self, id: MonoId) -> bool {
        matches!(&self.catalog, Some(Ok(c)) if c.working.contains(&id))
    }

    pub(crate) fn rows(&self) -> Vec<MonoRow> {
        self.active()
            .map(|m| MonoRow {
                id: m.id,
                glyph: super::glyph(&m.name),
                name: m.name.clone(),
                state: if self.working(m.id) {
                    MonoState::Working
                } else {
                    MonoState::Idle
                },
            })
            .collect()
    }

    fn show(&mut self, id: Option<MonoId>) -> Vec<Effect> {
        if id == self.selected && self.sessions.is_some() {
            return Vec::new();
        }
        self.selected = id;
        self.sessions = None;
        self.notice = None;
        let Some(id) = id else {
            return Vec::new();
        };
        self.sessions_seq += 1;
        vec![Effect::Sessions(self.sessions_seq, id)]
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Opened => {
                self.seq += 1;
                vec![Effect::Load(self.seq)]
            }
            Msg::Loaded(seq, _) if seq != self.seq => Vec::new(),
            Msg::Loaded(_, r) => {
                self.catalog = Some(r);
                let keep = self.mono().map(|m| m.id);
                let id = keep.or_else(|| self.active().next().map(|m| m.id));
                if keep.is_some() {
                    self.sessions = None;
                }
                self.show(id)
            }
            Msg::Select(id) => self.show(Some(id)),
            Msg::Sessions(seq, r) if seq == self.sessions_seq => {
                self.sessions = Some(r);
                Vec::new()
            }
            Msg::NewSession => match self.mono().map(|m| m.id) {
                Some(id) if !self.starting => {
                    self.starting = true;
                    self.notice = None;
                    vec![Effect::Prepare(id)]
                }
                _ => Vec::new(),
            },
            Msg::Prepared(r) => {
                self.starting = false;
                match r {
                    Ok(h) => vec![Effect::Start(h)],
                    Err(why) => {
                        self.notice = Some(why);
                        Vec::new()
                    }
                }
            }
            Msg::Sessions(..) | Msg::Start(_) | Msg::OpenSettings | Msg::Scrolled(_) => Vec::new(),
        }
    }

    pub(crate) fn view<'a>(
        &'a self,
        l: Look,
        list: &'a VirtualList,
        offset: UtcOffset,
    ) -> Element<'a, Msg> {
        let settings = kit::button::secondary(l, "Settings", Some(Msg::OpenSettings));
        let m = match &self.catalog {
            None => return kit::block::body(l, muted(l, "Reading monos…")),
            Some(Err(why)) => return kit::block::body(l, meta(l, why.clone(), theme::REMOVED)),
            Some(Ok(_)) => self.mono(),
        };
        let Some(m) = m else {
            let empty = muted(l, "No monos yet. Create one in Settings → Monos.");
            return kit::block::body(l, column![empty, settings].spacing(theme::MAX_PAD));
        };
        let (word, tone) = if self.working(m.id) {
            MonoState::Working.word()
        } else {
            MonoState::Idle.word()
        };
        let head = row![
            l.text(super::glyph(&m.name))
                .color(color(theme::TEXT_MUTED)),
            l.text(m.name.as_str())
                .size(l.ui + 2.0)
                .color(color(theme::TEXT_STRONG))
                .wrapping(Wrapping::None),
            meta(l, word, tone),
        ]
        .spacing(theme::MAX_PAD)
        .align_y(Vertical::Center);
        let start = (!self.starting).then_some(Msg::NewSession);
        let buttons =
            row![kit::button::primary(l, "New session", start), settings].spacing(theme::MAX_PAD);
        let mut col = column![
            head,
            meta(l, self.projects_line(m), theme::TEXT_MUTED),
            meta(l, knobs_line(m), theme::TEXT_MUTED),
            buttons,
        ]
        .spacing(theme::MAX_PAD);
        if let Some(n) = &self.notice {
            col = col.push(meta(l, n.clone(), theme::REMOVED));
        }
        let sessions = column![
            kit::section::section_label(l, "Sessions", None),
            self.sessions_view(l, list, offset)
        ]
        .spacing(theme::MAX_PAD)
        .width(Length::Fill)
        .height(Length::Fill);
        column![
            kit::block::bar(l, col.padding(theme::MAX_PAD)),
            kit::block::body(l, sessions)
        ]
        .spacing(kit::block::GAP)
        .height(Length::Fill)
        .into()
    }

    fn projects_line(&self, m: &Mono) -> String {
        let Some(Ok(c)) = &self.catalog else {
            return String::new();
        };
        let names: Vec<&str> = m
            .projects
            .iter()
            .filter_map(|id| c.repos.iter().find(|(r, _)| r == id))
            .map(|(_, n)| n.as_str())
            .collect();
        if names.is_empty() {
            "Projects: none".into()
        } else {
            format!("Projects: {}", names.join(", "))
        }
    }

    fn sessions_view<'a>(
        &'a self,
        l: Look,
        list: &'a VirtualList,
        offset: UtcOffset,
    ) -> Element<'a, Msg> {
        match &self.sessions {
            None => muted(l, "Reading sessions…").into(),
            Some(Err(why)) => meta(l, why.clone(), theme::REMOVED).into(),
            Some(Ok(rows)) if rows.is_empty() => muted(l, "No sessions yet.").into(),
            Some(Ok(rows)) => list.view(
                rows.len(),
                |ix| {
                    let s = &rows[ix];
                    let title = s.title.as_deref().unwrap_or("Session");
                    let first = l.text(title).wrapping(Wrapping::None).into();
                    let foot = foot(s, offset);
                    kit::row::two_line_text(l, first, foot, RowState::Rest, None)
                },
                Msg::Scrolled,
            ),
        }
    }
}

fn knobs_line(m: &Mono) -> String {
    let word = |v: &Option<String>| v.clone().unwrap_or_else(|| NOT_SET.into());
    format!(
        "Profile: {} · Model: {} · Effort: {}",
        m.profile.as_deref().unwrap_or(NOT_SET),
        word(&m.model),
        word(&m.effort)
    )
}

fn foot(s: &Listed, offset: UtcOffset) -> String {
    let format = time::macros::format_description!("[year]-[month]-[day] [hour]:[minute]");
    let at = s
        .started_at
        .to_offset(offset)
        .format(&format)
        .unwrap_or_default();
    let state = if s.ended_at.is_none() {
        "Working…"
    } else if s.interrupted {
        "interrupted"
    } else {
        "ended"
    };
    let branch = s.branch.as_deref().unwrap_or("");
    kit::row::meta_line(&[s.model.as_str(), branch, at.as_str(), state])
}

fn muted(l: Look, t: &str) -> iced::widget::Text<'_> {
    l.text(t).color(color(theme::TEXT_MUTED))
}

fn meta<'a>(l: Look, t: impl Into<String>, tone: u32) -> iced::widget::Text<'a> {
    l.text(t.into()).size(l.meta()).color(color(tone))
}

#[cfg(test)]
mod tests;
