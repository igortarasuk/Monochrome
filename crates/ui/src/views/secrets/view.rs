use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{checkbox, column, container, responsive, row};
use iced::{Element, Length, Padding};
use mono_agents::secrets::{Catalog, EnvUse, Key, Place, Record, Source, VaultState};
use mono_core::domain::{RepoId, SecretApproval};
use mono_core::redact::Masked;
use mono_core::settings::{Branches, EnvKind};

use super::model::{
    self, Caps, NewForm, Op, Row, Tone, Way, env_line, history_line, place_label, rows_where,
};
use super::{Msg, SecretsView};
use crate::icons::ui::Ui;
use crate::kit::block;
use crate::kit::button::{ghost, hold, icon_button, primary, secondary};
use crate::kit::chip::{choice, tag, tag_in, tag_width};
use crate::kit::input::{field, select};
use crate::kit::line::{HAIRLINE, hline};
use crate::kit::notice::{empty, notice};
use crate::kit::row::{GAP, PAD, RowState, SCROLLBAR, fit_meta, text_room, two_line_text};
use crate::kit::section::{GAP as NEAR, label_text, label_width};
use crate::layout::elide_to;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::ui_width;

pub(crate) const DETAIL_ID: &str = "secrets-detail";
pub(crate) const HOLD_LABEL: &str = "Hold to reveal";
pub(crate) const COPY_LABEL: &str = "Copy";
const FACT_WIDEST: &str = "For agents";

fn msg(m: model::Msg) -> Msg {
    Msg::Model(m)
}

pub(crate) fn widths(width: f32, detail: bool) -> (f32, f32) {
    if !detail {
        return (width.max(0.0), 0.0);
    }
    let side = ((width - HAIRLINE) / 2.0).floor().max(0.0);
    ((width - HAIRLINE - side).max(0.0), side)
}

fn cut(s: &str, room: f32, size: f32) -> String {
    elide_to(s, room, &|t: &str| ui_width(t, size))
}

fn said<'a>(l: Look, s: String, tone: u32) -> Element<'a, Msg> {
    container(
        l.text(s)
            .size(l.meta())
            .color(color(tone))
            .wrapping(Wrapping::WordOrGlyph),
    )
    .width(Length::Fill)
    .padding([0.0, PAD])
    .into()
}

fn wrap(items: Vec<Element<'_, Msg>>) -> Element<'_, Msg> {
    container(row(items).spacing(GAP).wrap().vertical_spacing(NEAR))
        .width(Length::Fill)
        .padding([0.0, PAD])
        .into()
}

fn lead<'a>(l: Look, label: &str, first: Element<'a, Msg>) -> Element<'a, Msg> {
    row![
        container(label_text(l, label.to_owned())).center_y(l.chip()),
        first
    ]
    .spacing(GAP)
    .align_y(Vertical::Center)
    .into()
}

fn lead_group<'a>(l: Look, text: &str, chips: Vec<Element<'a, Msg>>) -> Element<'a, Msg> {
    let mut items = vec![
        container(label_text(l, text.to_owned()))
            .center_y(l.chip())
            .into(),
    ];
    items.extend(chips);
    wrap(items)
}

fn fact<'a>(l: Look, label: &str, text: String) -> Element<'a, Msg> {
    let w = label_width(l, FACT_WIDEST) + GAP;
    container(
        row![
            container(label_text(l, label.to_owned())).width(w),
            l.text(text)
                .color(color(theme::TEXT))
                .wrapping(Wrapping::WordOrGlyph)
        ]
        .spacing(GAP),
    )
    .width(Length::Fill)
    .padding([0.0, PAD])
    .into()
}

fn label<'a>(l: Look, text: &str) -> Element<'a, Msg> {
    container(label_text(l, text.to_owned()))
        .padding(Padding::from([0.0, PAD]).top(PAD))
        .into()
}

pub(crate) const ALL_PROJECTS: &str = "All projects";
pub(crate) const FILTER_HINT: &str = "Filter by name";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FilterChoice {
    id: Option<RepoId>,
    name: String,
}

impl std::fmt::Display for FilterChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlaceChoice {
    id: Option<RepoId>,
    name: String,
}

impl std::fmt::Display for PlaceChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

pub(crate) const EVERY_PROJECT: &str = "Global";
pub(crate) const PROJECTS: &str = "Projects";

pub(crate) fn place_choices(projects: &[model::Project], now: &Place) -> Vec<PlaceChoice> {
    let mark = |on: bool| if on { "✓ " } else { "   " };
    let every = matches!(now, Place::Global);
    std::iter::once(PlaceChoice {
        id: None,
        name: format!("{}{EVERY_PROJECT}", mark(every)),
    })
    .chain(projects.iter().map(|p| {
        let on = matches!(now, Place::Repos(ids) if ids.contains(&p.id));
        PlaceChoice {
            id: Some(p.id),
            name: format!("{}{}", mark(on), p.name),
        }
    }))
    .collect()
}

fn place_pick_list<'a>(
    l: Look,
    projects: &[model::Project],
    now: &Place,
    room: f32,
    press: impl Fn(Option<RepoId>) -> Msg + 'a,
) -> Element<'a, Msg> {
    let shown = match now {
        Place::Global => EVERY_PROJECT.to_owned(),
        p @ Place::Repos(_) => model::place_label(p, projects),
    };
    select(
        l,
        place_choices(projects, now),
        None::<PlaceChoice>,
        &shown,
        move |c: PlaceChoice| press(c.id),
    )
    .width(room)
    .into()
}

fn profile_toggle<'a>(l: Look, on: bool, press: fn(bool) -> Msg) -> Element<'a, Msg> {
    let toggle = checkbox(on)
        .label(model::EVERY_PROFILE)
        .text_size(l.ui)
        .font(theme::ui_font())
        .style(move |_, status| crate::kit::input::check_style(l, status))
        .on_toggle(press);
    column![
        container(toggle).padding([0.0, PAD]),
        said(l, model::PROFILE_HINT.to_owned(), theme::TEXT_MUTED),
    ]
    .spacing(NEAR)
    .into()
}

fn shell_toggle<'a>(l: Look, on: bool) -> Element<'a, Msg> {
    let toggle = checkbox(on)
        .label(model::SHELL_TOGGLE)
        .text_size(l.ui)
        .font(theme::ui_font())
        .style(move |_, status| crate::kit::input::check_style(l, status))
        .on_toggle(|v| msg(model::Msg::Edit(Op::AllowShell(v))));
    column![
        container(toggle).padding([0.0, PAD]),
        said(l, model::SHELL_WARN.to_owned(), theme::TEXT_MUTED),
    ]
    .spacing(NEAR)
    .into()
}

const APPROVALS: [SecretApproval; 3] = [
    SecretApproval::Allow,
    SecretApproval::RunOnly,
    SecretApproval::AlwaysAsk,
];

const KINDS: [EnvKind; 2] = [EnvKind::Public, EnvKind::Masked];

impl SecretsView {
    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        responsive(move |size| self.page(l, size.width)).into()
    }

    fn page<'a>(&'a self, l: Look, width: f32) -> Element<'a, Msg> {
        let m = &self.model;
        let detail = m.new_form().is_some() || m.record().is_some();
        let gaps = if detail { block::GAP - HAIRLINE } else { 0.0 };
        let (list_w, detail_w) = widths(width - gaps, detail);
        let pane_block = |el: Element<'a, Msg>, w: f32| {
            block::block(l, block::Level::Body, el)
                .width(w)
                .height(Length::Fill)
        };
        let mut body = row![pane_block(
            container(self.list_pane(l, block::room(l, list_w)))
                .height(Length::Fill)
                .clip(true)
                .into(),
            list_w
        )]
        .spacing(block::GAP);
        if detail {
            let inner = block::room(l, detail_w);
            let pane = match m.new_form() {
                Some(f) => self.new_pane(l, f, inner),
                None => self.detail_pane(l, inner),
            };
            body = body.push(pane_block(
                container(pane)
                    .id(DETAIL_ID)
                    .height(Length::Fill)
                    .clip(true)
                    .into(),
                detail_w,
            ));
        }
        let mut col = column![].spacing(block::GAP);
        if let Some(n) = m.notice() {
            let (icon, tone) = match n.tone {
                Tone::Info => (Ui::Info, theme::INFO),
                Tone::Error => (Ui::Warning, theme::ERROR),
            };
            col = col.push(block::bar(
                l,
                notice(
                    l,
                    icon,
                    tone,
                    &n.text,
                    block::room(l, width),
                    Some(msg(model::Msg::Dismiss)),
                ),
            ));
        }
        col.push(body.height(Length::Fill)).into()
    }

    fn list_pane(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let m = &self.model;
        let (count, shut, unread, file) = match m.catalog() {
            Some(Ok(c)) => (
                format!("{} secrets", c.records.len()),
                match &c.vault {
                    VaultState::Open => None,
                    VaultState::Shut(why) => Some(why.clone()),
                },
                c.unreadable
                    .iter()
                    .map(|(s, e)| format!("{}: {e}", model::scope_label(s, m.projects())))
                    .collect::<Vec<_>>(),
                c.file.as_ref().map(|f| f.display().to_string()),
            ),
            _ => ("Secrets".to_owned(), None, Vec::new(), None),
        };
        let add = secondary(l, "New secret", Some(msg(model::Msg::NewOpen)));
        let reading = if m.reading() { " · reading…" } else { "" };
        let bar = row![
            container(
                l.text(format!("{count}{reading}"))
                    .size(l.meta())
                    .color(color(theme::TEXT_MUTED))
                    .wrapping(Wrapping::None)
            )
            .width(Length::Fill),
            add,
        ]
        .spacing(GAP)
        .align_y(Vertical::Center);
        let mut col = column![
            container(bar)
                .padding([0.0, PAD])
                .center_y(l.ctrl() + 2.0 * NEAR),
            container(self.filter_bar(l)).padding([0.0, PAD]),
        ]
        .spacing(NEAR);
        if let Some(file) = file {
            col = col.push(said(l, format!("Values: {file}"), theme::TEXT_MUTED));
        }
        col = col.push(said(
            l,
            format!("Key: {}", mono_agents::secrets::KEY_PLACE),
            theme::TEXT_MUTED,
        ));
        if let Some(why) = shut {
            col = col.push(notice(
                l,
                Ui::Warning,
                theme::MODIFIED,
                &format!("The vault is shut: {why}"),
                width,
                None::<Msg>,
            ));
        }
        for u in unread {
            col = col.push(notice(l, Ui::Warning, theme::ERROR, &u, width, None::<Msg>));
        }
        let body: Element<'_, Msg> = match m.catalog() {
            None => container(empty(l, "Reading the secrets…"))
                .center_y(Length::Fill)
                .into(),
            Some(Err(e)) => container(empty(l, e)).center_y(Length::Fill).into(),
            Some(Ok(c)) => self.rows_view(l, c, width),
        };
        col.push(hline(l))
            .push(container(body).height(Length::Fill))
            .into()
    }

    fn filter_bar(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let choices: Vec<FilterChoice> = std::iter::once(FilterChoice {
            id: None,
            name: ALL_PROJECTS.into(),
        })
        .chain(m.projects().iter().map(|p| FilterChoice {
            id: Some(p.id),
            name: p.name.clone(),
        }))
        .collect();
        let chosen = choices.iter().find(|c| c.id == m.filter().project).cloned();
        let pick = select(l, choices, chosen, ALL_PROJECTS, |c: FilterChoice| {
            msg(model::Msg::FilterProject(c.id))
        })
        .width(Length::Shrink);
        let typed = field(l, FILTER_HINT, &m.filter().text, |t| {
            msg(model::Msg::FilterText(t))
        });
        row![pick, container(typed).width(Length::Fill)]
            .spacing(GAP)
            .align_y(Vertical::Center)
            .into()
    }

    fn rows_view(&self, l: Look, c: &Catalog, width: f32) -> Element<'_, Msg> {
        let m = &self.model;
        let list = rows_where(c, m.projects(), m.selected(), self.offset, m.filter());
        if list.is_empty() && !c.records.is_empty() {
            return container(empty(l, "No secret matches the filter"))
                .center_y(Length::Fill)
                .into();
        }
        if list.is_empty() {
            return container(empty(l, "No secrets yet: add one with New secret"))
                .center_y(Length::Fill)
                .into();
        }
        self.list.view(
            list.len(),
            |ix| Self::row(l, &list[ix], width),
            Msg::Scrolled,
        )
    }

    fn row<'a>(l: Look, r: &Row, width: f32) -> Element<'a, Msg> {
        let room = text_room(width - SCROLLBAR);
        let mut tags = vec![r.delivery.to_owned()];
        tags.extend(r.approval.map(str::to_owned));
        let mut used: f32 = tags.iter().map(|t| tag_width(l, t, false) + GAP).sum();
        if r.missing {
            used += tag_width(l, "no value", true) + GAP;
        }
        let tone = if r.selected {
            theme::TEXT_STRONG
        } else {
            theme::TEXT
        };
        let mut one = row![
            container(
                l.text(cut(&r.name, (room - used).max(0.0), l.ui))
                    .color(color(tone))
                    .wrapping(Wrapping::None)
            )
            .width(Length::Fill)
        ]
        .spacing(GAP)
        .align_y(Vertical::Center);
        for t in tags {
            one = one.push(tag(l, None, t));
        }
        if r.missing {
            one = one.push(tag_in(l, Some(Ui::Warning), "no value", theme::MODIFIED));
        }
        let used = r
            .last_used
            .as_ref()
            .map_or_else(|| "never used".to_owned(), |t| format!("used {t}"));
        let parts = [r.place.as_str(), used.as_str()];
        let state = if r.selected {
            RowState::Selected
        } else {
            RowState::Rest
        };
        two_line_text(
            l,
            one.into(),
            fit_meta(l, &parts, room),
            state,
            Some(msg(model::Msg::Select(r.key.clone()))),
        )
    }

    fn head<'a>(l: Look, title: &str) -> Element<'a, Msg> {
        let title = l
            .text(title.to_owned())
            .size(l.title())
            .font(iced::Font {
                weight: iced::font::Weight::Semibold,
                ..theme::ui_font()
            })
            .color(color(theme::TEXT_STRONG))
            .wrapping(Wrapping::WordOrGlyph);
        let close = icon_button(l, Ui::X, false, msg(model::Msg::CloseDetail));
        container(
            row![container(title).width(Length::Fill), close]
                .spacing(GAP)
                .align_y(Vertical::Center),
        )
        .padding(Padding::from([0.0, PAD]).top(PAD))
        .into()
    }

    fn detail_pane(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let m = &self.model;
        let Some(r) = m.record() else {
            return empty(l, "Select a secret");
        };
        let caps = m.caps();
        let mut col = column![].spacing(NEAR);
        col = col.push(fact(l, "Place", place_label(&r.place, m.projects())));
        col = col.push(fact(
            l,
            "Approval",
            r.approval
                .map_or("none", mono_agents::secrets::approval_word)
                .to_owned(),
        ));
        col = col.push(fact(l, "Delivery", r.delivery.word().to_owned()));
        if let Some(n) = model::env_note(r.delivery) {
            col = col.push(said(l, n.to_owned(), theme::TEXT_MUTED));
        }
        col = col.push(fact(l, "For agents", mono_agents::secrets::usage(r)));
        if !r.note.is_empty() {
            col = col.push(fact(l, "Note", r.note.clone()));
        }
        col = col.push(self.value_block(l, r, caps));
        if !r.env.is_empty() {
            col = col.push(label(l, "Session variables"));
            for u in &r.env {
                col = col.extend(self.env_block(l, u, caps));
            }
        }
        if r.is_app() {
            col = col.push(said(
                l,
                "A setting the app reads: change it in Settings".into(),
                theme::TEXT_MUTED,
            ));
        } else {
            col = col.push(self.edits(l, r, caps, width));
        }
        let top = crate::kit::scroll::vertical(col.padding(Padding::ZERO.bottom(PAD)));
        let head = Self::head(l, mono_core::domain::secret_logical(&r.name));
        if !matches!(r.key, Key::Secret(_)) {
            return column![head, top.height(Length::Fill)].into();
        }
        column![
            head,
            top.height(Length::FillPortion(3)),
            hline(l),
            container(self.trail_view(l, width)).height(Length::FillPortion(2)),
        ]
        .into()
    }

    fn value_block<'a>(&'a self, l: Look, r: &'a Record, caps: Caps) -> Element<'a, Msg> {
        let m = &self.model;
        match &r.source {
            Source::Plain { value } => {
                let text = if value.is_empty() {
                    "(empty)".to_owned()
                } else {
                    value.clone()
                };
                container(
                    l.text(text)
                        .font(theme::mono_font())
                        .size(l.mono)
                        .color(color(theme::TEXT))
                        .wrapping(Wrapping::WordOrGlyph),
                )
                .width(Length::Fill)
                .padding([0.0, PAD])
                .into()
            }
            Source::Invalid { why } => said(l, why.clone(), theme::ERROR),
            Source::Vault { .. } => {
                let buttons = row![
                    hold(
                        l,
                        HOLD_LABEL,
                        caps.value,
                        msg(model::Msg::HoldDown),
                        msg(model::Msg::HoldUp)
                    ),
                    secondary(l, COPY_LABEL, caps.value.then(|| msg(model::Msg::Copy))),
                ]
                .spacing(GAP);
                let mut col = column![container(buttons).padding([0.0, PAD])].spacing(NEAR);
                if let Some(v) = m.shown() {
                    col = col.push(
                        container(
                            l.text(v.expose().to_owned())
                                .font(theme::mono_font())
                                .size(l.mono)
                                .color(color(theme::SYN_STRING))
                                .wrapping(Wrapping::WordOrGlyph),
                        )
                        .width(Length::Fill)
                        .padding([0.0, PAD]),
                    );
                } else if r.missing() {
                    col = col.push(said(l, "No value is stored".into(), theme::MODIFIED));
                } else if let Some(VaultState::Shut(why)) = m.vault() {
                    col = col.push(said(
                        l,
                        format!("The vault is shut: {why}"),
                        theme::MODIFIED,
                    ));
                }
                col.into()
            }
        }
    }

    fn env_block<'a>(&'a self, l: Look, u: &'a EnvUse, caps: Caps) -> Vec<Element<'a, Msg>> {
        let mut out = vec![said(l, env_line(u, self.model.projects()), theme::TEXT)];
        if !caps.env {
            let kind = mono_agents::secrets::kind_word(u.kind);
            let text = format!("{kind} · {}", u.branches.describe());
            out.push(said(l, text, theme::TEXT_MUTED));
            return out;
        }
        let mut chips: Vec<Element<'_, Msg>> = KINDS
            .into_iter()
            .map(|k| {
                let op = Op::Kind {
                    scope: u.scope.clone(),
                    var: u.var.clone(),
                    kind: k,
                };
                choice(
                    l,
                    mono_agents::secrets::kind_word(k),
                    u.kind == k,
                    msg(model::Msg::Edit(op)),
                )
            })
            .collect();
        let any = u.branches == Branches::Any;
        let default = u.branches == Branches::default_only();
        for (is_any, text, on) in [
            (true, "any branch", any),
            (false, "default branch only", default),
        ] {
            let op = Op::Branches {
                scope: u.scope.clone(),
                var: u.var.clone(),
                any: is_any,
            };
            chips.push(choice(l, text, on, msg(model::Msg::Edit(op))));
        }
        out.push(wrap(chips));
        if !any && !default {
            out.push(said(l, u.branches.describe(), theme::TEXT_MUTED));
        }
        out
    }

    fn edits<'a>(&'a self, l: Look, r: &'a Record, caps: Caps, width: f32) -> Element<'a, Msg> {
        let d = self.model.draft();
        let mut col = column![].spacing(NEAR);
        if caps.set_value {
            col = col.push(label(l, "Replace the value"));
            let typed = field(l, "New value", d.value.expose(), |t| {
                msg(model::Msg::Value(Masked::new(t)))
            })
            .secure(true);
            let go = secondary(
                l,
                "Replace",
                (!d.value.is_empty()).then(|| msg(model::Msg::Edit(Op::SetValue))),
            );
            col = col.push(container(row![typed, go].spacing(GAP)).padding([0.0, PAD]));
        }
        if caps.rename {
            col = col.push(label(l, "Name"));
            let typed = field(l, "New name", &d.rename, |t| msg(model::Msg::RenameText(t)));
            let changed = !d.rename.trim().is_empty()
                && d.rename.trim() != mono_core::domain::secret_logical(&r.name);
            let go = secondary(
                l,
                "Rename",
                changed.then(|| msg(model::Msg::Edit(Op::Rename))),
            );
            col = col.push(container(row![typed, go].spacing(GAP)).padding([0.0, PAD]));
        }
        if caps.approval {
            col = col.push(label(l, "What it is for, for agents"));
            let typed = field(l, "What it is for", &d.note, |t| {
                msg(model::Msg::NoteText(t))
            });
            let changed = d.note.trim() != r.note;
            let go = secondary(
                l,
                "Save",
                changed.then(|| msg(model::Msg::Edit(Op::SaveNote))),
            );
            col = col.push(container(row![typed, go].spacing(GAP)).padding([0.0, PAD]));
        }
        if caps.approval {
            let chips = APPROVALS
                .into_iter()
                .map(|a| {
                    choice(
                        l,
                        mono_agents::secrets::approval_word(a),
                        r.approval == Some(a),
                        msg(model::Msg::Edit(Op::Approval(a))),
                    )
                })
                .collect();
            col = col.push(lead_group(l, "Approval", chips));
        }
        if caps.delivery {
            let chips = Way::ALL
                .into_iter()
                .map(|w| {
                    choice(
                        l,
                        w.word(),
                        Way::of(r.delivery) == Some(w),
                        msg(model::Msg::Edit(Op::Way(w))),
                    )
                })
                .collect();
            col = col.push(lead_group(l, "Delivery", chips));
            if let Some(h) = Way::hint(Way::of(r.delivery)) {
                col = col.push(said(l, h.to_owned(), theme::TEXT_MUTED));
            }
        }
        if caps.approval {
            col = col.push(shell_toggle(l, r.allow_shell));
        }
        if caps.place {
            col = col.push(self.place_pick(l, r, width));
        }
        if caps.approval && self.model.who().is_some() {
            col = col.push(profile_toggle(l, r.profile.is_none(), |v| {
                msg(model::Msg::Edit(Op::EveryProfile(v)))
            }));
        }
        if caps.move_to_vault {
            col = col.push(
                container(secondary(
                    l,
                    "Move to vault",
                    Some(msg(model::Msg::Edit(Op::MoveToVault))),
                ))
                .padding([0.0, PAD]),
            );
        }
        if caps.delete {
            col = col.push(self.delete_row(l, r));
        }
        col.into()
    }

    fn place_pick<'a>(&'a self, l: Look, r: &Record, width: f32) -> Element<'a, Msg> {
        let room = (width - 2.0 * PAD - label_width(l, PROJECTS) - GAP).max(0.0);
        let pick = place_pick_list(l, self.model.projects(), &r.place, room, |id| {
            msg(model::Msg::Edit(Op::Place(id)))
        });
        container(lead(l, PROJECTS, pick))
            .padding([0.0, PAD])
            .into()
    }

    fn delete_row<'a>(&'a self, l: Look, r: &Record) -> Element<'a, Msg> {
        if !self.model.draft().confirm_delete {
            return container(ghost(
                l,
                "Delete…",
                Some(msg(model::Msg::Edit(Op::AskDelete))),
            ))
            .padding([0.0, PAD])
            .into();
        }
        let name = mono_core::domain::secret_logical(&r.name);
        let what = if r.env.is_empty() {
            format!("Delete {name}? Its value and history go with it.")
        } else {
            format!("Delete {name}? Its value, history and session variables go with it.")
        };
        column![
            said(l, what, theme::ERROR),
            container(
                row![
                    secondary(l, "Delete", Some(msg(model::Msg::Edit(Op::ConfirmDelete)))),
                    ghost(l, "Cancel", Some(msg(model::Msg::Edit(Op::CancelDelete)))),
                ]
                .spacing(GAP)
            )
            .padding([0.0, PAD]),
        ]
        .spacing(NEAR)
        .into()
    }

    fn trail_view(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let head = label(l, "Usage");
        let body: Element<'_, Msg> = match &self.model.trail().rows {
            None => container(empty(l, "Reading the history…"))
                .center_y(Length::Fill)
                .into(),
            Some(Err(e)) => container(empty(l, e)).center_y(Length::Fill).into(),
            Some(Ok(rows)) if rows.is_empty() => container(empty(l, "Not used yet"))
                .center_y(Length::Fill)
                .into(),
            Some(Ok(rows)) => self.trail_list.view(
                rows.len(),
                |ix| {
                    let line = cut(
                        &history_line(&rows[ix], self.offset),
                        text_room(width - SCROLLBAR),
                        l.meta(),
                    );
                    container(
                        l.text(line)
                            .size(l.meta())
                            .color(color(theme::TEXT_MUTED))
                            .wrapping(Wrapping::None),
                    )
                    .padding([0.0, PAD])
                    .center_y(l.row_h())
                    .into()
                },
                Msg::Trail,
            ),
        };
        column![head, container(body).height(Length::Fill)].into()
    }

    fn new_pane(&self, l: Look, f: &NewForm, width: f32) -> Element<'_, Msg> {
        let mut col = column![].spacing(NEAR);
        col = col.push(label(l, "Name"));
        col = col.push(
            container(field(l, "Secret name", &f.name, |t| {
                msg(model::Msg::NewName(t))
            }))
            .padding([0.0, PAD]),
        );
        col = col.push(label(l, "Value"));
        col = col.push(
            container(
                field(l, "Secret value", f.value.expose(), |t| {
                    msg(model::Msg::NewValue(Masked::new(t)))
                })
                .secure(true),
            )
            .padding([0.0, PAD]),
        );
        col = col.push(label(l, "What it is for, for agents"));
        col = col.push(
            container(field(l, "What it is for", &f.note, |t| {
                msg(model::Msg::NewNote(t))
            }))
            .padding([0.0, PAD]),
        );
        let room = (width - 2.0 * PAD - label_width(l, PROJECTS) - GAP).max(0.0);
        let pick = place_pick_list(l, self.model.projects(), &f.place, room, |id| {
            msg(model::Msg::NewPlace(id))
        });
        col = col.push(container(lead(l, PROJECTS, pick)).padding([0.0, PAD]));
        if self.model.who().is_some() {
            col = col.push(profile_toggle(l, f.every_profile, |v| {
                msg(model::Msg::NewEveryProfile(v))
            }));
        }
        let approvals = APPROVALS
            .into_iter()
            .map(|a| {
                choice(
                    l,
                    mono_agents::secrets::approval_word(a),
                    f.approval == a,
                    msg(model::Msg::NewApproval(a)),
                )
            })
            .collect();
        col = col.push(lead_group(l, "Approval", approvals));
        let ways = Way::ALL
            .into_iter()
            .map(|w| choice(l, w.word(), f.way == w, msg(model::Msg::NewWay(w))))
            .collect();
        col = col.push(lead_group(l, "Delivery", ways));
        if let Some(h) = Way::hint(Some(f.way)) {
            col = col.push(said(l, h.to_owned(), theme::TEXT_MUTED));
        }
        if f.way == Way::Env {
            let kinds = KINDS
                .into_iter()
                .map(|k| {
                    choice(
                        l,
                        mono_agents::secrets::kind_word(k),
                        f.kind == k,
                        msg(model::Msg::NewKind(k)),
                    )
                })
                .collect();
            col = col.push(lead_group(l, "Kind", kinds));
        }
        let go = primary(l, "Create", f.ready().then(|| msg(model::Msg::NewCreate)));
        let cancel = ghost(l, "Cancel", Some(msg(model::Msg::NewCancel)));
        col = col.push(container(row![go, cancel].spacing(GAP)).padding([0.0, PAD]));
        column![
            Self::head(l, "New secret"),
            crate::kit::scroll::vertical(col.padding(Padding::ZERO.bottom(PAD)))
                .height(Length::Fill)
        ]
        .into()
    }
}
