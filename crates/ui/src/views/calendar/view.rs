use std::fmt;

use iced::alignment::Vertical;
use iced::font::Weight;
use iced::widget::text::{LineHeight, Span, Wrapping};
use iced::widget::tooltip::Position;
use iced::widget::{column, container, responsive, rich_text, row, space, span};
use iced::{Border, Element, Font, Length, Padding};
use mono_core::rules::hygiene::{Code, Problem};
use mono_core::rules::plan_draft::{Check, Item};
use mono_core::rules::planning::{DAY_CAPACITY, Load, PlanSource, day_load, delta, hours_label};
use mono_core::rules::sprint::{SprintIssue, StateKind, is_done, is_overdue};
use time::Date;

use super::model::doc::{SprintDoc, day_header, short_date, weekday_word};
use super::model::draft::{Edit, first_problem};
use super::model::hours::Figures;
use super::model::{self, CalendarModel, Msg as ModelMsg, PAST_CYCLE, Step, TARGET_ID};
use super::size::{self, DAYS, GAP, PAD, ROW_GAP, SizeKey, Tag, estimate, label_color};
use super::{CalendarView, Msg};
use crate::icons::ui::Ui;
use crate::kit::block;
use crate::kit::button::{ghost, primary, secondary, small_tool, tool_button, tool_toggle};
use crate::kit::card::{Edge, card_button_lined};
use crate::kit::chip::{tag_button, tag_dot, tag_dot_width, tag_in, tag_width};
use crate::kit::input::{field, input_submit, select};
use crate::kit::line::HAIRLINE;
use crate::kit::notice::{empty, notice};
use crate::kit::row::{RowState, list_row};
use crate::kit::section::{label_text, label_width, section_label};
use crate::kit::tip::with_tip;
use crate::layout::elide_to;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::{ui_width, width_in};
use crate::widgets::virtual_list::{Port, VirtualList, px};

const DRAFT_ROWS: f32 = 6.0;
const SECTION_SHARE: f32 = 0.3;
const HOURS: [u32; 7] = [1, 2, 3, 4, 5, 6, 7];
const TOOLS: usize = 6;

pub(crate) const HEADER_ID: &str = "calendar-header";
pub(crate) const CARD_ID: &str = "calendar-card";

const COLUMN_IDS: [&str; DAYS] = [
    "calendar-col-0",
    "calendar-col-1",
    "calendar-col-2",
    "calendar-col-3",
    "calendar-col-4",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pane {
    Column(usize),
    Unscheduled,
    Epics,
    Draft,
    Results,
    Entries,
}

#[derive(Debug)]
pub(super) struct Lists {
    columns: Vec<VirtualList>,
    unscheduled: VirtualList,
    epics: VirtualList,
    draft: VirtualList,
    results: VirtualList,
    pub(super) entries: VirtualList,
}

impl Lists {
    pub(super) fn new() -> Self {
        Self {
            columns: COLUMN_IDS
                .iter()
                .map(|id| VirtualList::rows(id).tracking_width())
                .collect(),
            unscheduled: VirtualList::rows("calendar-unscheduled"),
            epics: VirtualList::rows("calendar-epics"),
            draft: VirtualList::scaled("calendar-plan-draft", DRAFT_ROWS),
            results: VirtualList::rows("calendar-plan-results"),
            entries: VirtualList::rows("calendar-entries"),
        }
    }

    pub(super) fn follow(&mut self, look: Look) {
        for list in &mut self.columns {
            list.follow(look);
        }
        self.unscheduled.follow(look);
        self.epics.follow(look);
        self.draft.follow(look);
        self.results.follow(look);
        self.entries.follow(look);
    }

    pub(super) fn scrolled(&mut self, pane: Pane, v: Port) {
        match pane {
            Pane::Column(ix) => {
                if let Some(list) = self.columns.get_mut(ix) {
                    list.scrolled(v);
                }
            }
            Pane::Unscheduled => self.unscheduled.scrolled(v),
            Pane::Epics => self.epics.scrolled(v),
            Pane::Draft => self.draft.scrolled(v),
            Pane::Results => self.results.scrolled(v),
            Pane::Entries => self.entries.scrolled(v),
        }
    }

    pub(super) fn card_room(&self) -> Option<f32> {
        self.columns
            .iter()
            .find_map(VirtualList::width_beside_bar)
            .map(card_room)
    }
}

fn card_room(list_w: f32) -> f32 {
    (list_w - 2.0 * PAD).max(1.0)
}

fn offer_question<'a>(l: Look, sent: usize, own: usize) -> Element<'a, Msg> {
    row![
        container(
            l.text(format!(
                "The planner sent {sent} items. Replace your {own}?"
            ))
            .color(color(theme::TEXT_STRONG))
            .wrapping(Wrapping::None)
        )
        .width(Length::Fill)
        .clip(true),
        secondary(l, "Replace", Some(sp(ModelMsg::OfferAnswer(true)))),
        crate::kit::button::ghost(l, "Cancel", Some(sp(ModelMsg::OfferAnswer(false)))),
    ]
    .spacing(ROW_GAP)
    .align_y(Vertical::Center)
    .into()
}

pub(super) fn sp(m: ModelMsg) -> Msg {
    Msg::Model(m)
}

pub(super) fn strong_font() -> Font {
    Font {
        weight: Weight::Semibold,
        ..theme::ui_font()
    }
}

pub(super) fn meta<'a>(l: Look, s: impl Into<String>, tone: u32) -> iced::widget::Text<'a> {
    l.text(s.into())
        .size(l.meta())
        .color(color(tone))
        .wrapping(Wrapping::None)
}

pub(super) fn meta_cut<'a>(l: Look, s: &str, room: f32, tone: u32) -> iced::widget::Text<'a> {
    let cut = elide_to(s, room, &|t: &str| ui_width(t, l.meta()));
    meta(l, cut, tone)
}

pub(super) fn ident<'a>(l: Look, s: &str) -> iced::widget::Text<'a> {
    meta(l, s.to_owned(), theme::TEXT_MUTED).font(theme::mono_font())
}

pub(super) fn refused(l: Look, face: Element<'_, Msg>, why: Option<String>) -> Element<'_, Msg> {
    match why {
        Some(why) => with_tip(l, face, why, Position::Bottom),
        None => face,
    }
}

pub(super) fn state_tone(kind: StateKind, name: &str) -> u32 {
    match kind {
        StateKind::Completed => theme::ADDED,
        StateKind::Started if name.eq_ignore_ascii_case("blocked") => theme::MODIFIED,
        StateKind::Started => theme::ACCENT,
        _ => theme::TEXT_MUTED,
    }
}

pub(super) fn load_tone(hours: f64) -> u32 {
    match day_load(hours) {
        Load::Over => theme::REMOVED,
        Load::Full => theme::ADDED,
        Load::Empty => theme::TEXT_FAINT,
        Load::Partial => theme::MODIFIED,
    }
}

pub(super) fn target_tone(planned: u32, target: u32) -> u32 {
    if planned > target {
        theme::REMOVED
    } else {
        theme::ADDED
    }
}

pub(super) fn planned_tone(done: bool, overdue: bool, known: bool) -> u32 {
    if done {
        theme::ADDED
    } else if overdue {
        theme::REMOVED
    } else if known {
        theme::ACCENT
    } else {
        theme::TEXT_FAINT
    }
}

pub(super) fn problem_tone(p: &Problem) -> u32 {
    if p.code == Code::Overdue {
        theme::REMOVED
    } else {
        theme::MODIFIED
    }
}

pub(super) fn tag_view<'a>(l: Look, t: &Tag, room: f32) -> Element<'a, Msg> {
    let cut = elide_to(&t.text, t.text_room(l, room), &|s: &str| {
        ui_width(s, l.meta())
    });
    match t.mark {
        Some(_) => tag_dot(l, t.mark, cut, t.tone),
        None => tag_in(l, t.icon, cut, t.tone),
    }
}

pub(super) fn tag_row<'a>(l: Look, tags: &[Tag], room: f32) -> Element<'a, Msg> {
    let cells: Vec<Element<'a, Msg>> = tags.iter().map(|t| tag_view(l, t, room)).collect();
    row(cells)
        .spacing(ROW_GAP)
        .wrap()
        .vertical_spacing(ROW_GAP)
        .into()
}

pub(super) fn state_tag<'a>(l: Look, kind: StateKind, name: &str) -> Element<'a, Msg> {
    tag_in(l, None, name.to_owned(), state_tone(kind, name))
}

pub(super) fn copy_button<'a>(l: Look, identifier: &str) -> Element<'a, Msg> {
    small_tool(
        l,
        Ui::Copy,
        format!("Copy {identifier}"),
        Some(sp(ModelMsg::Copy(identifier.to_owned()))),
    )
}

fn title<'a>(l: Look, text: &str, done: bool) -> Element<'a, Msg> {
    let lh = LineHeight::Absolute(size::line(l).into());
    if !done {
        return l
            .text(text.to_owned())
            .color(color(theme::TEXT))
            .line_height(lh)
            .wrapping(Wrapping::WordOrGlyph)
            .into();
    }
    let s: Span<'a, (), Font> = span(text.to_owned())
        .strikethrough(true)
        .color(color(theme::TEXT))
        .font(theme::ui_font());
    rich_text([s])
        .size(l.ui)
        .line_height(lh)
        .wrapping(Wrapping::WordOrGlyph)
        .into()
}

fn edge(selected: bool, overdue: bool) -> Edge {
    if selected {
        Edge::Selected
    } else if overdue {
        Edge::Alert
    } else {
        Edge::Plain
    }
}

pub(super) struct CardFacts {
    pub(super) planned: Option<f64>,
    pub(super) spent: f64,
    pub(super) done: bool,
    pub(super) overdue: bool,
}

pub(super) fn facts(doc: &SprintDoc, fig: &Figures, issue: &SprintIssue) -> CardFacts {
    CardFacts {
        planned: fig.planned(&issue.id).hours,
        spent: fig.spent(&issue.id),
        done: is_done(issue),
        overdue: is_overdue(issue, doc.today()),
    }
}

fn hours_cells<'a>(l: Look, f: &CardFacts) -> Element<'a, Msg> {
    let mut cells = row![].spacing(ROW_GAP).align_y(Vertical::Center);
    if f.spent > 0.0 {
        let over = f.planned.is_some_and(|p| f.spent > p);
        let tone = if over { theme::REMOVED } else { theme::ADDED };
        cells = cells.push(meta(l, hours_label(f.spent), tone));
    }
    let text = f.planned.map_or_else(|| "—".to_owned(), hours_label);
    let tone = planned_tone(f.done, f.overdue, f.planned.is_some());
    cells.push(tag_in(l, None, text, tone)).into()
}

pub(super) fn card<'a>(
    l: Look,
    m: &'a CalendarModel,
    doc: &'a SprintDoc,
    issue: &'a SprintIssue,
    height: f32,
    room: f32,
) -> Element<'a, Msg> {
    let width = room + 2.0 * PAD;
    let room = size::body_room(doc, issue, room);
    let f = facts(doc, m.figures().unwrap_or(&doc.figures), issue);
    let top = row![
        ident(l, &issue.identifier),
        copy_button(l, &issue.identifier),
        space::horizontal(),
        hours_cells(l, &f),
    ]
    .spacing(ROW_GAP)
    .height(l.chip())
    .align_y(Vertical::Center);
    let mut head = row![container(title(l, &issue.title, f.done)).width(Length::Fill)]
        .spacing(ROW_GAP)
        .align_y(Vertical::Top);
    let mut body = column![top].spacing(ROW_GAP);
    let tone = issue
        .parent_identifier
        .as_ref()
        .and_then(|p| doc.parent_tones.get(p).copied());
    let part = size::part_of(issue).map(|p| {
        ident(l, &p)
            .color(color(tone.unwrap_or(theme::TEXT_MUTED)))
            .height(size::line(l))
            .align_y(Vertical::Center)
    });
    match (size::part_place(l, issue, room), part) {
        (size::Part::Beside, Some(p)) => {
            head = head.push(p);
            body = body.push(head);
        }
        (size::Part::Below, Some(p)) => {
            body = body.push(head).push(container(p).align_right(Length::Fill));
        }
        _ => body = body.push(head),
    }
    let mut body = body
        .push(tag_row(l, &size::tags(doc, issue), room))
        .spacing(ROW_GAP);
    let problems = size::problem_tags(doc, &issue.id);
    if !problems.is_empty() {
        body = body.push(tag_row(l, &problems, room));
    }
    let selected = m.selected.as_deref() == Some(issue.id.as_str());
    let pressed = card_button_lined(
        l,
        container(body).id(CARD_ID),
        edge(selected, f.overdue),
        tone,
        height - GAP,
        sp(ModelMsg::Select(issue.id.clone())),
    );
    container(pressed)
        .padding(Padding {
            bottom: GAP,
            ..Padding::ZERO
        })
        .max_width(width)
        .height(height)
        .into()
}

fn epic<'a>(
    l: Look,
    m: &'a CalendarModel,
    doc: &'a SprintDoc,
    e: &'a SprintIssue,
    room: f32,
) -> Element<'a, Msg> {
    let tone = doc.parent_tones.get(&e.identifier).copied();
    let top = row![
        ident(l, &e.identifier).color(color(tone.unwrap_or(theme::TEXT_MUTED))),
        copy_button(l, &e.identifier),
        space::horizontal(),
        state_tag(l, e.state_type, &e.state_name),
        tag_in(l, None, format!("{} sub", e.child_count), theme::TEXT_MUTED),
    ]
    .spacing(ROW_GAP)
    .height(l.chip())
    .align_y(Vertical::Center);
    let cut = elide_to(&e.title, room, &|t: &str| ui_width(t, l.ui));
    let name = l
        .text(cut)
        .color(color(theme::TEXT))
        .wrapping(Wrapping::None);
    let chips: Vec<Element<'a, Msg>> = size::problem_tags(doc, &e.id)
        .iter()
        .map(|t| tag_view(l, t, room))
        .collect();
    let body = column![
        container(top).clip(true),
        container(name).height(size::line(l)),
        container(row(chips).spacing(ROW_GAP))
            .height(l.chip())
            .clip(true),
    ]
    .spacing(ROW_GAP);
    let selected = m.selected.as_deref() == Some(e.id.as_str());
    card_button_lined(
        l,
        body,
        edge(selected, false),
        tone,
        epic_height(l) - GAP,
        sp(ModelMsg::Select(e.id.clone())),
    )
}

fn epic_height(l: Look) -> f32 {
    2.0 * PAD + 2.0 * l.chip() + size::line(l) + 2.0 * ROW_GAP + GAP + 2.0 * HAIRLINE
}

pub(super) fn per_row(width: f32, min: f32) -> usize {
    let mut n = 1;
    while px(n + 1, min) + px(n, GAP) <= width {
        n += 1;
    }
    n
}

fn count(n: usize) -> f32 {
    f32::from(u16::try_from(n).unwrap_or(u16::MAX))
}

pub(super) struct Part<'a> {
    el: Element<'a, Msg>,
    pub(super) width: f32,
    pub(super) rank: u8,
}

pub(super) fn updated(age: time::Duration) -> String {
    let secs = age.whole_seconds().max(0);
    match secs {
        0..60 => format!("updated {secs} s ago"),
        60..3600 => format!("updated {} min ago", secs / 60),
        _ => format!("updated {} h ago", secs / 3600),
    }
}

pub(super) fn keep(parts: &[(f32, u8)], room: f32, gap: f32) -> Vec<bool> {
    let mut shown = vec![true; parts.len()];
    loop {
        let drawn: Vec<f32> = parts
            .iter()
            .zip(&shown)
            .filter(|(_, s)| **s)
            .map(|(p, _)| p.0)
            .collect();
        let used: f32 = drawn.iter().sum::<f32>() + px(drawn.len().saturating_sub(1), gap);
        if used <= room {
            return shown;
        }
        let worst = (0..parts.len())
            .filter(|i| shown[*i] && parts[*i].1 > 0)
            .max_by_key(|i| (parts[*i].1, *i));
        match worst {
            Some(i) => shown[i] = false,
            None => return shown,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DayChoice {
    date: Date,
    label: String,
}

impl fmt::Display for DayChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

fn day_choices(doc: &SprintDoc) -> Vec<DayChoice> {
    doc.weekdays()
        .into_iter()
        .map(|date| DayChoice {
            date,
            label: day_header(date),
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LabelChoice {
    pub(super) id: String,
    pub(super) name: String,
}

impl fmt::Display for LabelChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

fn label_tags<'a>(l: Look, doc: &'a SprintDoc, item: &'a Item) -> Element<'a, Msg> {
    let toggle = |id: &str| {
        sp(ModelMsg::Edit {
            key: item.key.clone(),
            edit: Edit::ToggleLabel(id.to_owned()),
        })
    };
    let mut tags = row![].spacing(ROW_GAP).align_y(Vertical::Center);
    for label in doc.labels.iter().filter(|x| item.label_ids.contains(&x.id)) {
        let mark = label_color(label.color.as_deref());
        tags = tags.push(tag_button(
            l,
            mark,
            label.name.clone(),
            theme::TEXT,
            toggle(&label.id),
        ));
    }
    let free: Vec<LabelChoice> = doc
        .labels
        .iter()
        .filter(|x| !item.label_ids.contains(&x.id))
        .map(|x| LabelChoice {
            id: x.id.clone(),
            name: x.name.clone(),
        })
        .collect();
    let key = item.key.clone();
    tags.push(select(
        l,
        free,
        None::<LabelChoice>,
        "add label",
        move |c: LabelChoice| {
            sp(ModelMsg::Edit {
                key: key.clone(),
                edit: Edit::ToggleLabel(c.id),
            })
        },
    ))
    .wrap()
    .vertical_spacing(ROW_GAP)
    .into()
}

fn draft_row<'a>(
    l: Look,
    doc: &'a SprintDoc,
    item: &'a Item,
    check: Option<&Check>,
    row_h: f32,
    width: f32,
) -> Element<'a, Msg> {
    let key = item.key.clone();
    let edit = {
        let key = key.clone();
        move |e: fn(String) -> Edit| {
            let key = key.clone();
            move |t: String| {
                sp(ModelMsg::Edit {
                    key: key.clone(),
                    edit: e(t),
                })
            }
        }
    };
    let top = row![
        field(l, "title", &item.title, edit(Edit::Title)).width(Length::FillPortion(2)),
        field(l, "description", &item.description, edit(Edit::Description))
            .width(Length::FillPortion(3)),
    ]
    .spacing(ROW_GAP);
    let days = day_choices(doc);
    let due = item
        .due
        .and_then(|d| days.iter().find(|c| c.date == d).cloned());
    let hours_key = key.clone();
    let due_key = key.clone();
    let parent = item.parent_identifier.as_deref().unwrap_or_default();
    let middle = row![
        select(l, &HOURS[..], Some(item.estimate), "h", move |h| {
            sp(ModelMsg::Edit {
                key: hours_key.clone(),
                edit: Edit::Hours(h),
            })
        }),
        select(l, days, due, "due", move |c: DayChoice| {
            sp(ModelMsg::Edit {
                key: due_key.clone(),
                edit: Edit::Due(c.date),
            })
        }),
        field(l, "parent", parent, edit(Edit::Parent)).width(l.mono * 9.0),
        space::horizontal(),
        ghost(l, "Remove", Some(sp(ModelMsg::Remove(key.clone())))),
    ]
    .spacing(ROW_GAP)
    .align_y(Vertical::Center);
    let problem = check.and_then(|c| first_problem(c, &key));
    let dup = check.is_some_and(|c| c.duplicates.contains(&key));
    let tone = if dup { theme::MODIFIED } else { theme::ERROR };
    let note = meta_cut(l, problem.as_deref().unwrap_or_default(), width, tone);
    container(column![top, middle, label_tags(l, doc, item), note].spacing(ROW_GAP))
        .height(row_h)
        .clip(true)
        .into()
}

impl CalendarView {
    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        responsive(move |s| self.body(l, s.width))
            .height(Length::Fill)
            .into()
    }

    fn tools(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let current = m.shown != mono_agents::linear::sprint::Which::Active;
        let now = if current {
            "Current cycle"
        } else {
            "Current cycle (shown)"
        };
        let refresh = if m.reading() {
            "Reading the cycle…"
        } else {
            "Refresh the cycle"
        };
        row![
            tool_button(
                l,
                Ui::CaretLeft,
                "Previous cycle".into(),
                Some(sp(ModelMsg::Step(Step::Previous)))
            ),
            tool_button(
                l,
                Ui::CalendarDot,
                now.into(),
                current.then(|| sp(ModelMsg::Step(Step::Current)))
            ),
            tool_button(
                l,
                Ui::CaretRight,
                "Next cycle".into(),
                Some(sp(ModelMsg::Step(Step::Next)))
            ),
            tool_button(
                l,
                Ui::ArrowsClockwise,
                refresh.into(),
                (!m.reading()).then(|| sp(ModelMsg::Action(model::CalendarAction::Refresh)))
            ),
            tool_button(l, Ui::Robot, "Plan with agent".into(), Some(Msg::Planner)),
            tool_toggle(
                l,
                Ui::CalendarPlus,
                "Plan week".into(),
                m.plan_open,
                sp(ModelMsg::TogglePlan)
            ),
        ]
        .spacing(ROW_GAP)
        .align_y(Vertical::Center)
        .into()
    }

    fn tools_width(l: Look) -> f32 {
        px(TOOLS, l.ctrl()) + px(TOOLS - 1, ROW_GAP)
    }

    fn body(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let m = &self.model;
        let panel = m
            .selected_issue()
            .filter(|_| !m.plan_open)
            .and_then(|i| Some((m.doc.get()?, i)));
        let Some((doc, issue)) = panel else {
            return self.board(l, width);
        };
        let w = size::panel_width(l, width);
        let board = self.board(l, (width - w - block::GAP).max(0.0));
        row![
            container(board).width(Length::Fill),
            block::block(l, block::Level::Body, self.panel(l, doc, issue))
                .width(w)
                .height(Length::Fill),
        ]
        .spacing(block::GAP)
        .height(Length::Fill)
        .into()
    }

    fn board(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let m = &self.model;
        let doc = m.doc.get().map(|d| &**d);
        let inner = (block::room(l, width) - 2.0 * PAD).max(0.0);
        let head = container(self.header(l, doc, inner)).padding([0.0, PAD]);
        let mut page = column![];
        if let Some(n) = &m.notice {
            let (icon, tone) = if n.error {
                (Ui::Warning, theme::ERROR)
            } else {
                (Ui::Info, theme::TEXT_MUTED)
            };
            page = page.push(notice(
                l,
                icon,
                tone,
                &n.text,
                inner,
                Some(sp(ModelMsg::Dismiss)),
            ));
        }
        let centred = |s: &str| container(empty(l, s)).center_y(Length::Fill).into();
        let body: Element<'_, Msg> = match doc {
            None if m.loading => centred("reading the cycle…"),
            None => centred("No cycle read yet. Press Refresh."),
            Some(d) if m.plan_open => self.plan_panel(l, d, inner),
            Some(d) if d.cycle.is_none() => centred("This team has no cycle here."),
            Some(d) => responsive(move |s| self.grid(l, d, s.width, s.height)).into(),
        };
        column![
            block::bar(l, head),
            block::body(
                l,
                container(page.push(body).height(Length::Fill)).padding([0.0, PAD])
            ),
        ]
        .spacing(block::GAP)
        .height(Length::Fill)
        .into()
    }

    fn head_parts<'a>(&'a self, l: Look, doc: Option<&'a SprintDoc>, room: f32) -> Vec<Part<'a>> {
        let m = &self.model;
        let name = match doc.and_then(|d| d.cycle.as_ref()) {
            Some(c) => format!("Cycle #{}", c.number),
            None => "Sprint".to_owned(),
        };
        let wide = |t: &str| width_in(t, l.ui, strong_font());
        let name = elide_to(&name, room, &wide);
        let mut out = vec![Part {
            el: l
                .text(name.clone())
                .font(strong_font())
                .color(color(theme::TEXT_STRONG))
                .wrapping(Wrapping::None)
                .into(),
            width: wide(&name),
            rank: 0,
        }];
        let Some(d) = doc else {
            return out;
        };
        let dates = d.dates();
        out.push(Part {
            width: ui_width(&dates, l.meta()),
            el: meta(l, dates, theme::TEXT_MUTED).into(),
            rank: 1,
        });
        out.extend(self.target_chip(l, d));
        if let Some(h) = m.hours.get() {
            let s = &h.figures.summary;
            let plan = format!("plan {} ·", hours_label(s.planned));
            let spent = format!("spent {}", hours_label(s.spent));
            out.push(Part {
                width: ui_width(&plan, l.meta()) + ROW_GAP + ui_width(&spent, l.meta()),
                el: row![
                    meta(l, plan, theme::TEXT_MUTED),
                    meta(l, spent, theme::ADDED)
                ]
                .spacing(ROW_GAP)
                .into(),
                rank: 3,
            });
            if let Some(x) = delta(s.spent, s.planned) {
                let (word, tone) = if x > 0.0 {
                    (format!("+{} over", hours_label(x)), theme::REMOVED)
                } else {
                    (format!("{} saved", hours_label(-x)), theme::ADDED)
                };
                out.push(Part {
                    width: tag_width(l, &word, false),
                    el: tag_in(l, None, word, tone),
                    rank: 4,
                });
            }
        }
        let fix = d.problems.len();
        if fix > 0 {
            let word = format!("{fix} to fix");
            out.push(Part {
                width: tag_width(l, &word, true),
                el: tag_in(l, Some(Ui::Warning), word, theme::MODIFIED),
                rank: 5,
            });
        }
        if let Some(age) = m.age() {
            let word = updated(age);
            out.push(Part {
                width: ui_width(&word, l.meta()),
                el: meta(l, word, theme::TEXT_FAINT).into(),
                rank: 6,
            });
        }
        out
    }

    fn header<'a>(&'a self, l: Look, doc: Option<&'a SprintDoc>, width: f32) -> Element<'a, Msg> {
        let room = (width - Self::tools_width(l) - PAD).max(0.0);
        let parts = self.head_parts(l, doc, room);
        let sizes: Vec<(f32, u8)> = parts.iter().map(|p| (p.width, p.rank)).collect();
        let shown = keep(&sizes, room, PAD);
        let head: Vec<Element<'a, Msg>> = parts
            .into_iter()
            .zip(shown)
            .filter_map(|(p, s)| s.then_some(p.el))
            .collect();
        container(
            row![
                container(row(head).spacing(PAD).align_y(Vertical::Center))
                    .width(Length::Fill)
                    .clip(true),
                self.tools(l),
            ]
            .spacing(PAD)
            .align_y(Vertical::Center),
        )
        .id(HEADER_ID)
        .height(l.row2())
        .center_y(l.row2())
        .into()
    }

    fn target_chip<'a>(&'a self, l: Look, doc: &'a SprintDoc) -> Vec<Part<'a>> {
        let m = &self.model;
        if let Some(text) = &m.target_box {
            let hint = "h target, Enter saves";
            let w = l.ui * 5.0;
            let input = input_submit(
                l,
                TARGET_ID,
                None,
                "hours",
                text,
                |t| sp(ModelMsg::TargetEdited(t)),
                Some(sp(ModelMsg::TargetSubmit)),
            );
            return vec![
                Part {
                    el: container(input).width(w).into(),
                    width: w,
                    rank: 0,
                },
                Part {
                    el: meta(l, hint, theme::TEXT_FAINT).into(),
                    width: ui_width(hint, l.meta()),
                    rank: u8::MAX,
                },
            ];
        }
        let planned = doc.plan.total_hours;
        let target = m.target();
        let word = format!("{planned}h / {target}h");
        let width = tag_dot_width(l, &word, false);
        let chip = tag_button(
            l,
            None,
            word,
            target_tone(planned, target),
            sp(ModelMsg::TargetOpen),
        );
        let tip = format!("Linear estimates; {}h done", doc.plan.done_hours);
        vec![Part {
            el: with_tip(l, chip, tip, Position::Bottom),
            width,
            rank: 2,
        }]
    }

    fn card_height(&self, l: Look, doc: &SprintDoc, issue: &SprintIssue, room: f32) -> f32 {
        let key = SizeKey::new(self.model.doc.generation(), room, self.look);
        self.sizes
            .of(key, &issue.id)
            .unwrap_or_else(|| estimate(l, doc, issue, room))
    }

    fn grid_label<'a>(l: Look, text: &str, width: f32) -> Element<'a, Msg> {
        let room = (width - 2.0 * crate::kit::section::PAD).max(0.0);
        let cut = elide_to(text, room, &|t: &str| label_width(l, t));
        section_label(l, &cut, None)
    }

    fn grid<'a>(&'a self, l: Look, doc: &'a SprintDoc, w: f32, h: f32) -> Element<'a, Msg> {
        let col_w = ((w - px(DAYS - 1, GAP)) / count(DAYS)).max(1.0);
        // Before the first report no bar is known to show: the room is that of the list as
        // `width_beside_bar` takes it, with the bar's room off.
        let room = self
            .lists
            .card_room()
            .unwrap_or_else(|| card_room(col_w - 2.0 * PAD - crate::kit::scroll::ROOM));
        let mut col = column![].spacing(PAD);
        if !doc.plan.parents.is_empty() {
            let per = per_row(w, size::epic_min(l));
            let epic_w = (w - px(per - 1, GAP)) / count(per);
            let epic_room = card_room(epic_w);
            let rows = doc.plan.parents.len().div_ceil(per);
            let row_h = epic_height(l);
            let tall = (px(rows, row_h)).min(h * SECTION_SHARE).max(row_h);
            let heights = vec![row_h; rows];
            let parents = &doc.plan.parents;
            let list = self.lists.epics.view_sized(
                &heights,
                move |r| {
                    let mut line = row![].spacing(GAP);
                    for at in r * per..(r * per + per) {
                        line = line.push(match parents.get(at) {
                            Some(e) => container(epic(l, &self.model, doc, e, epic_room))
                                .width(Length::Fill),
                            None => container(space()).width(Length::Fill),
                        });
                    }
                    line.into()
                },
                |v| Msg::Scrolled(Pane::Epics, v),
            );
            col = col
                .push(Self::grid_label(l, "Epics in this cycle", w))
                .push(container(list).height(tall));
        }
        let loose = &doc.plan.unscheduled;
        let loose_view = (!loose.is_empty()).then(|| {
            let heights: Vec<f32> = loose
                .chunks(DAYS)
                .map(|c| {
                    c.iter()
                        .map(|i| self.card_height(l, doc, i, room))
                        .fold(0.0, f32::max)
                })
                .collect();
            let total: f32 = heights.iter().sum();
            let tall = total.min(h * SECTION_SHARE).max(heights[0]);
            let list = self.lists.unscheduled.view_sized(
                &heights,
                move |r| {
                    let mut line = row![].spacing(GAP);
                    for at in r * DAYS..(r * DAYS + DAYS) {
                        line = line.push(match loose.get(at) {
                            Some(i) => {
                                let ch = self.card_height(l, doc, i, room);
                                container(card(l, &self.model, doc, i, ch, room))
                                    .width(Length::Fill)
                                    .padding([0.0, PAD])
                            }
                            None => container(space()).width(Length::Fill),
                        });
                    }
                    line.into()
                },
                |v| Msg::Scrolled(Pane::Unscheduled, v),
            );
            column![
                Self::grid_label(
                    l,
                    "Outside the week, without a due date, or closed outside it",
                    w
                ),
                container(list).height(tall),
            ]
            .spacing(PAD)
        });
        col = col.push(self.days(l, doc, room));
        if let Some(v) = loose_view {
            col = col.push(v);
        }
        col.height(Length::Fill).into()
    }

    fn days<'a>(&'a self, l: Look, doc: &'a SprintDoc, room: f32) -> Element<'a, Msg> {
        let hours = self.model.hours.get().map(|h| &**h);
        let fig = self.model.figures().unwrap_or(&doc.figures);
        let today = doc.today();
        let mut columns = row![].spacing(GAP).height(Length::Fill);
        for (ix, list) in self.lists.columns.iter().enumerate() {
            let Some(day) = doc.plan.days.get(ix) else {
                columns = columns.push(container(space()).width(Length::FillPortion(1)));
                continue;
            };
            let is_today = day.date == today;
            let x = fig.day(ix);
            let mut wd = label_text(l, weekday_word(day.date.weekday()));
            if is_today {
                wd = wd.color(color(theme::ACCENT));
            }
            let bare = |h: f64| hours_label(h).trim_end_matches('h').to_owned();
            let badge = format!("{}/{}", bare(x), bare(DAY_CAPACITY));
            let head = row![
                wd,
                meta(l, short_date(day.date), theme::TEXT_MUTED),
                space::horizontal(),
                tag_in(l, None, badge, load_tone(x)),
            ]
            .spacing(ROW_GAP)
            .align_y(Vertical::Center);
            let mut top = column![container(head).height(l.chip()).clip(true)];
            let spent = hours
                .and_then(|h| h.spent_by_day.get(&day.date).copied())
                .unwrap_or(0.0);
            if spent > 0.0 {
                top = top.push(meta(
                    l,
                    format!("spent {}", hours_label(spent)),
                    theme::ADDED,
                ));
            }
            let issues = &day.issues;
            if issues.is_empty() {
                top = top.push(container(empty(l, "Nothing planned")).padding([2.0 * PAD, 0.0]));
            }
            let heights: Vec<f32> = issues
                .iter()
                .map(|i| self.card_height(l, doc, i, room))
                .collect();
            let heights_ref = heights.clone();
            let body = list.view_sized(
                &heights,
                move |i| card(l, &self.model, doc, &issues[i], heights_ref[i], room),
                move |v| Msg::Scrolled(Pane::Column(ix), v),
            );
            let ring = if is_today {
                theme::ACCENT
            } else {
                l.border_strong()
            };
            columns = columns.push(
                container(column![top, body].spacing(PAD))
                    .padding(PAD)
                    .width(Length::FillPortion(1))
                    .height(Length::Fill)
                    .clip(true)
                    .style(move |_| container::Style {
                        border: Border {
                            color: color(ring),
                            width: HAIRLINE,
                            radius: l.radius_row().into(),
                        },
                        ..Default::default()
                    }),
            );
        }
        columns.into()
    }

    pub(super) fn create_refusal(&self, past: bool) -> Option<String> {
        let s = &self.model;
        if past {
            Some(PAST_CYCLE.to_owned())
        } else if s.creating {
            Some("creating the issues".to_owned())
        } else if s.draft.items.is_empty() {
            Some("add an item first".to_owned())
        } else if !s.check.as_ref().is_some_and(|c| c.valid) {
            Some("fix the marked rows first".to_owned())
        } else {
            None
        }
    }

    fn plan_panel<'a>(&'a self, l: Look, doc: &'a SprintDoc, width: f32) -> Element<'a, Msg> {
        let s = &self.model;
        let check = s.check.as_ref();
        let why = self.create_refusal(doc.is_past());
        let word = if s.creating { "Creating…" } else { "Create" };
        let press = why.is_none().then(|| sp(ModelMsg::Create));
        let create = refused(l, primary(l, word, press), why);
        let bar = row![
            secondary(l, "Add item", Some(sp(ModelMsg::AddItem))),
            secondary(l, "Add syncs", Some(sp(ModelMsg::AddSyncs))),
            secondary(l, "Add consultations", Some(sp(ModelMsg::AddConsultations))),
            space::horizontal(),
            create,
        ]
        .spacing(ROW_GAP)
        .align_y(Vertical::Center);
        let scheduled = check.map_or_else(|| doc.existing_hours().values().sum(), |c| c.total);
        let unscheduled = doc.unscheduled_hours();
        let total = scheduled + unscheduled;
        let target = s.target();
        let gap = match i64::from(target) - i64::from(total) {
            0 => "on target".to_owned(),
            g if g > 0 => format!("{g} h to go"),
            g => format!("{} h over", -g),
        };
        let summary = format!(
            "{scheduled} h scheduled · {unscheduled} h unscheduled · target {target} h · {gap}"
        );
        let mut col = column![container(bar).height(l.row2()).center_y(l.row2())].spacing(ROW_GAP);
        if let Some(p) = &s.offer {
            col = col.push(offer_question(l, p.items.len(), s.own_rows()));
        }
        col = col.push(
            l.text(summary)
                .color(color(theme::TEXT_MUTED))
                .wrapping(Wrapping::WordOrGlyph),
        );
        let draft = &s.draft.items;
        let list = &self.lists.draft;
        let row_h = list.row_height();
        let items: Element<'_, Msg> = if draft.is_empty() {
            container(empty(l, "No items yet. Add one, or add the syncs."))
                .center_y(Length::Fill)
                .into()
        } else {
            container(list.view(
                draft.len(),
                |i| draft_row(l, doc, &draft[i], check, row_h, width),
                |v| Msg::Scrolled(Pane::Draft, v),
            ))
            .height(Length::FillPortion(3))
            .into()
        };
        col = col.push(items);
        if !s.results.is_empty() {
            let rlist = &self.lists.results;
            let room = (width - 2.0 * crate::kit::row::PAD).max(0.0);
            col = col.push(section_label(l, "Created", None)).push(
                container(rlist.view(
                    s.results.len(),
                    |i| {
                        let r = &s.results[i];
                        let tone = if r.error.is_some() {
                            theme::ERROR
                        } else {
                            theme::TEXT
                        };
                        let cut = elide_to(&r.line(), room, &|t: &str| ui_width(t, l.ui));
                        list_row(
                            l,
                            l.text(cut).color(color(tone)).wrapping(Wrapping::None),
                            RowState::Rest,
                        )
                    },
                    |v| Msg::Scrolled(Pane::Results, v),
                ))
                .height(Length::FillPortion(1)),
            );
        }
        col.height(Length::Fill).into()
    }
}

pub(super) fn is_local(source: PlanSource) -> bool {
    source == PlanSource::Local
}
