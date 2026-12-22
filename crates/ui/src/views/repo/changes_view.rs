use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{column, container, mouse_area, row, space};
use iced::{Border, Element, Length};

use super::changes_column::{self, Block};
use super::explorer_view::lead;
use super::model::{self, AllAct, ChangesTarget, FileAct, Group, Layout, Section, TreeDoc, TreeId};
use super::{
    CHANGES_GAP, List, Msg, RepoView, TREE_FLOOR_ROWS, commit_panel, diff::DiffKey, faint,
    merge_panel, panel, rebase_panel,
};
use crate::icons::{self, ui::Ui};
use crate::kit;
use crate::kit::row::{RowState, caret, list_button};
use crate::theme::{self, Look, color};
use crate::widgets::menu::Trigger;
use crate::widgets::tree::Row;
use crate::widgets::virtual_list::px;

const TOOL_GAP: f32 = 2.0;
const CARET_GAP: f32 = 4.0;
pub(super) const DOT: f32 = 6.0;
const MARK_GAP: f32 = 4.0;
const HEAD_GAP: f32 = 4.0;

pub(crate) fn more_button_id() -> iced::widget::Id {
    iced::widget::Id::new("changes-more")
}

pub(super) use crate::kit::card::card;

pub(super) const TITLE: &str = "Changes";

#[derive(Clone, Copy)]
struct RowCtx<'a> {
    selected: bool,
    live: bool,
    hover: bool,
    generation: u64,
    doc: &'a TreeDoc,
    m: &'a model::RepoModel,
}

fn tree_press(r: &Row<TreeId>) -> Msg {
    match &r.id {
        TreeId::File { section, path, .. } => model::Msg::ChangesRow(DiffKey::Path {
            section: *section,
            path: path.clone(),
        }),
        other => model::Msg::Toggle(other.clone()),
    }
    .into()
}

fn mark_cell(l: Look, mark: Element<'_, Msg>) -> Element<'_, Msg> {
    row![
        container(mark).center_x(l.meta()).center_y(l.row_h()),
        space().width(MARK_GAP)
    ]
    .into()
}

pub(super) fn dot<'a>(tone: u32) -> Element<'a, Msg> {
    container(space())
        .width(DOT)
        .height(DOT)
        .style(move |_| container::Style {
            background: Some(color(tone).into()),
            border: Border {
                radius: (DOT / 2.0).into(),
                ..Border::default()
            },
            ..Default::default()
        })
        .into()
}

pub(super) fn count_badge<'a>(l: Look, n: usize) -> Element<'a, Msg> {
    let h = l.icon();
    container(
        l.text(n.to_string())
            .size(l.meta())
            .color(color(l.accent_text()))
            .wrapping(Wrapping::None),
    )
    .center_y(h)
    .padding([0.0, (h - l.meta()).max(0.0)])
    .style(move |_| container::Style {
        background: Some(color(theme::COMMIT).into()),
        border: Border {
            radius: (h / 2.0).into(),
            ..Border::default()
        },
        ..Default::default()
    })
    .into()
}

fn all_tool<'a>(c: RowCtx<'_>, l: Look, icon: Ui, act: AllAct) -> Element<'a, Msg> {
    let why = c.m.all_refusal(act);
    let press = (c.live && why.is_none()).then(|| {
        model::Msg::AllAct {
            generation: c.generation,
            act,
        }
        .into()
    });
    kit::button::small_tool(l, icon, why.unwrap_or_else(|| act.title().into()), press)
}

fn group_tools<'a>(l: Look, c: RowCtx<'_>) -> Element<'a, Msg> {
    let (icon, tip) = match c.doc.layout {
        Layout::Tree => (Ui::ListBullets, "View as List"),
        Layout::List => (Ui::TreeStructure, "View as Tree"),
    };
    let layout = model::Msg::ChangesLayout.into();
    let open = model::Msg::Select(DiffKey::Changes).into();
    row![
        kit::button::small_tool(l, icon, tip.into(), Some(layout)),
        kit::button::small_tool(l, Ui::GitDiff, "Open All Changes".into(), Some(open)),
        all_tool(c, l, Ui::ArrowCounterClockwise, AllAct::Discard),
        all_tool(c, l, Ui::Plus, AllAct::Stage),
    ]
    .spacing(TOOL_GAP)
    .align_y(Vertical::Center)
    .into()
}

fn file_tool<'a>(
    l: Look,
    c: RowCtx<'_>,
    section: Section,
    path: &str,
    act: FileAct,
) -> Element<'a, Msg> {
    let (icon, tip) = match act {
        FileAct::Discard => (Ui::ArrowCounterClockwise, "Discard Changes"),
        FileAct::Stage => (Ui::Plus, "Stage Changes"),
        FileAct::Unstage => (Ui::Minus, "Unstage Changes"),
    };
    let why = c.m.file_refusal(section, act);
    let press = (c.live && why.is_none()).then(|| {
        model::Msg::FileAct {
            generation: c.generation,
            section,
            path: path.to_owned(),
            act,
        }
        .into()
    });
    kit::button::small_tool(l, icon, why.unwrap_or_else(|| tip.into()), press)
}

fn section_face<'a>(l: Look, r: &'a Row<TreeId>, group: Group, c: RowCtx<'_>) -> Element<'a, Msg> {
    let label = row![
        caret(l, r.has_children, r.expanded, None),
        space().width(CARET_GAP),
        kit::section::label_text(l, group.title().to_uppercase()),
        space().width(CARET_GAP),
        count_badge(l, c.doc.count(group)),
    ]
    .align_y(Vertical::Center);
    row![container(label).width(Length::Fill).clip(true)]
        .height(l.row_h())
        .align_y(Vertical::Center)
        .into()
}

fn tree_face<'a>(l: Look, r: &'a Row<TreeId>, c: RowCtx<'a>) -> Element<'a, Msg> {
    let depth = r.depth.saturating_sub(1);
    let name = |text: &'a str, tone: u32| {
        l.text(text)
            .color(color(if c.selected { l.ink_strong() } else { tone }))
            .wrapping(Wrapping::None)
    };
    match &r.id {
        TreeId::Section(group) => section_face(l, r, *group, c),
        TreeId::Dir(..) => {
            let icon = icons::folder(l, r.expanded, l.ui, false);
            let mark: Element<'a, Msg> = match c.doc.dot(&r.id) {
                Some(m) => dot(theme::marker(m)),
                None => space().into(),
            };
            lead(
                l,
                depth,
                None,
                caret(l, r.has_children, r.expanded, None),
                icon,
            )
            .push(
                container(name(r.label.as_str(), l.ink()))
                    .width(Length::Fill)
                    .clip(true),
            )
            .push(mark_cell(l, mark))
            .into()
        }
        TreeId::File {
            path, marker, note, ..
        } => {
            let icon = icons::view(l, icons::for_file(path, None), l.ui, false);
            let tone = theme::marker(marker);
            let mut named = row![name(r.label.as_str(), tone)]
                .spacing(6)
                .align_y(Vertical::Center);
            if let Some(n) = note {
                named = named.push(
                    l.text(n.as_str())
                        .size(l.meta())
                        .color(color(l.ink_muted()))
                        .wrapping(Wrapping::None),
                );
            }
            lead(l, depth, None, caret(l, false, false, None), icon)
                .push(container(named).width(Length::Fill).clip(true))
                .into()
        }
    }
}

fn file_trail<'a>(
    l: Look,
    section: Section,
    path: &str,
    marker: &str,
    c: RowCtx<'_>,
) -> Element<'a, Msg> {
    let tone = theme::marker(marker);
    let mark: Element<'a, Msg> = if section == Section::Staged {
        icons::ui::bare(Ui::Check, l.icon_sm())
            .color(color(tone))
            .into()
    } else {
        l.text(marker.to_owned())
            .font(theme::mono_font())
            .size(l.meta())
            .color(color(tone))
            .wrapping(Wrapping::None)
            .into()
    };
    let mut trail = row![].align_y(Vertical::Center).height(l.row_h());
    if c.hover {
        let toggle = FileAct::toggle(section);
        trail = trail.push(
            row![
                file_tool(l, c, section, path, FileAct::Discard),
                file_tool(l, c, section, path, toggle),
            ]
            .spacing(TOOL_GAP),
        );
    }
    container(trail.push(mark_cell(l, mark)))
        .padding(iced::Padding::ZERO.right(kit::row::PAD))
        .into()
}

fn tree_row<'a>(l: Look, r: &'a Row<TreeId>, c: RowCtx<'a>) -> Element<'a, Msg> {
    let state = RowState::of(c.selected, false, false);
    let press = c.live.then(|| tree_press(r));
    let body = list_button(l, tree_face(l, r, c), state, press);
    let body: Element<'a, Msg> = match &r.id {
        TreeId::Section(Group::Changes) => {
            let tools =
                container(group_tools(l, c)).padding(iced::Padding::ZERO.right(kit::row::PAD));
            row![body, tools].align_y(Vertical::Center).into()
        }
        TreeId::File {
            section,
            path,
            marker,
            ..
        } => {
            let trail = file_trail(l, *section, path, marker, c);
            let tint = RowState::of(c.selected, false, c.hover);
            let fill = kit::row::list_fill(l, tint).0;
            container(row![body, trail].align_y(Vertical::Center))
                .style(move |_| container::Style {
                    background: fill.map(|f| color(f).into()),
                    border: Border {
                        radius: l.radius_row().into(),
                        ..Border::default()
                    },
                    ..Default::default()
                })
                .into()
        }
        _ => body,
    };
    let conflicted = matches!(
        r.id,
        TreeId::File {
            section: Section::Conflicted,
            ..
        }
    );
    let body: Element<'a, Msg> = if conflicted && !c.selected {
        container(body)
            .style(move |_| container::Style {
                background: Some(theme::alpha(theme::REMOVED, theme::CONFLICT_TINT).into()),
                border: Border {
                    radius: l.radius_row().into(),
                    ..Border::default()
                },
                ..Default::default()
            })
            .into()
    } else {
        body
    };
    match &r.id {
        TreeId::File { section, path, .. } if c.live => {
            let target = ChangesTarget::Row {
                section: *section,
                path: path.clone(),
            };
            let menu = Trigger::new(body, move |at| {
                model::Msg::ChangesMenu {
                    target: target.clone(),
                    at: (at.x, at.y),
                }
                .into()
            });
            mouse_area(menu)
                .on_enter(Msg::ChangesHover(*section, path.clone(), true))
                .on_exit(Msg::ChangesHover(*section, path.clone(), false))
                .into()
        }
        _ => body,
    }
}

impl RepoView {
    pub(super) fn changes(&self, l: Look) -> Element<'_, Msg> {
        let mut col = column![].spacing(CHANGES_GAP).height(Length::Fill);
        if let Some(head) = self.changes_header(l) {
            col = col.push(head);
        }
        for part in self.commit_area(l, &self.model, &self.message) {
            col = col.push(part);
        }
        let lists = iced::widget::responsive(move |size| self.changes_lists(l, size.height));
        let lists = mouse_area(lists)
            .on_enter(Msg::InChanges(true))
            .on_exit(Msg::InChanges(false));
        col.push(lists).into()
    }

    pub(super) fn changes_header(&self, l: Look) -> Option<Element<'_, Msg>> {
        self.model.snapshot.as_ref()?;
        let branch = self.model.branch_chip().unwrap_or_default();
        let more = kit::button::icon_menu(l, Ui::DotsThree, |p| {
            model::Msg::ChangesMenu {
                target: ChangesTarget::More,
                at: (p.x, p.y),
            }
            .into()
        });
        let more = container(more).id(more_button_id());
        let head = iced::widget::responsive(move |size| {
            let title_w = super::chrome::ui_width(TITLE, l.ui);
            let room = size.width
                - title_w
                - l.chip()
                - 2.0 * HEAD_GAP
                - kit::chip::chip_extra(l, true, false);
            let name = crate::layout::elide_to(&branch, room.max(0.0), &|t| {
                super::chrome::ui_width(t, l.meta())
            });
            let chip = kit::chip::chip(
                l,
                Some(Ui::GitBranch),
                name,
                false,
                model::Msg::Pop(model::PopMsg::Toggle).into(),
            );
            row![
                container(l.text(TITLE).color(color(l.ink())).wrapping(Wrapping::None))
                    .width(Length::Fill)
                    .clip(true),
                chip,
            ]
            .spacing(HEAD_GAP)
            .height(l.ctrl())
            .align_y(Vertical::Center)
            .into()
        });
        let line = row![head, more]
            .spacing(HEAD_GAP)
            .height(l.ctrl())
            .align_y(Vertical::Center);
        let mut col = column![line].spacing(CHANGES_GAP);
        if let Some(mr) = self.model.current_mr() {
            col = col.push(
                row![self.mr_chip_for(l, mr)]
                    .height(l.ctrl())
                    .align_y(Vertical::Center),
            );
        }
        Some(col.into())
    }

    fn changes_lists(&self, l: Look, room: f32) -> Element<'_, Msg> {
        let m = &self.model;
        let body: Element<'_, Msg> = match (m.snapshot.as_ref(), m.tree.get()) {
            _ if m.no_repo() => faint(l, model::NO_REPO),
            (None, _) if m.start_failed => faint(l, "no repository"),
            (None, _) | (_, None) => faint(l, "reading status…"),
            (Some(_), Some(t)) if t.rows.is_empty() => faint(l, "working tree clean"),
            (Some(_), Some(t)) => {
                let live = m.tree_live();
                let generation = m.latest();
                self.lists.tree.view(
                    t.rows.len(),
                    |ix| {
                        let r = &t.rows[ix];
                        let (selected, hover) = match &r.id {
                            TreeId::File { section, path, .. } => (
                                matches!(
                                    &m.diff_state.selection,
                                    Some(DiffKey::Path { section: s, path: p })
                                        if section == s && path == p
                                ),
                                self.pointer
                                    .changes_hover
                                    .as_ref()
                                    .is_some_and(|(s, p)| s == section && p == path),
                            ),
                            _ => (false, false),
                        };
                        let c = RowCtx {
                            selected,
                            live,
                            hover,
                            generation,
                            doc: t,
                            m,
                        };
                        tree_row(l, r, c)
                    },
                    |v| Msg::Scrolled(List::Tree, v),
                )
            }
        };
        let tree_rows = match (m.snapshot.as_ref(), m.tree.get()) {
            (Some(_), Some(t)) => t.rows.len(),
            _ => 0,
        };
        let tree = Block {
            fixed: if tree_rows == 0 { l.row_h() } else { 0.0 },
            ask: px(tree_rows, self.lists.tree.row_height()),
        };
        let orphans = self.orphans_block(l);
        let blocks: Vec<Block> = [Some(tree), orphans].into_iter().flatten().collect();
        let main = (tree_rows > 0).then(|| (0, px(TREE_FLOOR_ROWS, self.lists.tree.row_height())));
        let mut heights = changes_column::lists(room, CHANGES_GAP, &blocks, main).into_iter();
        let mut col = column![].spacing(CHANGES_GAP);
        let tree_h = heights.next().unwrap_or_default();
        col = col.push(if tree_rows > 0 {
            container(body).height(tree_h).into()
        } else {
            body
        });
        if let Some(b) = orphans {
            let h = b.fixed + heights.next().unwrap_or_default();
            col = col.push(container(self.orphans_section(l)).height(h));
        }
        col.into()
    }

    fn question<'a>(
        l: Look,
        text: String,
        yes: &'static str,
        answer: impl Fn(bool) -> Msg,
    ) -> Element<'a, Msg> {
        row![
            container(
                l.text(text)
                    .color(color(l.ink_strong()))
                    .wrapping(Wrapping::None)
            )
            .width(Length::Fill)
            .clip(true),
            kit::button::secondary(l, yes, Some(answer(true))),
            kit::button::ghost(l, "Cancel", Some(answer(false))),
        ]
        .spacing(4)
        .align_y(Vertical::Center)
        .into()
    }

    pub(super) fn commit_area<'a>(
        &'a self,
        l: Look,
        m: &'a model::RepoModel,
        message: &'a iced::widget::text_editor::Content,
    ) -> Vec<Element<'a, Msg>> {
        [
            self.panel_view(l, m, message),
            Self::mr_link_of(l, m),
            push_question(l, m),
            commit_question(l, m),
            discard_question(l, m),
            self.mr_card_of(l, m),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn panel_view<'a>(
        &'a self,
        l: Look,
        m: &'a model::RepoModel,
        message: &'a iced::widget::text_editor::Content,
    ) -> Option<Element<'a, Msg>> {
        use model::PanelKind;
        let state = m.panel()?;
        let ctx = panel::Ctx {
            state: &state,
            notice: m.notice(),
            conflicts: &self.lists.conflict,
            resolving: self.session_page.model.resolve_live().is_some(),
        };
        Some(match state.kind {
            PanelKind::Commit => {
                let kind = model::Generate::Commit;
                let spark = commit_panel::Spark {
                    refusal: m.generate_refusal(kind),
                    note: m.commit.generate_note(kind),
                    running: m.commit.generating() == Some(kind),
                };
                commit_panel::view(l, &ctx, message, spark)
            }
            PanelKind::Rebase => card(l, rebase_panel::view(l, &ctx)),
            PanelKind::Merge
            | PanelKind::Other
            | PanelKind::Detached
            | PanelKind::Pick
            | PanelKind::NoRepo => card(l, merge_panel::view(l, &ctx)),
        })
    }
}

fn push_question<'a>(l: Look, m: &model::RepoModel) -> Option<Element<'a, Msg>> {
    let q = m.commit.push_question()?;
    let generation = m.commit.push_question_generation()?;
    Some(RepoView::question(l, q, "OK", move |yes| {
        model::Msg::ConfirmPush { generation, yes }.into()
    }))
}

fn commit_question<'a>(l: Look, m: &model::RepoModel) -> Option<Element<'a, Msg>> {
    let (generation, q) = m.commit.commit_question()?;
    Some(RepoView::question(l, q, "OK", move |yes| {
        model::Msg::ConfirmCommit { generation, yes }.into()
    }))
}

fn discard_question<'a>(l: Look, m: &model::RepoModel) -> Option<Element<'a, Msg>> {
    let ask = m.changes.discard_ask.as_ref()?;
    let generation = ask.generation;
    Some(RepoView::question(
        l,
        ask.text.clone(),
        "Discard",
        move |yes| model::Msg::ConfirmDiscard { generation, yes }.into(),
    ))
}

#[cfg(test)]
mod tests;
