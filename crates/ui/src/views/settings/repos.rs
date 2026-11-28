use std::sync::Arc;

use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{checkbox, column, container, row, space};
use iced::{Border, Element, Length};
use mono_core::diagnostics::Tool;
use mono_core::domain::RepoId;
use mono_core::settings::{ScopeKind, Section, Setting};

use super::model::{self, AvatarChoice, Target};
use super::rows::{ROW_GAP, em_w, inset, line, meta, muted};
use super::{Msg, SettingsView};

use crate::glyphs;
use crate::kit;
use crate::kit::avatar;
use crate::kit::row::RowState;
use crate::theme::{self, Look, color};
use crate::widgets::pixmap::Pixmap;
use crate::widgets::virtual_list::px;

pub(super) fn avatar_row(l: Look, id: RepoId, choice: &AvatarChoice) -> Element<'static, Msg> {
    let plate = choice.colour.as_deref().and_then(theme::project_colour);
    let auto = avatar::auto_pick(&choice.auto_from);
    let stored = choice.glyph.as_deref().and_then(avatar::animal_for);
    let mut cells = row![avatar_cell(
        l,
        "avatar-auto",
        &glyphs::avatar(auto, plate, 1),
        (0.45, stored.is_none()),
        Msg::SetAvatar(id, None),
    )]
    .spacing(ROW_GAP);
    for name in avatar::NAMES {
        let Some(animal) = avatar::animal_for(name) else {
            continue;
        };
        cells = cells.push(avatar_cell(
            l,
            &format!("avatar-{name}"),
            &glyphs::avatar(animal, plate, 1),
            (1.0, stored == Some(animal)),
            Msg::SetAvatar(id, Some(name)),
        ));
    }
    let note = format!(
        "its tab, rows and header; auto is the {} (from the name)",
        auto.name()
    );
    line(l, "Avatar", cells, meta(l, note, theme::TEXT_MUTED))
}

fn avatar_cell(
    l: Look,
    id: &str,
    pix: &Arc<Pixmap>,
    (alpha, on): (f32, bool),
    press: Msg,
) -> Element<'static, Msg> {
    let side = f32::from(u16::try_from(pix.size().0).unwrap_or(0));
    let b = iced::widget::button(
        container(pix.view(side, alpha))
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(l.ctrl())
    .height(l.ctrl())
    .padding(0)
    .style(move |_, _| iced::widget::button::Style {
        border: Border {
            color: color(if on { theme::TEXT_STRONG } else { l.border() }),
            width: if on { 2.0 } else { 1.0 },
            radius: l.radius_row().into(),
        },
        ..Default::default()
    })
    .on_press(press);
    container(b).id(id.to_owned()).into()
}

fn lint_name<'a>(l: Look, el: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    container(el).width(em_w(l, NAME_EM)).clip(true).into()
}

fn lint_cell<'a>(l: Look, el: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    container(el)
        .width(em_w(l, LINT_CELL_EM))
        .align_x(iced::alignment::Horizontal::Center)
        .into()
}

fn lint_check<'a>(
    l: Look,
    id: String,
    on: bool,
    msg: impl Fn(bool) -> Msg + 'a,
) -> Element<'a, Msg> {
    let check = checkbox(on)
        .text_size(l.ui)
        .font(theme::ui_font())
        .style(move |_, status| kit::input::check_style(l, status))
        .on_toggle(msg);
    container(check).id(id).into()
}

const REPO_ROWS: usize = 5;

const NAME_EM: f32 = 11.5;

const BRANCH_EM: f32 = 9.2;

const MODE_EM: f32 = 8.5;

pub(super) const LINTERS_HEAD: &str = "Linters";

const LINTERS_NOTE: &str = "one repository, one linter; a new repository starts with all on";

const LINT_CELL_EM: f32 = 8.5;

impl SettingsView {
    pub(super) fn repositories(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let count = m.repo_count();
        if count == 0 {
            return inset(muted(l, "No repositories registered."));
        }
        let list = self
            .repo_list
            .view(count, |ix| self.repo_row(l, ix), Msg::Scrolled);
        let mut col =
            column![container(list).height(px(count.min(REPO_ROWS), l.row_h()))].spacing(ROW_GAP);
        let Some(id) = m.selected_repo() else {
            return col.into();
        };
        if let Some(table) = self.linter_table(l) {
            col = col.push(inset(table));
        }
        if let Some(name) = m.repo_name(id) {
            col = col.push(inset(muted(l, format!("Project {name}: git"))));
        }
        for setting in Setting::ALL {
            if setting.scope_kind() == ScopeKind::Both && setting.section() == Section::Git {
                col = col.push(inset(self.project_row(l, &Target::repo(id, setting))));
            }
        }
        col.into()
    }

    fn linter_table(&self, l: Look) -> Option<Element<'_, Msg>> {
        let m = &self.model;
        let tools = m.lint_settings();
        if tools.is_empty() || m.repo_count() == 0 {
            return None;
        }
        let mut head = row![lint_name(l, space())];
        for setting in &tools {
            let title = model::lint_tool(*setting).map_or("", Tool::binary);
            head = head.push(lint_cell(l, muted(l, title).wrapping(Wrapping::None)));
        }
        let mut col = column![
            muted(l, LINTERS_HEAD),
            meta(l, LINTERS_NOTE, theme::TEXT_MUTED),
            head.spacing(theme::MAX_PAD).align_y(Vertical::Center),
        ]
        .spacing(ROW_GAP);
        for ix in 0..m.repo_count() {
            let Some(r) = m.repo_row(ix) else { continue };
            let name = l
                .text(r.name)
                .color(color(theme::TEXT))
                .wrapping(Wrapping::None);
            let mut line = row![lint_name(l, name)];
            for setting in &tools {
                let target = Target::repo(r.id, *setting);
                let on = m.lint_on(&target);
                let msg = move |v: bool| Msg::Model(model::Msg::Set(target.clone(), v.to_string()));
                let id = format!(
                    "lint-{}-{}",
                    r.id.0,
                    model::lint_tool(*setting).map_or("", Tool::binary)
                );
                line = line.push(lint_cell(l, lint_check(l, id, on, msg)));
            }
            col = col.push(line.spacing(theme::MAX_PAD).align_y(Vertical::Center));
        }
        Some(col.into())
    }

    pub(super) fn repo_row(&self, l: Look, ix: usize) -> Element<'_, Msg> {
        let Some(r) = self.model.repo_row(ix) else {
            return space().height(l.row_h()).into();
        };
        let t = kit::row::tones(r.selected, true);
        let clipped = |t: String, tone: iced::Color, em: f32| {
            container(l.text(t).color(tone).wrapping(Wrapping::None))
                .width(em_w(l, em))
                .clip(true)
        };
        let mode: Element<'_, Msg> = match r.mr {
            Some(true) => kit::chip::tag_in(l, None, "MR", theme::DONE),
            Some(false) => kit::chip::tag(l, None, "direct"),
            None => space().into(),
        };
        let cells = row![
            clipped(r.name, t.label, NAME_EM),
            container(meta(l, r.path, theme::TEXT_MUTED))
                .width(Length::Fill)
                .clip(true),
            clipped(r.branch.unwrap_or_default(), t.label, BRANCH_EM),
            container(mode).width(em_w(l, MODE_EM)).clip(true),
        ]
        .spacing(theme::MAX_PAD)
        .align_y(Vertical::Center);
        kit::row::list_button(
            l,
            cells,
            RowState::of(r.selected, false, false),
            Some(Msg::Model(model::Msg::SelectRepo(r.id))),
        )
    }
}
