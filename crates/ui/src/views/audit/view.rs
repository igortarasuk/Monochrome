use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{column, container, responsive, row, space};
use iced::{Element, Length, Padding};
use mono_agents::audit::Hit;

use super::model::{
    self, Actor, Draft, Facts, Matching, Outcome, Pane, Project, SCOPES, Selected, Since,
    meta_parts, scope_label, traffic_line, when,
};
use super::rows::{self, Laid};
use super::rules::{ACTIONS, action_label};
use super::shape::{Section, fit_chips, row_chips, summary_folded};
use super::{AuditView, Msg};
use crate::icons::ui::Ui;
use crate::kit::button::{
    ghost, icon_button, icon_button_small, primary, secondary, small_tool, tool_toggle,
};
use crate::kit::card::card;
use crate::kit::chip::{choice, tag, tag_in, tag_width};
use crate::kit::input::{field, input, input_maybe, select};
use crate::kit::line::{HAIRLINE, hline, vline};
use crate::kit::notice::empty;
use crate::kit::row::{
    GAP, PAD, RowState, SCROLLBAR, fit_meta, list_button, text_room, two_line_text,
};
use crate::kit::section::{GAP as NEAR, label_text, label_width};
use crate::layout::elide_to;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::ui_width;
use crate::widgets::virtual_list::{Port, VirtualList};

pub(crate) const QUERY_ID: &str = "audit-query";
pub(crate) const CLEAR_ID: &str = "audit-clear-path";
pub(crate) const NAV_ID: &str = "audit-nav";
pub(crate) const FILTERS_ID: &str = "audit-filters";
pub(crate) const DETAIL_ID: &str = "audit-detail";
pub(crate) const RULE_ID: &str = "audit-rule";
pub(crate) const RULE_TEXT_ID: &str = "audit-rule-text";
pub(crate) const FULL_ID: &str = "audit-full";
pub(crate) const EXPAND_IDS: [&str; 5] = [
    "audit-expand-top",
    "audit-expand-sent",
    "audit-expand-changed",
    "audit-expand-answer",
    "audit-expand-log",
];
pub(crate) const BLOCK_IDS: [&str; 5] = [
    "audit-block-top",
    "audit-block-sent",
    "audit-block-changed",
    "audit-block-answer",
    "audit-block-log",
];
const NAV_INSET: f32 = PAD / 2.0;
const NAV_AIR: f32 = 0.5;
const SUMMARY_EMS: f32 = 6.0;
const PAIR_EMS: f32 = 16.0;

fn msg(m: model::Msg) -> Msg {
    Msg::Model(m)
}

pub(crate) fn nav_width(l: Look) -> f32 {
    let widest = Section::ALL
        .iter()
        .map(|s| ui_width(s.label(), l.ui))
        .fold(0.0, f32::max);
    (widest + l.ui * NAV_AIR + 2.0 * PAD + 2.0 * NAV_INSET).ceil()
}

pub(crate) fn widths(width: f32, detail: bool) -> (f32, f32) {
    if !detail {
        return (width.max(0.0), 0.0);
    }
    let side = ((width - HAIRLINE) / 2.0).floor().max(0.0);
    ((width - HAIRLINE - side).max(0.0), side)
}

pub(crate) fn pane_title(section: Section, pane: Pane) -> &'static str {
    match (section, pane) {
        (Section::Gateway, Pane::Top) => "Model thinking",
        (_, Pane::Top) => "Why it ran",
        (Section::Gateway, Pane::Sent) => "Text pushed to Claude",
        (_, Pane::Sent) => "Command",
        (_, Pane::Changed) => "Changed",
        (Section::Gateway, Pane::Answer) => "Text pushed to person",
        (_, Pane::Answer) => "Console out",
        (_, Pane::Log) => "Policy log",
    }
}

fn pane_empty(section: Section, pane: Pane) -> &'static str {
    match (section, pane) {
        (Section::Gateway, Pane::Top) => "No thinking in this exchange",
        (_, Pane::Top) => "No response is linked to this call",
        (Section::Gateway, Pane::Sent) => "No request body stored",
        (_, Pane::Sent) => "No call stored",
        (_, Pane::Changed) => "The rules changed nothing",
        (Section::Gateway, Pane::Answer) => "No response stored",
        (_, Pane::Answer) => "No output stored for this call",
        (_, Pane::Log) => "No rule hit",
    }
}

pub(crate) fn pair_side(l: Look, section: Section, pair: [Pane; 2], width: f32) -> bool {
    let half = (width - GAP) / 2.0;
    let title = pair
        .iter()
        .map(|p| label_width(l, pane_title(section, *p)))
        .fold(0.0, f32::max);
    half >= (title + 2.0 * PAD).max(l.mono * PAIR_EMS)
}

pub(super) fn cut(s: &str, room: f32, size: f32) -> String {
    elide_to(s, room, &|t: &str| ui_width(t, size))
}

fn note<'a>(l: Look, s: &str, tone: u32, room: f32) -> Element<'a, Msg> {
    container(
        l.text(cut(s, room, l.meta()))
            .size(l.meta())
            .color(color(tone))
            .wrapping(Wrapping::None),
    )
    .padding([0.0, PAD])
    .center_y(l.row_h())
    .into()
}

fn wrapped<'a>(l: Look, s: String, tone: u32) -> Element<'a, Msg> {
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

fn group<'a>(l: Look, label: &str, chips: Vec<Element<'a, Msg>>) -> Vec<Element<'a, Msg>> {
    let mut it = chips.into_iter();
    let mut out = Vec::new();
    if let Some(first) = it.next() {
        out.push(lead(l, label, first));
    }
    out.extend(it);
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectChoice {
    id: Option<mono_core::domain::RepoId>,
    name: String,
}

impl ProjectChoice {
    pub(crate) fn id(&self) -> Option<mono_core::domain::RepoId> {
        self.id
    }
}

impl std::fmt::Display for ProjectChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

pub(crate) fn project_choices(l: Look, projects: &[Project], room: f32) -> Vec<ProjectChoice> {
    std::iter::once(ProjectChoice {
        id: None,
        name: "Every project".into(),
    })
    .chain(projects.iter().map(|p| ProjectChoice {
        id: Some(p.id),
        name: cut(&p.name, room, l.ui),
    }))
    .collect()
}

impl AuditView {
    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        responsive(move |size| self.page(l, size.width)).into()
    }

    fn page(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let nav_w = nav_width(l);
        let main_w = crate::kit::block::split(l, width, nav_w);
        let full = self
            .model
            .selected()
            .and_then(|s| Some((s, s.full?, s.facts()?)));
        let main = if let Some((s, pane, f)) = full {
            self.full_view(l, s, f, pane)
        } else if self.model.query().section == Section::Rules {
            self.rules_view(l, main_w)
        } else if self.model.query().section == Section::Timeline {
            self.timeline_page(l, main_w)
        } else {
            self.stream_page(l, main_w)
        };
        let body = crate::kit::block::Level::Body;
        row![
            crate::kit::block::block(l, body, self.nav(l))
                .id(NAV_ID)
                .width(nav_w)
                .height(Length::Fill),
            crate::kit::block::block(
                l,
                body,
                container(main)
                    .width(main_w)
                    .height(Length::Fill)
                    .clip(true)
            )
            .width(Length::Fill)
            .height(Length::Fill),
        ]
        .spacing(crate::kit::block::GAP)
        .height(Length::Fill)
        .into()
    }

    fn nav(&self, l: Look) -> Element<'_, Msg> {
        let now = self.model.query().section;
        let rows = Section::ALL.into_iter().map(|s| {
            let state = if s == now {
                RowState::Selected
            } else {
                RowState::Rest
            };
            let tone = if s == now {
                theme::TEXT_STRONG
            } else {
                theme::TEXT
            };
            let label = l
                .text(s.label())
                .color(color(tone))
                .wrapping(Wrapping::None);
            list_button(l, label, state, Some(msg(model::Msg::Section(s))))
        });
        column(rows)
            .spacing(2)
            .padding(Padding::from([PAD, NAV_INSET]))
            .into()
    }

    fn stream_page(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let picked = self.model.selected().is_some();
        let (stream_w, detail_w) = widths(width, picked);
        let mut body = row![
            container(self.stream_view(l, stream_w))
                .width(stream_w)
                .height(Length::Fill)
                .clip(true)
        ];
        if let Some(d) = self.detail_view(l, detail_w) {
            body = body.push(vline(l)).push(
                container(d)
                    .id(DETAIL_ID)
                    .width(detail_w)
                    .height(Length::Fill)
                    .clip(true),
            );
        }
        column![
            container(self.filters(l, width)).id(FILTERS_ID),
            hline(l),
            body.height(Length::Fill)
        ]
        .into()
    }

    fn filters(&self, l: Look, width: f32) -> Element<'_, Msg> {
        const SESSION_EMS: f32 = 8.0;
        const PICK_EMS: f32 = 18.0;
        let m = &self.model;
        let q = m.query();
        let edit = q
            .path
            .is_none()
            .then_some(|t: String| msg(model::Msg::Text(t)));
        let query = input_maybe(
            l,
            QUERY_ID,
            Some(Ui::MagnifyingGlass),
            "Search subjects and payloads",
            &q.text,
            edit,
        );
        let session = field(l, "Session id", &q.session, |t| msg(model::Msg::Session(t)))
            .width(Length::Fixed(l.ui * SESSION_EMS));
        let picks: Vec<model::SessionPick> = std::iter::once(model::SessionPick {
            id: String::new(),
            label: model::ALL_SESSIONS.into(),
            profile: None,
        })
        .chain(m.picks().into_iter().cloned())
        .collect();
        let chosen = picks.iter().find(|p| p.id == q.session.trim()).cloned();
        let pick = select(
            l,
            picks,
            chosen,
            model::ALL_SESSIONS,
            |p: model::SessionPick| msg(model::Msg::Session(p.id)),
        )
        .width(Length::Fixed(l.ui * PICK_EMS));
        let mut col = column![
            container(row![query, pick, session].spacing(GAP))
                .padding(Padding::from([0.0, PAD]).top(PAD))
        ]
        .spacing(NEAR);
        let room = (width - 2.0 * PAD).max(0.0);
        if let Some(path) = &q.path {
            let fit = (room - NEAR - l.chip() - 2.0 * theme::MAX_PAD).max(0.0);
            let label = cut(&format!("Path {path}"), fit, l.meta());
            let clear = icon_button_small(l, Ui::X, Some(msg(model::Msg::ClearPath)));
            col = col.push(
                container(
                    row![tag(l, None, label), container(clear).id(CLEAR_ID)]
                        .spacing(NEAR)
                        .align_y(Vertical::Center),
                )
                .padding([0.0, PAD]),
            );
        }
        let label_room = label_width(l, "Project") + GAP;
        let choices = project_choices(l, m.projects(), (room / 2.0 - label_room).max(0.0));
        let chosen = choices.iter().find(|c| c.id == q.repo).cloned();
        let project = select(l, choices, chosen, "Every project", |c: ProjectChoice| {
            msg(model::Msg::Repo(c.id))
        });
        let mut items = vec![lead(l, "Project", project.into())];
        let actors = Actor::ALL
            .into_iter()
            .map(|a| choice(l, a.label(), q.actor == a, msg(model::Msg::Actor(a))))
            .collect();
        items.extend(group(l, "Actor", actors));
        let kinds = std::iter::once(choice(
            l,
            "Every kind",
            q.kind.is_none(),
            msg(model::Msg::Kind(None)),
        ))
        .chain(q.section.kinds().iter().map(|k| {
            choice(
                l,
                k.as_str(),
                q.kind == Some(*k),
                msg(model::Msg::Kind(Some(*k))),
            )
        }))
        .collect();
        items.extend(group(l, "Kind", kinds));
        let outcomes = Outcome::ALL
            .into_iter()
            .map(|o| choice(l, o.label(), q.outcome == o, msg(model::Msg::Outcome(o))))
            .collect();
        items.extend(group(l, "Outcome", outcomes));
        let since = Since::ALL
            .into_iter()
            .map(|s| choice(l, s.label(), q.since == s, msg(model::Msg::Since(s))))
            .collect();
        items.extend(group(l, "Since", since));
        items.push(choice(l, "Has hits", q.has_hits, msg(model::Msg::HasHits)));
        col.push(wrap(items))
            .padding(Padding::ZERO.bottom(PAD))
            .into()
    }

    fn stream_view(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let m = &self.model;
        let rows = m.rows();
        let label = match m.traffic() {
            Some(Ok(t)) => traffic_line(t),
            Some(Err(e)) => e.clone(),
            None if m.reading() => "Reading…".to_owned(),
            None => format!("{} events · newest first", rows.len()),
        };
        let tip = if m.following() {
            "Following the newest event"
        } else {
            "Follow the newest event"
        };
        let follow = tool_toggle(
            l,
            Ui::ArrowLineUp,
            tip.into(),
            m.following(),
            msg(model::Msg::Follow),
        );
        let room = (width - 2.0 * PAD - l.ctrl() - GAP).max(0.0);
        let bar = row![
            container(
                l.text(cut(&label, room, l.meta()))
                    .size(l.meta())
                    .color(color(theme::TEXT_MUTED))
                    .wrapping(Wrapping::None)
            )
            .width(Length::Fill),
            follow,
        ]
        .spacing(GAP)
        .align_y(Vertical::Center);
        let bar = container(bar).padding([0.0, PAD]).center_y(l.ctrl());
        let body: Element<'_, Msg> = if let Some(e) = m.error() {
            container(empty(l, e)).center_y(Length::Fill).into()
        } else if rows.is_empty() && m.reading() {
            container(empty(l, "Reading the archive…"))
                .center_y(Length::Fill)
                .into()
        } else if rows.is_empty() {
            container(empty(l, "No events match these filters"))
                .center_y(Length::Fill)
                .into()
        } else {
            self.stream.view(
                rows.len(),
                |ix| self.row(l, &rows[ix], width),
                Msg::Scrolled,
            )
        };
        column![bar, hline(l), container(body).height(Length::Fill)].into()
    }

    fn row<'a>(&'a self, l: Look, h: &'a Hit, width: f32) -> Element<'a, Msg> {
        let m = &self.model;
        let selected = m.selected().is_some_and(|s| s.id == h.id);
        let room = text_room(width - SCROLLBAR);
        let project = m.project_name(h.repo.as_deref());
        let fold = m.fold_of(h.id);
        let chips = row_chips(h, project, m.domain());
        let sized: Vec<(f32, bool)> = chips
            .iter()
            .map(|c| (tag_width(l, &c.label, false), c.keep))
            .collect();
        let shown = fit_chips(&sized, room, l.ui * SUMMARY_EMS, GAP);
        let used: f32 = sized
            .iter()
            .zip(&shown)
            .filter(|(_, s)| **s)
            .map(|((w, _), _)| w + GAP)
            .sum();
        let tone = if selected {
            theme::TEXT_STRONG
        } else {
            theme::TEXT
        };
        let mut one = row![
            container(
                l.text(cut(&summary_folded(h, fold), (room - used).max(0.0), l.ui))
                    .color(color(tone))
                    .wrapping(Wrapping::None)
            )
            .width(Length::Fill)
        ]
        .spacing(GAP)
        .align_y(Vertical::Center);
        for (c, show) in chips.into_iter().zip(shown) {
            if show {
                one = one.push(tag_in(l, None, c.label, c.tone));
            }
        }
        let parts = meta_parts(h, project, self.offset);
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let state = if selected {
            RowState::Selected
        } else {
            RowState::Rest
        };
        two_line_text(
            l,
            one.into(),
            fit_meta(l, &parts, room),
            state,
            Some(msg(model::Msg::Press(h.id))),
        )
    }

    pub(super) fn detail_view(&self, l: Look, width: f32) -> Option<Element<'_, Msg>> {
        let s = self.model.selected()?;
        let room = (width - 2.0 * PAD).max(0.0);
        let close = icon_button(l, Ui::X, false, msg(model::Msg::CloseDetail));
        let (title, hit) = match &s.detail {
            None => ("Reading the event…".to_owned(), None),
            Some(Err(e)) => (e.clone(), None),
            Some(Ok(d)) => (format!("{} · {}", d.hit.kind, d.hit.outcome), Some(&d.hit)),
        };
        let title = l
            .text(title)
            .size(l.title())
            .font(iced::Font {
                weight: iced::font::Weight::Semibold,
                ..theme::ui_font()
            })
            .color(color(theme::TEXT_STRONG))
            .wrapping(Wrapping::WordOrGlyph);
        let head = container(
            row![container(title).width(Length::Fill), close]
                .spacing(GAP)
                .align_y(Vertical::Center),
        )
        .padding(Padding::from([0.0, PAD]).top(PAD));
        let mut col = column![head].spacing(NEAR);
        if let Some(h) = hit {
            let parts = self.detail_parts(h);
            let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
            col = col.push(note(l, &fit_meta(l, &parts, room), theme::TEXT_MUTED, room));
            col = col.push(self.actions(l, s));
        }
        if let Some(d) = &s.draft {
            col = col.push(self.rule_card(l, s, d));
        }
        let body: Element<'_, Msg> = match &s.facts {
            None => note(l, "Reading the event's blocks…", theme::TEXT_MUTED, room),
            Some(Err(e)) => wrapped(l, e.clone(), theme::ERROR),
            Some(Ok(f)) => self.blocks(l, s, f, width),
        };
        Some(col.push(container(body).height(Length::Fill)).into())
    }

    fn detail_parts(&self, h: &Hit) -> Vec<String> {
        let m = &self.model;
        let mut parts = vec![
            when(&h.at, self.offset),
            h.session.chars().take(8).collect(),
        ];
        if let Some(p) = m.project_name(h.repo.as_deref()).or(h.repo.as_deref()) {
            parts.push(p.to_owned());
        }
        parts.push(h.actor.clone());
        parts.push(h.source.clone());
        if let Some(r) = &h.policy_rule {
            parts.push(format!("rule {r}"));
        }
        parts
    }

    fn actions<'a>(&'a self, l: Look, s: &'a Selected) -> Element<'a, Msg> {
        let m = &self.model;
        let open = m.session_linked().then(|| msg(model::Msg::OpenSession));
        let make = (s.facts().is_some() && s.draft.is_none()).then(|| msg(model::Msg::MakeRule));
        let mut items = vec![
            secondary(l, "Open session", open),
            secondary(l, "Make a rule", make),
        ];
        if let Some(w) = s.facts().and_then(|f| f.why.as_ref()) {
            let label = if w.inferred {
                "Open the response (inferred)"
            } else {
                "Open the response"
            };
            items.push(ghost(l, label, Some(msg(model::Msg::OpenWhy))));
        }
        if let Some(Ok(Some(c))) = &s.commit {
            let short: String = c.id.chars().take(10).collect();
            let which = if c.of_file {
                "next commit of this file"
            } else {
                "next commit in the repository"
            };
            let tip = format!("Copy {short} ({which}): {}", c.subject);
            items.push(small_tool(
                l,
                Ui::Copy,
                tip,
                Some(msg(model::Msg::CopyCommit)),
            ));
        }
        container(row(items).spacing(GAP).wrap().vertical_spacing(NEAR))
            .padding([0.0, PAD])
            .into()
    }

    fn rule_card<'a>(&'a self, l: Look, s: &'a Selected, d: &'a Draft) -> Element<'a, Msg> {
        let close = icon_button_small(l, Ui::X, Some(msg(model::Msg::CloseRule)));
        let mut col = column![
            row![
                container(label_text(l, "Make a rule")).width(Length::Fill),
                close
            ]
            .align_y(Vertical::Center),
            input(
                l,
                RULE_TEXT_ID,
                None,
                "Text the rule is made from",
                &d.text,
                |t| { msg(model::Msg::RuleText(t)) }
            ),
        ]
        .spacing(NEAR);
        let matching = Matching::ALL
            .into_iter()
            .map(|k| {
                choice(
                    l,
                    k.label(),
                    d.matching == k,
                    msg(model::Msg::RuleMatching(k)),
                )
            })
            .collect::<Vec<_>>();
        col = col.push(row(matching).spacing(GAP).wrap().vertical_spacing(NEAR));
        match d.matching {
            Matching::Pattern => {
                col = col.push(field(l, "Regular expression", &d.pattern, |t| {
                    msg(model::Msg::RulePattern(t))
                }));
            }
            Matching::Secret => {
                col = col.push(field(l, "Vault entry name", &d.secret, |t| {
                    msg(model::Msg::RuleSecret(t))
                }));
            }
            Matching::Literal => {}
        }
        let actions = ACTIONS.into_iter().map(|a| {
            choice(
                l,
                action_label(a),
                d.action == a,
                msg(model::Msg::RuleAction(a)),
            )
        });
        let scopes = SCOPES.into_iter().map(|sc| {
            choice(
                l,
                scope_label(sc),
                d.scope == sc,
                msg(model::Msg::RuleScope(sc)),
            )
        });
        col = col.push(
            row(actions.chain(scopes))
                .spacing(GAP)
                .wrap()
                .vertical_spacing(NEAR),
        );
        let (said, tone) = match &d.preview {
            None => ("Counting what it finds here…".to_owned(), theme::TEXT_MUTED),
            Some(Ok(n)) => (format!("Finds {n} spans in this event"), theme::TEXT_MUTED),
            Some(Err(e)) => (e.clone(), theme::ERROR),
        };
        col = col.push(
            l.text(said)
                .size(l.meta())
                .color(color(tone))
                .wrapping(Wrapping::WordOrGlyph),
        );
        let target = self.model.target();
        let ready = target.is_ok() && matches!(d.preview, Some(Ok(_))) && !d.saving;
        let save = ready.then(|| msg(model::Msg::SaveRule));
        col = col.push(
            row![
                primary(l, "Save rule", save),
                ghost(l, "Cancel", Some(msg(model::Msg::CloseRule)))
            ]
            .spacing(GAP),
        );
        let result = match (&d.saved, &target) {
            (Some(Ok(t)), _) => Some((t.clone(), theme::ADDED)),
            (Some(Err(e)), _) | (None, Err(e)) => Some((e.clone(), theme::ERROR)),
            (None, Ok(_)) => None,
        };
        if let Some((t, tone)) = result.filter(|_| s.facts().is_some()) {
            col = col.push(
                l.text(t)
                    .size(l.meta())
                    .color(color(tone))
                    .wrapping(Wrapping::WordOrGlyph),
            );
        }
        container(card(l, col))
            .id(RULE_ID)
            .padding([0.0, PAD])
            .into()
    }

    fn blocks<'a>(
        &'a self,
        l: Look,
        s: &'a Selected,
        f: &'a Facts,
        width: f32,
    ) -> Element<'a, Msg> {
        let inner = (width - 2.0 * PAD).max(0.0);
        let pair = |a: Pane, b: Pane| -> Element<'a, Msg> {
            let (x, y) = (self.block(l, s, f, a), self.block(l, s, f, b));
            if pair_side(l, f.section, [a, b], inner) {
                row![x, y].spacing(GAP).height(Length::Fill).into()
            } else {
                column![x, y].spacing(NEAR).height(Length::Fill).into()
            }
        };
        column![
            container(self.block(l, s, f, Pane::Top)).height(Length::FillPortion(1)),
            container(pair(Pane::Sent, Pane::Changed)).height(Length::FillPortion(2)),
            container(pair(Pane::Answer, Pane::Log)).height(Length::FillPortion(2)),
        ]
        .spacing(NEAR)
        .padding(Padding::from([0.0, PAD]).bottom(PAD))
        .into()
    }

    fn block_head<'a>(
        l: Look,
        f: &Facts,
        pane: Pane,
        tool: Option<Element<'a, Msg>>,
    ) -> Element<'a, Msg> {
        let mut head =
            row![container(label_text(l, pane_title(f.section, pane))).center_y(l.row_h())]
                .spacing(GAP)
                .align_y(Vertical::Center);
        if let Some(note) = f.doc(pane).note {
            head = head.push(
                l.text(note)
                    .size(l.meta())
                    .color(color(theme::TEXT_FAINT))
                    .wrapping(Wrapping::None),
            );
        }
        head = head.push(space().width(Length::Fill));
        if let Some(t) = tool {
            head = head.push(t);
        }
        container(head).height(l.row_h()).into()
    }

    fn block_rows<'a>(
        l: Look,
        s: &'a Selected,
        f: &'a Facts,
        pane: Pane,
        list: &'a VirtualList,
        laid: &'a Laid,
        scrolled: impl Fn(Port) -> Msg + 'a,
    ) -> Element<'a, Msg> {
        if f.doc(pane).rows.is_empty() {
            return l
                .text(pane_empty(f.section, pane))
                .size(l.meta())
                .color(color(theme::TEXT_FAINT))
                .wrapping(Wrapping::WordOrGlyph)
                .into();
        }
        list.view_sparse(
            laid.shown.len(),
            &laid.extra,
            move |pos, _| rows::shown_row(l, s, f, laid, pane, pos),
            scrolled,
        )
    }

    fn block<'a>(&'a self, l: Look, s: &'a Selected, f: &'a Facts, pane: Pane) -> Element<'a, Msg> {
        let ix = pane.ix();
        let expand = (!f.doc(pane).rows.is_empty()).then(|| {
            let tool = small_tool(
                l,
                Ui::ArrowsOutSimple,
                "Expand to full screen".into(),
                Some(msg(model::Msg::Expand { id: s.id, pane })),
            );
            container(tool).id(EXPAND_IDS[ix]).into()
        });
        let body = Self::block_rows(l, s, f, pane, &self.panes[ix], &self.laid[ix], move |p| {
            Msg::Pane(ix, p)
        });
        container(column![
            Self::block_head(l, f, pane, expand),
            container(card(l, body)).height(Length::Fill)
        ])
        .id(BLOCK_IDS[ix])
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    fn full_view<'a>(
        &'a self,
        l: Look,
        s: &'a Selected,
        f: &'a Facts,
        pane: Pane,
    ) -> Element<'a, Msg> {
        let close = small_tool(
            l,
            Ui::ArrowsInSimple,
            "Close full screen (Esc)".into(),
            Some(msg(model::Msg::Shrink)),
        );
        let body = Self::block_rows(l, s, f, pane, &self.full_list, &self.full_laid, Msg::Full);
        container(
            column![
                Self::block_head(l, f, pane, Some(close)),
                container(card(l, body)).height(Length::Fill)
            ]
            .spacing(NEAR),
        )
        .id(FULL_ID)
        .padding(PAD)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }
}
