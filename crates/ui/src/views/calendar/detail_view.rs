use std::fmt;

use iced::alignment::Vertical;
use iced::keyboard::{Key, key::Named};
use iced::widget::text::{Span, Wrapping};
use iced::widget::text_editor::{Binding, KeyPress};
use iced::widget::{column, container, rich_text, row, space, span};
use iced::{Element, Font, Length, Padding};
use mono_agents::linear::sprint::Comment;
use mono_core::rules::planning::{delta, hours_label};
use mono_core::rules::sprint::{SprintIssue, WorkflowState, format_date};
use time::OffsetDateTime;

use super::model::detail::{
    PlaceChoice, ProjectChoice, ReplyTo, can_close, can_take, closing_hint, due_text,
    labels_to_add, thread,
};
use super::model::doc::SprintDoc;
use super::model::{CLOSING_ID, COMMENT_ID, Msg as ModelMsg, NO_COMMENT};
use super::size::{PAD, ROW_GAP, label_color};
use super::view::{
    LabelChoice, Pane, copy_button, ident, is_local, meta, problem_tone, refused, sp, state_tag,
    strong_font,
};
use super::{CalendarView, Msg};
use crate::icons::ui::{self as icons, Ui};
use crate::kit::button::{ghost, primary, secondary, small_tool};
use crate::kit::card::card;
use crate::kit::chip::{tag_dot, tag_in};
use crate::kit::input::{area, field, select};
use crate::kit::line::hline;
use crate::kit::notice::empty;
use crate::kit::row::{RowState, list_row};
use crate::kit::section::section_label;
use crate::theme::{self, Look, color};

static REPLY_HINT: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| crate::keymap::keys("Write a reply (Ctrl+Enter)"));
static COMMENT_HINT: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| crate::keymap::keys("Leave a comment (Ctrl+Enter)"));

#[derive(Clone, Debug, PartialEq, Eq)]
struct StateChoice {
    id: String,
    name: String,
}

impl fmt::Display for StateChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

fn choice(s: &WorkflowState) -> StateChoice {
    StateChoice {
        id: s.id.clone(),
        name: s.name.clone(),
    }
}

pub(super) fn ago(now: OffsetDateTime, then: OffsetDateTime) -> String {
    let d = now - then;
    if d.whole_hours() < 1 {
        format!("{} min ago", d.whole_minutes().max(0))
    } else if d.whole_days() < 1 {
        format!("{} h ago", d.whole_hours())
    } else {
        format!("{} d ago", d.whole_days())
    }
}

fn comment_keys(kp: KeyPress) -> Option<Binding<Msg>> {
    if !matches!(kp.status, iced::widget::text_editor::Status::Focused { .. }) {
        return None;
    }
    if kp.modifiers.command() && matches!(kp.key, Key::Named(Named::Enter)) {
        return Some(Binding::Custom(sp(ModelMsg::CommentSubmit)));
    }
    Binding::from_key_press(kp)
}

fn caption<'a>(l: Look, s: &str) -> Element<'a, Msg> {
    container(meta(l, s.to_owned(), theme::TEXT_MUTED))
        .width(l.ui * 3.5)
        .clip(true)
        .into()
}

fn input<'a>(
    l: Look,
    hint: &str,
    value: &str,
    on: Option<fn(String) -> ModelMsg>,
) -> iced::widget::TextInput<'a, Msg> {
    let edit = on.map(|f| move |t: String| sp(f(t)));
    field(l, hint, value, |_| sp(ModelMsg::Dismiss)).on_input_maybe(edit)
}

fn controls(cells: Vec<Element<'_, Msg>>) -> Element<'_, Msg> {
    row(cells)
        .spacing(ROW_GAP)
        .align_y(Vertical::Center)
        .wrap()
        .vertical_spacing(ROW_GAP)
        .into()
}

fn note<'a>(l: Look, s: String, tone: u32) -> Element<'a, Msg> {
    l.text(s)
        .size(l.meta())
        .color(color(tone))
        .wrapping(Wrapping::WordOrGlyph)
        .into()
}

impl CalendarView {
    pub(super) fn panel<'a>(
        &'a self,
        l: Look,
        doc: &'a SprintDoc,
        issue: &'a SprintIssue,
    ) -> Element<'a, Msg> {
        let m = &self.model;
        let mut col = column![self.status_block(l, doc, issue), hline(l)].spacing(PAD);
        col = col.push(self.time_block(l, issue));
        let entries = m
            .hours
            .get()
            .map(|h| h.entries_of(&issue.id))
            .unwrap_or_default();
        if !entries.is_empty() {
            let list = &self.lists.entries;
            let busy = m.busy.is_some();
            let view = list.view(
                entries.len(),
                move |i| {
                    let e = entries[i];
                    let del = (!busy).then(|| sp(ModelMsg::EntryDelete(e.id)));
                    let cells = row![
                        meta(l, format_date(e.day), theme::TEXT_MUTED),
                        meta(l, hours_label(e.hours), theme::ADDED),
                        container(meta(l, e.note.clone(), theme::TEXT))
                            .width(Length::Fill)
                            .clip(true),
                        small_tool(l, Ui::Trash, "Delete this entry".into(), del),
                    ]
                    .spacing(PAD)
                    .align_y(Vertical::Center);
                    list_row(l, cells, RowState::Rest)
                },
                |v| Msg::Scrolled(Pane::Entries, v),
            );
            col = col
                .push(section_label(l, "Time entries", None))
                .push(container(view).height(Length::FillPortion(1)));
        }
        col = col.push(hline(l));
        col = col.push(
            crate::kit::scroll::vertical(self.body_block(l, doc, issue))
                .height(Length::FillPortion(3))
                .width(Length::Fill),
        );
        container(col.height(Length::Fill))
            .padding(PAD)
            .height(Length::Fill)
            .clip(true)
            .into()
    }

    fn status_block<'a>(
        &'a self,
        l: Look,
        doc: &'a SprintDoc,
        issue: &'a SprintIssue,
    ) -> Element<'a, Msg> {
        let m = &self.model;
        let busy = m.busy.is_some();
        let d = &m.drafts;
        let mut top = row![
            ident(l, &issue.identifier),
            copy_button(l, &issue.identifier),
            state_tag(l, issue.state_type, &issue.state_name),
        ]
        .spacing(ROW_GAP)
        .height(l.chip())
        .align_y(Vertical::Center);
        if let Some(e) = issue.estimate {
            top = top.push(tag_in(l, None, format!("{e}h"), theme::TEXT_MUTED));
        }
        if busy {
            top = top.push(meta(l, "Saving…", theme::TEXT_MUTED));
        }
        let due = due_text(d, issue);
        let due_box = input(
            l,
            "YYYY-MM-DD",
            &due,
            (!busy).then_some(ModelMsg::DueEdited as fn(String) -> ModelMsg),
        )
        .width(l.ui * 8.0)
        .on_submit(sp(ModelMsg::DueSubmit));
        let states: Vec<StateChoice> = doc.states.iter().map(choice).collect();
        let current = doc
            .states
            .iter()
            .find(|s| s.name == issue.state_name && s.kind == issue.state_type)
            .map(choice);
        let picker = select(l, states, current, &issue.state_name, |c: StateChoice| {
            sp(ModelMsg::StatusPicked(c.id))
        });
        let saving = || busy.then(|| "saving the last change".to_owned());
        let mut cells: Vec<Element<'a, Msg>> =
            vec![caption(l, "Due"), due_box.into(), picker.into()];
        if can_take(doc, issue) {
            let press = (!busy).then(|| sp(ModelMsg::TakeInWork));
            cells.push(refused(l, secondary(l, "Take in work", press), saving()));
        }
        if can_close(doc, issue, d) {
            let press = (!busy).then(|| sp(ModelMsg::CloseOpen));
            cells.push(refused(l, secondary(l, "Close", press), saving()));
        }
        let close = small_tool(l, Ui::X, "Close (Esc)".into(), Some(sp(ModelMsg::Deselect)));
        let head = row![container(top).clip(true).width(Length::Fill), close]
            .spacing(ROW_GAP)
            .align_y(Vertical::Center);
        let mut col = column![head, controls(cells)].spacing(PAD);
        if !doc.labels.is_empty() {
            col = col.push(self.labels_block(l, doc, issue));
        }
        if d.closing.is_some() {
            col = col.push(self.closing_form(l, issue));
        }
        if let Some(e) = &d.error {
            col = col.push(note(l, e.clone(), theme::ERROR));
        }
        let problems = doc.problems_of(&issue.id);
        if !problems.is_empty() {
            col = col.push(section_label(l, "Problems", None));
        }
        for p in problems {
            col = col.push(
                row![
                    icons::bare(Ui::Warning, l.icon_sm()).color(color(problem_tone(p))),
                    note(l, format!("{} — {}", p.label, p.hint), theme::TEXT),
                ]
                .spacing(ROW_GAP),
            );
        }
        col.into()
    }

    fn labels_block<'a>(
        &'a self,
        l: Look,
        doc: &'a SprintDoc,
        issue: &'a SprintIssue,
    ) -> Element<'a, Msg> {
        let busy = self.model.busy.is_some();
        let mut cells: Vec<Element<'a, Msg>> = Vec::new();
        let chosen = doc.labels_of(issue);
        if chosen.is_empty() {
            cells.push(tag_in(l, None, "no label", theme::MODIFIED));
        }
        for label in chosen {
            let remove = (!busy).then(|| sp(ModelMsg::LabelRemove(label.id.clone())));
            let mark = label_color(label.color.as_deref());
            cells.push(
                row![
                    tag_dot(l, mark, label.name.clone(), theme::TEXT),
                    small_tool(l, Ui::X, format!("Remove {}", label.name), remove),
                ]
                .align_y(Vertical::Center)
                .into(),
            );
        }
        let free: Vec<LabelChoice> = labels_to_add(doc, issue)
            .into_iter()
            .map(|x| LabelChoice {
                id: x.id.clone(),
                name: x.name.clone(),
            })
            .collect();
        cells.push(
            select(l, free, None::<LabelChoice>, "+ label", |c: LabelChoice| {
                sp(ModelMsg::LabelAdd(c.id))
            })
            .into(),
        );
        column![section_label(l, "Labels", None), controls(cells)]
            .spacing(ROW_GAP)
            .into()
    }

    fn closing_form<'a>(&'a self, l: Look, issue: &'a SprintIssue) -> Element<'a, Msg> {
        let m = &self.model;
        let blank = m
            .drafts
            .closing
            .as_deref()
            .is_none_or(|c| c.trim().is_empty());
        let busy = m.busy.is_some();
        let editor = area(
            l,
            &self.closing,
            "What was done, decisions made, what remains (if anything).",
            3.0,
        )
        .id(CLOSING_ID)
        .on_action(Msg::Closing);
        let why = if busy {
            Some("saving the last change".to_owned())
        } else {
            blank.then(|| NO_COMMENT.to_owned())
        };
        let press = why.is_none().then(|| sp(ModelMsg::CloseSubmit));
        let close = refused(
            l,
            secondary(l, format!("Close {}", issue.identifier), press),
            why,
        );
        column![
            section_label(l, "Closure comment", None),
            card(l, editor),
            row![
                container(note(l, closing_hint(issue).to_owned(), theme::TEXT_MUTED))
                    .width(Length::Fill),
                ghost(l, "Cancel", Some(sp(ModelMsg::CloseCancel))),
                close,
            ]
            .spacing(ROW_GAP)
            .align_y(Vertical::Center),
        ]
        .spacing(ROW_GAP)
        .into()
    }

    fn time_block<'a>(&'a self, l: Look, issue: &'a SprintIssue) -> Element<'a, Msg> {
        let m = &self.model;
        let d = &m.drafts;
        let Some(fig) = m.figures() else {
            return column![
                section_label(l, "Time", None),
                empty(l, "reading the hours…")
            ]
            .into();
        };
        let p = fig.planned(&issue.id);
        let spent = fig.spent(&issue.id);
        let busy = m.time_busy;
        let plan_text = p.hours.map_or_else(|| "—".to_owned(), hours_label);
        let spans: Vec<Span<'_, (), Font>> = vec![
            span(hours_label(spent)).color(color(theme::ADDED)),
            span(" spent of ").color(color(theme::TEXT_MUTED)),
            span(plan_text).color(color(theme::ACCENT)),
        ];
        let mut sum = row![
            rich_text(spans)
                .size(l.meta())
                .font(theme::ui_font())
                .wrapping(Wrapping::None)
        ]
        .spacing(ROW_GAP)
        .align_y(Vertical::Center);
        if let Some(x) = p.hours.and_then(|plan| delta(spent, plan)) {
            sum = sum.push(if x > 0.0 {
                tag_in(l, None, format!("+{} over", hours_label(x)), theme::REMOVED)
            } else {
                tag_in(l, None, format!("{} left", hours_label(-x)), theme::ADDED)
            });
        }
        let writing = || busy.then(|| "writing the last change".to_owned());
        let save = (!busy).then(|| sp(ModelMsg::PlanSave));
        let mut plan: Vec<Element<'a, Msg>> = vec![
            caption(l, "Plan"),
            input(l, "hours", &d.plan, Some(ModelMsg::PlanEdited))
                .width(l.ui * 5.0)
                .on_submit(sp(ModelMsg::PlanSave))
                .into(),
            refused(l, secondary(l, "Save", save), writing()),
            meta(l, p.source.caption(), theme::TEXT_MUTED).into(),
        ];
        if is_local(p.source) {
            let reset = (!busy).then(|| sp(ModelMsg::PlanReset));
            plan.push(refused(l, ghost(l, "reset", reset), writing()));
        }
        let quick = |h: f64| {
            let press = (!busy).then(|| sp(ModelMsg::Quick(h)));
            refused(
                l,
                secondary(l, format!("+{}", hours_label(h)), press),
                writing(),
            )
        };
        let log_day: Vec<Element<'a, Msg>> = vec![
            caption(l, "Log"),
            input(l, "YYYY-MM-DD", &d.log_day, Some(ModelMsg::LogDayEdited))
                .width(l.ui * 8.0)
                .into(),
            quick(0.5),
            quick(1.0),
            quick(2.0),
        ];
        let typed = !d.log_hours.trim().is_empty();
        let log_why = if busy {
            writing()
        } else {
            (!typed).then(|| "type the hours first".to_owned())
        };
        let log_press = log_why.is_none().then(|| sp(ModelMsg::LogSubmit));
        let log_row: Vec<Element<'a, Msg>> = vec![
            caption(l, ""),
            input(l, "1.5", &d.log_hours, Some(ModelMsg::LogHoursEdited))
                .width(l.ui * 4.0)
                .into(),
            input(
                l,
                "What was done (optional)",
                &d.log_note,
                Some(ModelMsg::LogNoteEdited),
            )
            .width(Length::Fill)
            .on_submit(sp(ModelMsg::LogSubmit))
            .into(),
            refused(l, secondary(l, "Log", log_press), log_why),
        ];
        let mut col = column![
            section_label(l, "Time", Some(sum.into())),
            controls(plan),
            controls(log_day),
            row(log_row).spacing(ROW_GAP).align_y(Vertical::Center),
        ]
        .spacing(ROW_GAP);
        if let Some(e) = &d.time_error {
            col = col.push(note(l, e.clone(), theme::ERROR));
        }
        col.into()
    }

    fn body_block<'a>(
        &'a self,
        l: Look,
        doc: &'a SprintDoc,
        issue: &'a SprintIssue,
    ) -> Element<'a, Msg> {
        let m = &self.model;
        let link = (!issue.url.is_empty()).then(|| sp(ModelMsg::OpenInLinear));
        let no_link = link.is_none().then(|| "this issue has no link".to_owned());
        let open = refused(l, ghost(l, "Open in Linear", link), no_link);
        let identity = row![
            meta(l, "Linear · Issue", theme::TEXT_MUTED),
            meta(l, issue.identifier.clone(), theme::TEXT),
            state_tag(l, issue.state_type, &issue.state_name),
            meta(l, doc.team_name.clone(), theme::TEXT_MUTED),
            space::horizontal(),
            open,
        ]
        .spacing(PAD)
        .height(l.header())
        .align_y(Vertical::Center);
        let detail = m.detail();
        let author = detail
            .and_then(|d| d.detail.creator.clone())
            .unwrap_or_else(|| "Unknown author".to_owned());
        let meta_line = format!("{author} • updated {}", ago(doc.now, issue.updated_at));
        let projects = m.projects.clone();
        let chosen = m
            .project
            .and_then(|id| m.projects.iter().find(|p| p.id == id).cloned());
        let label = if m.sending {
            "Sending…"
        } else {
            "Send to agent"
        };
        let why = if m.sending {
            Some("the agent is being started".to_owned())
        } else {
            chosen
                .is_none()
                .then(|| "choose a project first".to_owned())
        };
        let press = why.is_none().then(|| sp(ModelMsg::SendToAgent));
        let send = refused(l, primary(l, label, press), why);
        let picker = select(l, projects, chosen, "Choose project", |p: ProjectChoice| {
            sp(ModelMsg::ProjectPicked(p.id))
        });
        let place = select(
            l,
            PlaceChoice::ALL,
            Some(PlaceChoice(m.checkout)),
            "",
            |p: PlaceChoice| sp(ModelMsg::PlacePicked(p.0)),
        );
        let labels: Vec<Element<'a, Msg>> = doc
            .labels_of(issue)
            .into_iter()
            .map(|x| {
                tag_dot(
                    l,
                    label_color(x.color.as_deref()),
                    x.name.clone(),
                    theme::TEXT,
                )
            })
            .collect();
        let mut col = column![
            container(identity).clip(true),
            l.text(issue.title.as_str())
                .size(l.title())
                .font(strong_font())
                .color(color(theme::TEXT_STRONG))
                .wrapping(Wrapping::WordOrGlyph),
            note(l, meta_line, theme::TEXT_MUTED),
            controls(vec![send, picker.into(), place.into()]),
            controls(labels),
            section_label(l, "Description", None),
            self.description(l, issue),
            section_label(l, "Comments", None),
        ]
        .spacing(PAD);
        match detail {
            None => col = col.push(empty(l, "reading the comments…")),
            Some(d) if d.detail.comments.is_empty() => col = col.push(empty(l, "No comments yet.")),
            Some(d) => {
                for (depth, c) in thread(&d.detail.comments) {
                    col = col.push(comment(l, doc, depth, c));
                }
            }
        }
        col.push(self.comment_box(l))
            .padding(Padding {
                right: PAD,
                ..Padding::ZERO
            })
            .into()
    }

    fn description<'a>(&'a self, l: Look, issue: &'a SprintIssue) -> Element<'a, Msg> {
        let m = &self.model;
        let detail = m.detail();
        let read =
            detail.and_then(|d| Some((d.detail.description.as_deref()?, d.summary.as_ref()?)));
        let drawn = || {
            let s = m.doc.get()?.summaries.get(&issue.id)?;
            Some((issue.description.as_deref()?, s))
        };
        let Some((text, s)) = read.or_else(drawn) else {
            return empty(l, "No description");
        };
        let s = s.clone();
        let full = m.drafts.full_description || s.fits;
        let body: Element<'a, Msg> = if full {
            match detail.and_then(|d| d.markdown.as_ref()) {
                Some(md) => {
                    crate::views::repo::preview_view::document(l, "linear-issue", md).map(link_of)
                }
                None => l
                    .text(text.to_owned())
                    .wrapping(Wrapping::WordOrGlyph)
                    .into(),
            }
        } else {
            card(l, l.text(s.text).wrapping(Wrapping::WordOrGlyph))
        };
        if s.fits {
            return body;
        }
        let mut label = if m.drafts.full_description {
            "Show less".to_owned()
        } else {
            "Show full description".to_owned()
        };
        if s.images > 0 {
            label = format!("{label} · {} images", s.images);
        }
        column![body, ghost(l, label, Some(sp(ModelMsg::ToggleDescription))),]
            .spacing(ROW_GAP)
            .into()
    }

    fn comment_box(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let replying = m.drafts.reply_to.as_ref();
        let blank = m.drafts.comment.trim().is_empty();
        let hint: &str = if replying.is_some() {
            &REPLY_HINT
        } else {
            &COMMENT_HINT
        };
        let mut col = column![hline(l)].spacing(ROW_GAP);
        if let Some(r) = replying {
            col = col.push(
                row![
                    container(note(
                        l,
                        format!("Replying to {}", r.author),
                        theme::TEXT_MUTED
                    ))
                    .width(Length::Fill),
                    small_tool(
                        l,
                        Ui::X,
                        "Reply to the issue instead".into(),
                        Some(sp(ModelMsg::Reply(None)))
                    ),
                ]
                .align_y(Vertical::Center),
            );
        }
        let editor = area(l, &self.comment, hint, 2.0)
            .id(COMMENT_ID)
            .on_action(Msg::Comment)
            .key_binding(comment_keys);
        let busy = m.busy.is_some();
        let why = if busy {
            Some("saving the last change".to_owned())
        } else {
            blank.then(|| "write a comment first".to_owned())
        };
        let press = why.is_none().then(|| sp(ModelMsg::CommentSubmit));
        col.push(card(l, editor))
            .push(
                row![
                    space::horizontal(),
                    refused(l, secondary(l, "Comment", press), why),
                ]
                .align_y(Vertical::Center),
            )
            .into()
    }
}

fn link_of(m: crate::views::repo::Msg) -> Msg {
    use crate::views::repo::model::{Msg as RepoMsg, PreviewMsg};
    match m {
        crate::views::repo::Msg::Model(RepoMsg::Preview(PreviewMsg::Link { url, .. })) => {
            sp(ModelMsg::Link(url))
        }
        _ => sp(ModelMsg::Link(String::new())),
    }
}

fn comment<'a>(l: Look, doc: &SprintDoc, depth: usize, c: &'a Comment) -> Element<'a, Msg> {
    let reply = ReplyTo {
        id: c.id.clone(),
        author: c.author.clone(),
    };
    let top = row![
        meta(l, c.author.clone(), theme::TEXT).font(strong_font()),
        meta(l, ago(doc.now, c.created_at), theme::TEXT_MUTED),
        space::horizontal(),
        ghost(l, "reply", Some(sp(ModelMsg::Reply(Some(reply))))),
    ]
    .spacing(PAD)
    .align_y(Vertical::Center);
    let indent = if depth > 0 { 2.0 * PAD } else { 0.0 };
    container(
        column![
            container(top).clip(true),
            l.text(c.body.as_str()).wrapping(Wrapping::WordOrGlyph),
        ]
        .spacing(ROW_GAP),
    )
    .padding(Padding {
        left: indent,
        ..Padding::ZERO
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::repo::model::{Msg as RepoMsg, PreviewMsg};

    #[test]
    fn a_description_link_becomes_a_link_message_and_anything_else_an_empty_one() {
        let link = RepoMsg::Preview(PreviewMsg::Link {
            rel: "a.md".into(),
            url: "https://example.com/docs".into(),
        });
        let got = link_of(crate::views::repo::Msg::Model(link));
        assert_eq!(
            format!("{got:?}"),
            format!(
                "{:?}",
                sp(ModelMsg::Link("https://example.com/docs".into()))
            )
        );
        let other = link_of(crate::views::repo::Msg::Model(RepoMsg::Escape));
        assert_eq!(
            format!("{other:?}"),
            format!("{:?}", sp(ModelMsg::Link(String::new())))
        );
    }

    #[test]
    fn an_age_reads_in_minutes_below_an_hour_hours_below_a_day_and_days_after() {
        let now = time::macros::datetime!(2026-10-20 12:00 UTC);
        let ago_of = |h: i64, m: i64| ago(now, now - time::Duration::minutes(h * 60 + m));
        assert_eq!(ago_of(0, 5), "5 min ago");
        assert_eq!(ago_of(3, 0), "3 h ago");
        assert_eq!(ago_of(50, 0), "2 d ago");
        assert_eq!(
            ago(now, now + time::Duration::minutes(7)),
            "0 min ago",
            "a time ahead of now is not negative"
        );
    }

    fn key_press(
        key: iced::keyboard::Key,
        physical: iced::keyboard::key::Code,
        focused: bool,
    ) -> iced::widget::text_editor::KeyPress {
        use iced::keyboard::{Modifiers, key::Physical};
        use iced::widget::text_editor::{KeyPress, Status};
        KeyPress {
            key: key.clone(),
            modified_key: key,
            physical_key: Physical::Code(physical),
            modifiers: Modifiers::COMMAND,
            text: None,
            status: if focused {
                Status::Focused { is_hovered: false }
            } else {
                Status::Active
            },
        }
    }

    #[test]
    fn the_comment_box_sends_on_ctrl_enter_only_while_focused() {
        use iced::keyboard::key::Code;
        let enter = || Key::Named(Named::Enter);
        assert!(comment_keys(key_press(enter(), Code::Enter, false)).is_none());
        assert!(matches!(
            comment_keys(key_press(enter(), Code::Enter, true)),
            Some(Binding::Custom(_))
        ));
    }
}
