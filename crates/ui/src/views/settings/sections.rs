use super::{SEARCH_ID, about, env};
use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row, space};
use iced::{Element, Length};
use mono_core::settings::{Kind, Scope, ScopeKind, Section, Setting};

use super::controls::{control, refused_modes, suggested_control, suggestions};
use super::model::{self, SectionRows, Target};
use super::repos::avatar_row;
use super::rows::{
    ROW_GAP, TEXT_FIELD_EM, card_view, em_w, inset, line, meta, muted, semibold, stacked,
};
use super::{Msg, SettingsView};

use crate::icons::ui::Ui;
use crate::kit;
use crate::kit::row::RowState;
use crate::theme::{self, Look, color};

const PANEL_W: f32 = 1000.0;

const PANEL_H: f32 = 740.0;

const TOP: f32 = 24.0;

const TITLE_UP: f32 = 2.0;

const NAV_EM: f32 = 9.0;

const PROJECT_LINT_NOTE: &str = "this project only";

const PROJECT_ROWS: [Setting; 4] = [
    Setting::AgentModel,
    Setting::AgentMode,
    Setting::AgentEffort,
    Setting::AgentBypass,
];

impl SettingsView {
    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let header = row![
            l.text("Settings")
                .size(l.ui + TITLE_UP)
                .font(semibold())
                .color(color(l.ink_strong()))
                .wrapping(Wrapping::None)
                .width(Length::Fill),
            meta(l, m.status().unwrap_or(""), l.ink_muted()),
            meta(l, "Esc closes", l.ink_faint()),
        ]
        .spacing(theme::MAX_PAD)
        .align_y(Vertical::Center);
        let search = kit::input::input(
            l,
            SEARCH_ID,
            Some(Ui::MagnifyingGlass),
            "Search sections and labels",
            m.query(),
            |q| Msg::Model(model::Msg::Query(q)),
        );
        let mut body = column![].spacing(ROW_GAP).width(Length::Fill);
        if m.is_loaded() {
            let sections = m.sections();
            let about = about::matches(m.query());
            if sections.is_empty() && !about {
                body = body.push(inset(muted(l, "No section or label matches.")));
            }
            for section in &sections {
                body = body.push(self.section(l, section));
            }
            if about {
                body = body.push(
                    column![
                        kit::section::section_label(l, about::TITLE, None),
                        inset(about::view(l)),
                    ]
                    .spacing(ROW_GAP),
                );
            }
        } else {
            body = body.push(inset(muted(
                l,
                m.status().unwrap_or("Settings are not loaded."),
            )));
        }
        let top = column![header, search]
            .spacing(theme::MAX_PAD)
            .padding(kit::popover::PAD);
        let mut page = column![kit::block::bar(l, top)].spacing(kit::block::GAP);
        if let Some(card) = m.card() {
            page = page.push(card_view(l, card));
        }
        let nav = kit::block::block(
            l,
            kit::block::Level::Body,
            container(self.nav(l)).padding(theme::MAX_PAD),
        )
        .height(Length::Fill);
        let middle = row![
            nav,
            kit::block::body(
                l,
                container(crate::kit::scroll::vertical(body).height(Length::Fill))
                    .padding(theme::MAX_PAD)
            ),
        ]
        .spacing(kit::block::GAP)
        .height(Length::Fill);
        page = page.push(middle);
        let panel = container(page)
            .width(Length::Fill)
            .max_width(PANEL_W)
            .height(PANEL_H)
            .padding(kit::block::GAP)
            .style(move |_| container::Style {
                background: Some(color(kit::block::ground(l)).into()),
                ..kit::popover::card_style(l)
            });
        column![
            space().height(TOP),
            container(iced::widget::opaque(panel))
                .width(Length::Fill)
                .align_x(iced::alignment::Horizontal::Center),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    pub(super) fn nav(&self, l: Look) -> Element<'_, Msg> {
        let q = self.model.query().trim();
        let titles = Section::ALL.iter().map(|s| s.title()).chain([about::TITLE]);
        let rows = titles.map(|title| {
            let on = q.eq_ignore_ascii_case(title);
            let query = if on { String::new() } else { title.into() };
            let t = kit::row::tones(l, on, true);
            kit::row::list_button(
                l,
                l.text(title).color(t.label).wrapping(Wrapping::None),
                RowState::of(on, false, false),
                Some(Msg::Model(model::Msg::Query(query))),
            )
        });
        column(rows).width(em_w(l, NAV_EM)).into()
    }

    pub(super) fn section(&self, l: Look, rows: &SectionRows) -> Element<'_, Msg> {
        let mut col =
            column![kit::section::section_label(l, rows.section.title(), None)].spacing(ROW_GAP);
        if rows.section == Section::Repositories {
            col = col.push(self.repositories(l));
        } else {
            for setting in &rows.settings {
                if setting.scope_kind() != ScopeKind::Repo {
                    col = col.push(inset(self.setting_row(l, &Target::global(*setting))));
                }
            }
            if let Some(more) = self.advanced(l, rows) {
                col = col.push(more);
            }
            if rows.section == Section::Notifications {
                col = col.push(inset(self.per_project(l, rows)));
            }
            if rows.section == Section::Monos {
                col = col.push(inset(self.monos.view(l).map(Msg::Monos)));
            }
            if rows.section == Section::Sync {
                col = col.push(inset(self.sync.view(l).map(Msg::Sync)));
            }
            if rows.section == Section::Tools {
                col = col.push(inset(self.tools.view(l).map(Msg::Tools)));
            }
            if rows.section == Section::General
                && let Some(e) = self.embed.view(l)
            {
                col = col.push(inset(e.map(Msg::Embed)));
            }
            if rows.section == Section::General {
                col = col.push(inset(self.speech.view(l).map(Msg::Speech)));
            }
            if rows.section == Section::Agents {
                col = col.push(inset(self.project_knobs(l, rows)));
                let name = self
                    .model
                    .selected_repo()
                    .and_then(|id| self.model.repo_name(id));
                let block = env::view(l, &self.env, &self.env_list, name).map(Msg::Env);
                col = col.push(inset(block));
            }
        }
        col.width(Length::Fill).into()
    }

    pub(super) fn advanced(&self, l: Look, rows: &SectionRows) -> Option<Element<'_, Msg>> {
        if rows.advanced.is_empty() {
            return None;
        }
        let open = self.model.advanced_open();
        let head = kit::section::fold_label(
            l,
            open,
            kit::section::label_text(l, "Advanced").into(),
            None,
            l.row_h(),
            Msg::Model(model::Msg::ToggleAdvanced),
        );
        let mut col = column![head].spacing(ROW_GAP);
        if open {
            for setting in &rows.advanced {
                col = col.push(inset(self.setting_row(l, &Target::global(*setting))));
            }
        }
        Some(col.into())
    }

    fn per_project(&self, l: Look, rows: &SectionRows) -> Element<'_, Msg> {
        let m = &self.model;
        let Some((id, name)) = m
            .selected_repo()
            .and_then(|id| Some((id, m.repo_name(id)?)))
        else {
            return muted(l, "No repositories registered.").into();
        };
        let mut col = column![muted(l, format!("Project {name}"))].spacing(ROW_GAP);
        for setting in &rows.settings {
            col = col.push(self.project_row(l, &Target::repo(id, *setting)));
        }
        col.into()
    }

    fn project_knobs(&self, l: Look, rows: &SectionRows) -> Element<'_, Msg> {
        let m = &self.model;
        let Some((id, name)) = m
            .selected_repo()
            .and_then(|id| Some((id, m.repo_name(id)?)))
        else {
            return muted(l, "No repositories registered.").into();
        };
        let mut col = column![muted(
            l,
            format!("Project {name}: what its sessions start with")
        )]
        .spacing(ROW_GAP);
        for setting in PROJECT_ROWS
            .into_iter()
            .filter(|s| rows.settings.contains(s))
        {
            col = col.push(self.setting_row(l, &Target::repo(id, setting)));
        }
        if let Some(choice) = self.model.repo_avatar(id) {
            col = col.push(inset(avatar_row(l, id, &choice)));
        }
        col.into()
    }

    fn setting_row(&self, l: Look, target: &Target) -> Element<'_, Msg> {
        let setting = target.setting;
        let field = self.model.field(target);
        let control = if setting.kind() == Kind::Secret {
            self.token_control(l)
        } else if setting == Setting::LinearTeam && self.model.teams().len() > 1 {
            self.team_control(l, target, &field)
        } else if matches!(setting, Setting::AgentModel | Setting::AgentEffort) {
            let w = &self.wiring;
            let help = w.cached_models().and_then(Result::ok);
            let offered = suggestions(setting, help.as_ref(), &w.reported_models());
            suggested_control(l, target, &field, offered)
        } else if self.bypass_refused(target) {
            refused_modes(l, target, &field)
        } else if setting == Setting::AgentProfiles {
            self.profiles_block(l, target, &field)
        } else if setting == Setting::Banners {
            self.banners_control(l, target, &field)
        } else {
            control(l, target, &field)
        };
        let unstable = setting == Setting::Glass && crate::glass::UNSTABLE;
        let control: Element<'_, Msg> = if unstable {
            let tag = kit::chip::tag_mini(l, crate::glass::UNSTABLE_TAG, theme::WARNING);
            row![control, tag]
                .spacing(theme::MAX_PAD)
                .align_y(Vertical::Center)
                .into()
        } else {
            control
        };
        let note = match &field.error {
            Some(e) => meta(l, e.clone(), theme::ERROR),
            None if unstable => meta(l, crate::glass::UNSTABLE_HINT, l.ink_muted()),
            None if self.bypass_refused(target) => {
                let why = crate::views::session::choice::BYPASS_OFF;
                meta(l, why, l.ink_muted())
            }
            None => meta(l, setting.hint(), l.ink_muted()),
        };
        let cap = match setting.kind() {
            Kind::Text | Kind::Secret => Some(TEXT_FIELD_EM),
            Kind::List => Some(f32::MAX),
            _ => None,
        };
        if let Some(cap) = cap {
            stacked(l, setting.label(), control, note, cap)
        } else {
            line(l, setting.label(), control, note)
        }
    }

    pub(super) fn project_row(&self, l: Look, target: &Target) -> Element<'_, Msg> {
        let setting = target.setting;
        let mut field = self.model.field(target);
        if field.text.trim().is_empty()
            && let Some(value) = field.inherited.take()
        {
            field.text = value;
        }
        field.inherited = None;
        let control = control(l, target, &field);
        let hint = setting.hint();
        let note = match &field.error {
            Some(e) => meta(l, e.clone(), theme::ERROR),
            None if hint.is_empty() => meta(l, PROJECT_LINT_NOTE, l.ink_muted()),
            None => meta(l, format!("{PROJECT_LINT_NOTE} · {hint}"), l.ink_muted()),
        };
        match setting.kind() {
            Kind::Text | Kind::Secret => {
                let field = container(control).max_width(em_w(l, TEXT_FIELD_EM));
                line(l, setting.label(), field, note)
            }
            Kind::List => stacked(l, setting.label(), control, note, f32::MAX),
            _ => line(l, setting.label(), control, note),
        }
    }

    fn bypass_refused(&self, target: &Target) -> bool {
        let Scope::Repo(id) = target.scope else {
            return false;
        };
        let allowed = self.model.field(&Target::repo(id, Setting::AgentBypass));
        target.setting == Setting::AgentMode && allowed.text.trim() != "true"
    }
}
