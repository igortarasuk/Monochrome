use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, row, space, text_input, tooltip};
use iced::{Element, Length, Point};
use mono_core::domain::MergeRequest;

use super::changes_column::Block;
use super::changes_view::card;
use super::model::{self, OrphanRow, attach_refusal};
use super::{List, Msg, RepoView, faint};
use crate::kit;
use crate::theme::{self, Look, color};
use crate::widgets::menu::{self, Placement, Trigger};
use crate::widgets::tag;
use crate::widgets::virtual_list::px;

pub(super) const SECTION_GAP: f32 = theme::MAX_PAD / 4.0;
const SHOWN_FILES: usize = 5;
const BODY_LINES: usize = 3;

pub(super) fn mr_chip<'a>(l: Look, mr: &MergeRequest, press: Option<Msg>) -> Element<'a, Msg> {
    let chip = tag::mr_tag(l, mr);
    match press {
        Some(msg) => button(chip)
            .padding(0)
            .style(button::text)
            .on_press(msg)
            .into(),
        None => chip,
    }
}

pub(super) const PUSHES_ONLY: &str = "pushes the commits already made; nothing is committed";

pub(super) fn left_out(n: usize) -> String {
    if n == 0 {
        String::new()
    } else {
        format!("{n} uncommitted file(s) stay out of the MR:")
    }
}

pub(super) fn rows_px(row_h: f32, n: usize, most: usize) -> f32 {
    row_h * f32::from(u8::try_from(n.min(most)).unwrap_or(u8::MAX))
}

pub(super) fn body_preview(body: &str) -> String {
    let lines: Vec<&str> = body.lines().collect();
    let mut shown = lines
        .iter()
        .take(BODY_LINES)
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    if lines.len() > BODY_LINES {
        shown.push('…');
    }
    shown
}

pub(super) fn branch_mr<'a>(doc: &'a model::BranchDoc, name: &str) -> Option<&'a MergeRequest> {
    match &doc.cards.iter().find(|c| c.name == name)?.binding {
        model::Binding::Task { mr, .. } => mr.as_ref(),
        _ => None,
    }
}

pub(super) fn orphans_label(n: usize) -> String {
    format!("Orphan branches ({n})")
}

#[derive(Clone, Copy)]
struct RowCtx {
    generation: u64,
    live: bool,
    attachable: bool,
}

fn tip<'a>(l: Look, target: Element<'a, Msg>, why: &str) -> Element<'a, Msg> {
    tooltip(
        target,
        crate::kit::button::tip_box(l, why.to_owned()),
        tooltip::Position::Top,
    )
    .into()
}

fn orphan_row<'a>(l: Look, o: &'a OrphanRow, ctx: RowCtx) -> Element<'a, Msg> {
    let state = if o.merged {
        tag::tag(l, "merged", theme::ADDED, false)
    } else {
        tag::tag(l, "unmerged", theme::TEXT_MUTED, false)
    };
    let name_tone = if o.checked_out.is_some() {
        theme::TEXT_MUTED
    } else {
        theme::TEXT_STRONG
    };
    let top = row![
        container(
            l.text(o.branch.as_str())
                .color(color(name_tone))
                .wrapping(Wrapping::None)
        )
        .width(Length::Fill)
        .clip(true),
        state,
        l.text(o.last.as_str())
            .size(l.mono)
            .color(color(theme::TEXT_MUTED)),
    ]
    .spacing(6)
    .align_y(Vertical::Center);
    let word = |s: &'static str, tone: u32| l.text(s).size(l.mono).color(color(tone));
    let attach_tone = if ctx.attachable {
        theme::ACCENT
    } else {
        theme::TEXT_FAINT
    };
    let attach: Element<'a, Msg> = if ctx.live && ctx.attachable {
        let (generation, branch) = (ctx.generation, o.branch.clone());
        Trigger::on_left(
            container(word("attach to task…", theme::ACCENT)).padding([0, 4]),
            move |p: Point| {
                model::Msg::OrphanAttach {
                    generation,
                    branch: branch.clone(),
                    at: (p.x, p.y),
                }
                .into()
            },
        )
        .into()
    } else {
        container(word("attach to task…", attach_tone))
            .padding([0, 4])
            .into()
    };
    let delete: Element<'a, Msg> = match (&o.delete_blocked, ctx.live) {
        _ if o.checked_out.is_some() => l
            .text(format!(
                "checked out at {}",
                o.checked_out.as_deref().unwrap_or_default()
            ))
            .size(l.mono)
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::None)
            .into(),
        (None, true) => button(word("delete", theme::ACCENT))
            .padding([0, 4])
            .style(button::text)
            .on_press(
                model::Msg::OrphanDelete {
                    generation: ctx.generation,
                    branch: o.branch.clone(),
                }
                .into(),
            )
            .into(),
        (Some(why), _) => tip(
            l,
            container(word("delete", theme::TEXT_FAINT))
                .padding([0, 4])
                .into(),
            why,
        ),
        (None, false) => container(word("delete", theme::ACCENT))
            .padding([0, 4])
            .into(),
    };
    column![top, row![attach, delete].spacing(6)]
        .spacing(0)
        .into()
}

impl RepoView {
    fn chip_press(&self, mr: &MergeRequest) -> Option<Msg> {
        self.model.branches_live().then(|| {
            model::Msg::OpenMr {
                generation: self.model.branches.generation(),
                url: mr.url.clone(),
            }
            .into()
        })
    }

    pub(super) fn mr_chip_for(&self, l: Look, mr: &MergeRequest) -> Element<'static, Msg> {
        mr_chip(l, mr, self.chip_press(mr))
    }

    #[cfg(test)]
    pub(super) fn mr_link_line(&self, l: Look) -> Option<Element<'_, Msg>> {
        Self::mr_link_of(l, &self.model)
    }

    pub(super) fn mr_link_of(l: Look, m: &model::RepoModel) -> Option<Element<'_, Msg>> {
        if m.mr_running() {
            return Some(faint(l, "creating the merge request: commit, push, open…"));
        }
        let link = m.mr_link()?;
        let open = button(
            l.text(format!("MR !{} created · {}", link.number, link.url))
                .color(color(theme::ACCENT))
                .wrapping(Wrapping::None),
        )
        .padding([1, 8])
        .style(button::text)
        .on_press(model::Msg::OpenLink(link.url.clone()).into());
        let dismiss = kit::button::ghost(l, "dismiss", Some(model::Msg::DismissMrLink.into()));
        Some(
            row![container(open).width(Length::Fill).clip(true), dismiss]
                .align_y(Vertical::Center)
                .into(),
        )
    }

    #[cfg(test)]
    pub(super) fn mr_card(&self, l: Look) -> Option<Element<'_, Msg>> {
        self.mr_card_of(l, &self.model)
    }

    pub(super) fn mr_card_of<'a>(
        &'a self,
        l: Look,
        m: &'a model::RepoModel,
    ) -> Option<Element<'a, Msg>> {
        let ask = m.mr_ask()?;
        let generation = ask.generation;
        let field = |label: &'static str, value: &str, edit: fn(String) -> model::Msg| {
            let hint = format!("{label} of the merge request");
            row![
                l.text(label)
                    .color(color(theme::TEXT_MUTED))
                    .width(Length::Fixed(40.0)),
                text_input(&hint, value)
                    .size(l.mono)
                    .padding([2, 6])
                    .width(Length::Fill)
                    .on_input(move |t| edit(t).into()),
            ]
            .spacing(6)
            .align_y(Vertical::Center)
        };
        let prefix = format!(
            "[{}] is added to the title by itself",
            ask.linear_ids.join("][")
        );
        let prefix: Element<'_, Msg> = if ask.linear_ids.is_empty() {
            space().height(0).into()
        } else {
            l.text(prefix)
                .size(l.mono)
                .color(color(theme::TEXT_FAINT))
                .into()
        };
        let n = ask.files.len();
        let files: Element<'_, Msg> = if n == 0 {
            space().height(0).into()
        } else {
            let list = self.mr_files_list.view(
                n,
                |ix| {
                    l.text(ask.files[ix].as_str())
                        .size(l.mono)
                        .font(theme::mono_font())
                        .wrapping(Wrapping::None)
                        .into()
                },
                |v| Msg::Scrolled(List::MrFiles, v),
            );
            let h = rows_px(self.mr_files_list.row_height(), n, SHOWN_FILES);
            container(list).height(Length::Fixed(h)).into()
        };
        let body = if ask.body.is_empty() {
            "body: empty".to_owned()
        } else {
            format!("body: {}", body_preview(&ask.body))
        };
        let answer =
            |yes: bool| -> Option<Msg> { Some(model::Msg::ConfirmMr { generation, yes }.into()) };
        let kind = model::Generate::Mr;
        let spark = super::commit_panel::Spark {
            refusal: m.generate_refusal(kind),
            note: m.generate_note(kind),
            running: m.generating() == Some(kind),
        };
        let press = model::Msg::Generate(kind).into();
        let spark_line =
            super::commit_panel::spark_line(l, spark).unwrap_or_else(|| space().height(0).into());
        Some(card(
            l,
            column![
                l.text(format!("Create MR for {}", ask.branch))
                    .color(color(theme::TEXT_STRONG)),
                row![
                    field("title", &ask.title, model::Msg::MrTitle),
                    super::commit_panel::sparkle(l, spark, press),
                ]
                .spacing(4)
                .align_y(Vertical::Center),
                spark_line,
                prefix,
                field("base", &ask.base, model::Msg::MrBase),
                l.text(PUSHES_ONLY)
                    .size(l.mono)
                    .color(color(theme::TEXT_MUTED)),
                l.text(left_out(n))
                    .size(l.mono)
                    .color(color(theme::TEXT_MUTED)),
                files,
                l.text(body).size(l.mono).color(color(theme::TEXT_MUTED)),
                row![
                    kit::button::secondary(l, "Create MR", answer(true)),
                    kit::button::ghost(l, "Cancel", answer(false)),
                ]
                .spacing(4),
            ]
            .spacing(4),
        ))
    }

    pub(super) fn orphans_section(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let Some(doc) = m.branches.get() else {
            return column![].into();
        };
        let open = m.orphans_open();
        let label = kit::section::label_text(l, orphans_label(doc.orphans.len()));
        let head = kit::section::fold_label(
            l,
            open,
            label.into(),
            None,
            l.row_h(),
            model::Msg::ToggleOrphans.into(),
        );
        let mut col = column![head].spacing(SECTION_GAP);
        if !open {
            return col.into();
        }
        let note = |s: &str| faint(l, s);
        if let Some(e) = &doc.orphan_error {
            let why = format!("the task store cannot be read: {e}");
            return col.push(l.text(why).color(color(theme::ERROR))).into();
        }
        if doc.no_store {
            return col.push(note("no task store")).into();
        }
        if !doc.registered {
            return col
                .push(note("project not registered: no tasks to attach to"))
                .into();
        }
        if doc.orphans.is_empty() {
            return col.push(note("no orphan branches")).into();
        }
        let ctx = RowCtx {
            generation: m.branches.generation(),
            live: m.branches_live(),
            attachable: attach_refusal(doc).is_none(),
        };
        let n = doc.orphans.len();
        let list = self.orphan_list.view(
            n,
            |ix| orphan_row(l, &doc.orphans[ix], ctx),
            |v| Msg::Scrolled(List::Orphans, v),
        );
        col = col.push(container(list).height(Length::Fill));
        col.into()
    }

    pub(super) fn orphans_block(&self, l: Look) -> Option<Block> {
        let doc = self.model.branches.get()?;
        let open = self.model.orphans_open();
        let list = open
            && doc.orphan_error.is_none()
            && !doc.no_store
            && doc.registered
            && !doc.orphans.is_empty();
        let notes = u8::from(open && !list);
        let lines = 1.0 + f32::from(notes);
        let gap = if list || notes > 0 { SECTION_GAP } else { 0.0 };
        Some(Block {
            fixed: l.row_h() * lines + gap,
            ask: if list {
                px(doc.orphans.len(), self.orphan_list.row_height())
            } else {
                0.0
            },
        })
    }

    pub(crate) fn attach_menu_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        let open = self.model.attach_menu()?;
        let at = match open.at {
            Some((x, y)) => Placement::At(Point::new(x, y)),
            None => Placement::BottomRight {
                right: theme::MAX_PAD,
                bottom: l.row_h() + 2.0,
            },
        };
        let view = menu::view_plain(
            l,
            self.model.attach_items(),
            self.model.menu_nav.clone(),
            at,
        );
        Some(view.map(|m| match m {
            menu::Msg::Act(choice) => model::Msg::AttachPick(choice).into(),
            menu::Msg::Hover(path) | menu::Msg::Open(path) => model::Msg::MenuHover(path).into(),
            menu::Msg::Dismiss => model::Msg::Escape.into(),
        }))
    }
}

#[cfg(test)]
mod tests;
