use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{checkbox, column, container, row, tooltip};
use iced::{Element, Length, Padding};

use mono_core::redact::Action;

use super::model;
use super::rules::{self, ACTIONS, Matcher, action_label, match_text};
use super::view::{project_choices, widths};
use super::{AuditView, Msg};
use crate::icons::ui::Ui;
use crate::kit::button::{ghost, primary, small_tool, with_tip};
use crate::kit::chip::{choice, tag_in, tag_width};
use crate::kit::input::{check_style, field, input, select};
use crate::kit::line::{hline, vline};
use crate::kit::notice::empty;
use crate::kit::row::{GAP, PAD, RowState, SCROLLBAR, fit_meta, text_room, two_line_text};
use crate::kit::section::{GAP as NEAR, label_text, label_width, section_label};
use crate::layout::elide_to;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::ui_width;

pub(crate) const REMASK_NOTE: &str = "Masks the stored audit payloads and the transcripts \
     of ended sessions again with today's built-in rules; masked text stays masked.";

pub(crate) const PINNED: &str = "always first";

pub(crate) const RESTORE_TIP: &str = "Restore the built-in as shipped";

pub(crate) const REFUSED: &str = "refused";

pub(crate) const TEST_ID: &str = "audit-rules-test";
pub(crate) const RULE_NAME_ID: &str = "audit-rules-name";

fn msg(m: rules::Msg) -> Msg {
    Msg::Model(model::Msg::Rules(m))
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

fn tipped<'a>(l: Look, face: Element<'a, Msg>, tip: &str) -> Element<'a, Msg> {
    with_tip(l, face, tip.into(), tooltip::Position::Bottom)
}

fn wrap(items: Vec<Element<'_, Msg>>) -> Element<'_, Msg> {
    container(row(items).spacing(GAP).wrap().vertical_spacing(NEAR))
        .padding([0.0, PAD])
        .into()
}

impl AuditView {
    pub(super) fn rules_view(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let (list_w, form_w) = widths(width, true);
        row![
            container(self.rules_list(l, list_w))
                .width(list_w)
                .height(Length::Fill)
                .clip(true),
            vline(l),
            container(self.rules_form(l, form_w))
                .width(form_w)
                .height(Length::Fill)
                .clip(true),
        ]
        .into()
    }

    fn rules_list(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let page = self.model.rules();
        let label = "Rules for";
        let room = (width - 2.0 * PAD - label_width(l, label) - GAP).max(0.0);
        let choices = project_choices(l, self.model.projects(), room);
        let chosen = choices.iter().find(|c| c.id() == page.scope()).cloned();
        let pick = select(
            l,
            choices,
            chosen,
            "Every project",
            |c: super::view::ProjectChoice| msg(rules::Msg::Scope(c.id())),
        );
        let bar = row![container(label_text(l, label)).center_y(l.ctrl()), pick]
            .spacing(GAP)
            .align_y(Vertical::Center);
        let which = match (page.scope(), page.own()) {
            (None, _) => "The global list: every project's sessions read it",
            (Some(_), true) => {
                "This project's rules first, then the global list; only its own change here"
            }
            (Some(_), false) => "The global list; a rule added here is this project's own",
        };
        let rules = page.rules();
        let body: Element<'_, Msg> = match page.loaded() {
            None => container(empty(l, "Reading the rules…"))
                .center_y(Length::Fill)
                .into(),
            Some(Err(e)) => container(empty(l, e)).center_y(Length::Fill).into(),
            Some(Ok(())) => self.rules_list.view(
                rules.len(),
                |row| self.rule_row(l, page.shown(row), width),
                Msg::RulesScrolled,
            ),
        };
        let mut col = column![
            container(bar).padding(Padding::from([0.0, PAD]).top(PAD)),
            said(l, which.into(), theme::TEXT_MUTED),
        ];
        if !page.faults().is_empty() {
            let ids: Vec<&str> = page.faults().iter().map(|m| m.error.id.as_str()).collect();
            let refused = format!("{}: {}", rules::FAULTY, ids.join(", "));
            col = col.push(said(l, refused, theme::ERROR));
        }
        col.push(hline(l))
            .push(container(body).height(Length::Fill))
            .spacing(NEAR)
            .into()
    }

    fn rule_row(&self, l: Look, ix: usize, width: f32) -> Element<'_, Msg> {
        let page = self.model.rules();
        let r = &page.rules()[ix];
        let own = page.own_rule(ix);
        let editable = page.editable(ix);
        let editing = page.form().editing.as_deref() == Some(r.id.as_str());
        let room = text_room(width - SCROLLBAR);
        let switch = checkbox(r.enabled)
            .on_toggle_maybe(editable.then_some(move |_| msg(rules::Msg::Toggle(ix))))
            .style(move |_, status| check_style(l, status));
        let action = action_label(r.action);
        let scope = rules::RulesPage::scope_label(r.scope);
        let mut tail = vec![
            tag_in(
                l,
                None,
                action,
                super::shape::action_tone(r.action.as_str()),
            ),
            tag_in(l, None, scope, theme::TEXT_MUTED),
        ];
        let mut used =
            tag_width(l, action, false) + tag_width(l, scope, false) + 3.0 * GAP + l.icon();
        let moves = [
            (Ui::CaretUp, "Move up", rules::Msg::Up(ix)),
            (Ui::CaretDown, "Move down", rules::Msg::Down(ix)),
        ];
        let tools = page
            .movable(ix)
            .then_some(moves)
            .into_iter()
            .flatten()
            .chain(own.then_some((Ui::Trash, "Remove", rules::Msg::Remove(ix))))
            .chain(page.restorable(ix).then_some((
                Ui::ArrowCounterClockwise,
                RESTORE_TIP,
                rules::Msg::Restore(ix),
            )));
        if let Some(why) = page.fault(ix) {
            let mark = tag_in(l, Some(Ui::Warning), REFUSED, theme::ERROR);
            tail.insert(0, tipped(l, mark, why));
            used += tag_width(l, REFUSED, true) + GAP;
        }
        for (icon, tip, m) in tools {
            tail.push(small_tool(l, icon, tip.into(), Some(msg(m))));
            used += l.chip() + GAP;
        }
        let tone = if editing {
            theme::TEXT_STRONG
        } else {
            theme::TEXT
        };
        let id = elide_to(&r.id, (room - used).max(0.0), &|t: &str| ui_width(t, l.ui));
        let mut one = row![
            switch,
            container(l.text(id).color(color(tone)).wrapping(Wrapping::None)).width(Length::Fill)
        ]
        .spacing(GAP)
        .align_y(Vertical::Center);
        for t in tail {
            one = one.push(t);
        }
        let kind = match (own, r.is_builtin()) {
            (true, _) => "yours",
            (false, true) => "built-in",
            (false, false) => "every project",
        };
        let shown = match_text(r);
        let meta = match (page.fault(ix), page.pinned(ix)) {
            (Some(why), _) => fit_meta(l, &[why, shown.as_str(), kind], room),
            (None, true) => fit_meta(l, &[PINNED, shown.as_str(), kind], room),
            (None, false) => fit_meta(l, &[shown.as_str(), kind], room),
        };
        let state = if editing {
            RowState::Selected
        } else {
            RowState::Rest
        };
        let press = own.then(|| msg(rules::Msg::Edit(ix)));
        two_line_text(l, one.into(), meta, state, press)
    }

    fn rules_form(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let page = self.model.rules();
        let f = page.form();
        let title = match &f.editing {
            Some(id) => format!("Edit {id}"),
            None => "Add a rule".into(),
        };
        let matchers = Matcher::ALL
            .into_iter()
            .map(|k| {
                let tip = match k {
                    Matcher::Pattern => "Match text by a regular expression",
                    Matcher::Secret => "Match one vault entry's value, by its name",
                };
                let chip = choice(l, k.label(), f.matcher == k, msg(rules::Msg::Matcher(k)));
                tipped(l, chip, tip)
            })
            .collect::<Vec<_>>();
        let actions = ACTIONS
            .into_iter()
            .map(|a| {
                let tip = match a {
                    Action::Mask => "Replace the match with stars",
                    Action::Deny => "Mask the match and refuse the request",
                    Action::Allow => "Keep the match; no later rule sees it",
                };
                let chip = choice(
                    l,
                    action_label(a),
                    f.action == a,
                    msg(rules::Msg::Action(a)),
                );
                tipped(l, chip, tip)
            })
            .collect::<Vec<_>>();
        let (hint, value_tip) = match f.matcher {
            Matcher::Pattern => (
                "e.g. acme-token-[0-9a-f]{32}",
                "A regular expression; the text is searched for it",
            ),
            Matcher::Secret => (
                "e.g. ACME_DB_PASSWORD",
                "The name of a vault entry; its value is masked",
            ),
        };
        let mut col = column![
            section_label(l, &title, None),
            container(tipped(
                l,
                input(
                    l,
                    RULE_NAME_ID,
                    None,
                    "Rule id, e.g. acme-token",
                    &f.id,
                    |t| { msg(rules::Msg::Id(t)) }
                ),
                "A short unique name; it shows in the list and the policy log",
            ))
            .padding([0.0, PAD]),
            wrap(matchers),
            container(tipped(
                l,
                field(l, hint, &f.value, |t| msg(rules::Msg::Value(t))).into(),
                value_tip,
            ))
            .padding([0.0, PAD]),
            wrap(actions),
            container(
                row![
                    tipped(
                        l,
                        primary(l, "Save", Some(msg(rules::Msg::Save))),
                        "Validate and add the rule at the top of the list"
                    ),
                    tipped(
                        l,
                        ghost(l, "Clear", Some(msg(rules::Msg::Clear))),
                        "Empty the form"
                    )
                ]
                .spacing(GAP)
            )
            .padding([0.0, PAD]),
        ]
        .spacing(NEAR);
        match page.status() {
            Some(Ok(t)) => col = col.push(said(l, t.clone(), theme::ADDED)),
            Some(Err(e)) => col = col.push(said(l, e.clone(), theme::ERROR)),
            None => {}
        }
        let examples = rules::EXAMPLES
            .into_iter()
            .map(|(label, text, rule)| {
                let chip = choice(
                    l,
                    label,
                    page.test() == text,
                    msg(rules::Msg::Test(text.into())),
                );
                tipped(l, chip, &format!("Fills the box; rule {rule} hits it"))
            })
            .collect::<Vec<_>>();
        col = col
            .push(section_label(l, "Test a string", None))
            .push(said(l, rules::TEST_NOTE.into(), theme::TEXT_MUTED))
            .push(wrap(examples))
            .push(
                container(tipped(
                    l,
                    input(
                        l,
                        TEST_ID,
                        None,
                        "Text to run through the rules",
                        page.test(),
                        |t| msg(rules::Msg::Test(t)),
                    ),
                    "Runs on this scope's rules; nothing is logged or saved",
                ))
                .padding([0.0, PAD]),
            );
        col = col.push(said(l, rules::VAULT_NOTE.into(), theme::TEXT_MUTED));
        col = col
            .push(section_label(l, "Archive", None))
            .push(said(l, REMASK_NOTE.into(), theme::TEXT_MUTED))
            .push(
                container(ghost(
                    l,
                    if page.remasking() {
                        "Re-masking…"
                    } else {
                        "Re-mask archive"
                    },
                    (!page.remasking()).then(|| msg(rules::Msg::Remask)),
                ))
                .padding([0.0, PAD]),
            );
        match page.remasked() {
            Some(Ok(t)) => col = col.push(said(l, t.clone(), theme::ADDED)),
            Some(Err(e)) => col = col.push(said(l, e.clone(), theme::ERROR)),
            None => {}
        }
        let mut hits = None;
        let mut tested = "";
        match page.tested() {
            Some(Ok(t)) => {
                tested = t.text.as_str();
                col = col.push(
                    container(
                        l.text(t.text.clone())
                            .font(theme::mono_font())
                            .size(l.mono)
                            .color(color(theme::TEXT))
                            .wrapping(Wrapping::WordOrGlyph),
                    )
                    .padding([0.0, PAD]),
                );
                if t.hits.is_empty() {
                    col = col.push(said(l, rules::NO_HIT.into(), theme::TEXT_MUTED));
                } else {
                    hits = Some(&t.hits);
                }
                if let Some(rule) = &t.denied {
                    let refused = format!("Refused by rule {rule}");
                    col = col.push(said(l, refused, theme::ERROR));
                }
            }
            Some(Err(e)) => col = col.push(said(l, e.clone(), theme::ERROR)),
            None => {}
        }
        let top = crate::kit::scroll::vertical(col.padding(Padding::ZERO.bottom(PAD)))
            .height(Length::FillPortion(3));
        let Some(hits) = hits else {
            return top.height(Length::Fill).into();
        };
        let list = self.hits_list.view(
            hits.len(),
            |ix| {
                let h = &hits[ix];
                let line = elide_to(
                    &rules::hit_line(h, tested),
                    text_room(width - SCROLLBAR),
                    &|t: &str| ui_width(t, l.ui),
                );
                container(
                    l.text(line)
                        .size(l.meta())
                        .color(color(h.tone()))
                        .wrapping(Wrapping::None),
                )
                .padding([0.0, PAD])
                .center_y(l.row_h())
                .into()
            },
            Msg::HitsScrolled,
        );
        column![
            top,
            hline(l),
            container(list).height(Length::FillPortion(2))
        ]
        .into()
    }
}
