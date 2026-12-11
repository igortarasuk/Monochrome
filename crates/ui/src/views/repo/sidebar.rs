//! The left column of the workspace: its tab strip with the toggles of each tab, and the sessions
//! list with its search and the other devices' rows.

use iced::widget::{column, container, row};
use iced::{Element, Length};

use super::model::{self, WorkspaceTab};
use super::{BODY_PAD, HEADER_PAD, List, Msg, RepoView, chrome, faint, remote, sessions, start};
use crate::icons::ui::Ui;
use crate::kit;
use crate::tabs::Tab;
use crate::theme::Look;

const SESSIONS_GAP: f32 = crate::theme::MAX_PAD;
pub(super) const SESSION_SEARCH: &str = "repo-sessions-search";
const NEW_TIP: &str = "New session";
const IGNORED_TIP: &str = "Show Ignored Files";
const GRAPH_TIP: &str = "Commit Graph";

fn ignored_glyph(shown: bool) -> Ui {
    if shown { Ui::Eye } else { Ui::EyeSlash }
}

pub(super) fn fitted_labels(l: Look, labels: &[&str], room: f32, extra: f32) -> Vec<String> {
    crate::layout::fit_row(labels, room, extra, &|t| chrome::ui_width(t, l.ui))
}

impl RepoView {
    pub(crate) fn workspace(&self, l: Look) -> Element<'_, Msg> {
        let current = self.model.workspace;
        let options = current == WorkspaceTab::Explorer;
        let tabs = iced::widget::responsive(move |size| {
            let titles = WorkspaceTab::ALL.map(WorkspaceTab::title);
            let room = size.width + kit::tabs::GAP;
            let labels = fitted_labels(l, &titles, room, kit::tabs::EXTRA);
            kit::tabs::pill_tabs(
                l,
                WorkspaceTab::ALL
                    .iter()
                    .zip(labels)
                    .map(|(t, label)| (label, *t == current, model::Msg::Workspace(*t).into())),
            )
        });
        let mut header = row![container(tabs).width(Length::Fill).clip(true)]
            .height(Length::Fill)
            .align_y(iced::alignment::Vertical::Center);
        if options {
            let ignored = self.model.explorer.show_ignored;
            header = header.push(kit::button::small_toggle(
                l,
                ignored_glyph(ignored),
                IGNORED_TIP.into(),
                ignored,
                model::Msg::ToggleIgnored.into(),
            ));
            let graph = model::Msg::History(model::HistoryMsg::Open { head: false });
            header = header.push(kit::button::small_tool(
                l,
                Ui::GitCommit,
                GRAPH_TIP.into(),
                Some(graph.into()),
            ));
        }
        if current == WorkspaceTab::Sessions {
            let new = Some(Msg::Start(start::Msg::New));
            header = header.push(kit::button::small_tool(l, Ui::Plus, NEW_TIP.into(), new));
        }
        let header = container(header)
            .width(Length::Fill)
            .height(l.header())
            .padding([0.0, HEADER_PAD]);
        let body = match current {
            WorkspaceTab::Sessions => self.sessions(l),
            WorkspaceTab::Explorer => match &self.follow {
                Some(f) => self.follow_files(l, f),
                None => self.explorer_view(l),
            },
            WorkspaceTab::Changes => match &self.follow {
                Some(f) => self.follow_changes(l, f),
                None => self.changes(l),
            },
        };
        column![
            header,
            container(body)
                .height(Length::Fill)
                .width(Length::Fill)
                .padding(BODY_PAD)
        ]
        .height(Length::Fill)
        .into()
    }

    pub(super) fn sessions(&self, l: Look) -> Element<'_, Msg> {
        iced::widget::responsive(move |size| {
            let mut col = column![].spacing(SESSIONS_GAP);
            if let Some(card) = start::card_view(l, &self.start, size.width) {
                col = col.push(card.map(Msg::Start));
            }
            if let Some(n) = start::notice_view(l, &self.start) {
                col = col.push(n.map(Msg::Start));
            }
            col.push(self.session_search(l))
                .push(self.session_rows(l))
                .into()
        })
        .into()
    }

    fn session_search(&self, l: Look) -> Element<'_, Msg> {
        let input = kit::input::input(
            l,
            SESSION_SEARCH,
            Some(Ui::MagnifyingGlass),
            "Search sessions",
            &self.model.session_query,
            |q| model::Msg::SessionQuery(q).into(),
        );
        let on = !self.start.filter.is_empty();
        let funnel = kit::button::icon_menu_on(l, Ui::Funnel, on, |p| {
            Msg::Start(start::Msg::Chip(start::Chip::Filter, (p.x, p.y)))
        });
        row![container(input).width(Length::Fill), funnel]
            .spacing(kit::row::GAP)
            .align_y(iced::alignment::Vertical::Center)
            .into()
    }

    fn session_rows(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let hits = sessions::filter(&m.sessions, &m.session_query, &self.start.filter);
        let page = m.tabs.active() == Some(&Tab::Session);
        let shown = self.session_page.model.active.filter(|_| page);
        let remote = &self.start.loaded.remote;
        let empty = if m.sessions.is_empty() {
            Some("no sessions yet")
        } else if hits.is_empty() {
            Some("no match")
        } else {
            None
        };
        let picks = &self.start.remote;
        let face = self.session_page.model.face;
        let mut others = remote::shown(remote, &self.start.loaded.places);
        let who = self.window_identity();
        others
            .rows
            .retain(|(r, _)| start::is_mine(&self.start.loaded, who.as_deref(), &r.tenant));
        let on = |a: remote::Act| Msg::Start(start::Msg::Remote(a));
        if let Some(say) = empty {
            return column![faint(l, say)]
                .push(remote::view(l, &others, (picks, face), on))
                .into();
        }
        let n = hits.len();
        let tail = (!others.rows.is_empty()).then(|| (n, remote::height(l, &others, picks)));
        iced::widget::responsive(move |size| {
            let extra: Vec<(usize, f32)> = tail.into_iter().collect();
            self.session_list.view_sparse(
                n + extra.len(),
                &extra,
                |ix, _| {
                    if ix == n {
                        return remote::view(l, &others, (picks, face), on)
                            .unwrap_or_else(|| iced::widget::space().into());
                    }
                    let r = &m.sessions[hits[ix]];
                    let press = Msg::Start(start::Msg::Row(r.key));
                    let drop = match r.key {
                        start::RowKey::Stored(id) => Some(Msg::Start(start::Msg::Drop(id))),
                        start::RowKey::Tab(_) => None,
                    };
                    let on = matches!(r.key, start::RowKey::Tab(id) if Some(id) == shown);
                    let renaming = self.start.renaming.as_ref();
                    let rename =
                        renaming
                            .filter(|(id, _)| r.session == Some(*id))
                            .map(|(_, draft)| {
                                kit::input::input_submit(
                                    l,
                                    start::RENAME_ID,
                                    None,
                                    "Session name",
                                    draft,
                                    |t| Msg::Start(start::Msg::RenameEdit(t)),
                                    Some(Msg::Start(start::Msg::RenameDone(true))),
                                )
                            });
                    let body =
                        sessions::row_view_named(l, r, size.width, (on, press), drop, rename);
                    let Some(id) = r.session else {
                        return body;
                    };
                    let at = move |p: iced::Point| Msg::Start(start::Msg::RowMenu(id, (p.x, p.y)));
                    crate::widgets::menu::Trigger::new(body, at).into()
                },
                |v| Msg::Scrolled(List::Sessions, v),
            )
        })
        .into()
    }
}

#[cfg(test)]
mod tests;
