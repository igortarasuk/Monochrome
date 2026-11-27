use std::collections::HashMap;
use std::ops::Range;

use iced::widget::text::{Span, Wrapping};
use iced::widget::{button, column, container, hover, rich_text, row, space, span, stack};
use iced::{Border, Color, Element, Length};
use mono_core::editor::find::count_text;
use mono_git::parse::diff::LineKind;

use super::chrome::mono_width;
use mono_core::domain::{CommentSide, SessionId};

use super::diff::{self, Cell, DiffDoc, DiffKey, Entry, HunkOp, Mode, Prefix, Row, Side};
use super::model::{self, DiffFind, DiffMsg, FileAct, FindAct, RepoAction, RepoModel, Section};
use super::{List, Msg, NO_W, RepoView, error_card, faint, opens, row_box};
use crate::highlight;
use crate::icons::{self, ui::Ui};
use crate::kit;
use crate::theme::{self, Look, color};
use crate::widgets::hatch::hatch;

#[cfg(test)]
thread_local! {
    pub(super) static SHAPED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) const FIND_ID: &str = "diff-find";
pub(crate) const WRAP_ID: &str = "diff-wrap";
pub(super) const BAR_W: f32 = 2.0;
const ROW_TINT: f32 = theme::DIFF_TINT;
const WORD_TINT: f32 = theme::DIFF_WORD_TINT;
const PAD: f32 = 8.0;
const GAP: f32 = 8.0;
const TOOL_GAP: f32 = 2.0;
pub(super) const LINE_REL: f32 = 1.3;
const GLYPH: f32 = 12.0;
const BOOT_COLS: usize = 256;
const COL_STEP: usize = 64;
const TOTALS_EMS: f32 = 26.0;

pub(crate) mod select;
mod wrap;
pub(crate) use wrap::Wraps;
pub(in crate::views::repo) use wrap::merged;

#[derive(Clone, Copy)]
pub(super) struct Ctx<'a> {
    pub(super) l: Look,
    m: &'a RepoModel,
    pub(super) doc: &'a DiffDoc,
    pub(super) mode: Mode,
    generation: u64,
    action: Option<&'static str>,
    file_act: Option<(&'static str, RepoAction)>,
    marks: Option<&'a HashMap<usize, Vec<Range<usize>>>>,
    cols: usize,
    width: Option<f32>,
    pub(super) review: Option<(SessionId, (u64, u64))>,
    wrap: Option<&'a Wraps>,
    seen: (f32, f32),
}

fn code_pad(l: Look) -> f32 {
    (l.mono * 2.0 / 7.0).round()
}

fn code_width(l: Look, width: f32, mode: Mode) -> f32 {
    let pad = 2.0 * code_pad(l);
    let room = match mode {
        Mode::Mirror => (width - 1.0) / 2.0 - BAR_W - NO_W - pad,
        Mode::Stacked => width - BAR_W - 2.0 * NO_W - l.mono - pad,
    };
    room.max(0.0)
}

fn columns(l: Look, width: Option<f32>, mode: Mode) -> usize {
    let Some(width) = width else {
        return BOOT_COLS;
    };
    let cell = match mode {
        Mode::Mirror => width / 2.0,
        Mode::Stacked => width,
    };
    let advance = mono_width("0", l.mono).max(1.0);
    let n = crate::widgets::virtual_list::rows_in(cell, advance, f32::ceil);
    n.div_ceil(COL_STEP).max(1) * COL_STEP
}

fn diff_msg(m: DiffMsg) -> Msg {
    model::Msg::DiffView(m).into()
}

impl RepoView {
    pub(super) fn diff_pane(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        if let Some(DiffKey::Session(id)) = m.selection {
            return self.review_pane(l, id);
        }
        let Some(c) = self.diff_frame(l) else {
            if let Some(e) = m.diff_error() {
                return error_card(l, None, e);
            }
            let what = match (&m.selection, m.snapshot.is_some()) {
                (Some(_), _) => "reading diff…",
                (None, true) => "select a file or a commit",
                (None, false) => "",
            };
            return faint(l, what);
        };
        let extra = (m.selection == Some(DiffKey::Changes)).then(|| self.file_steps(c));
        column![self.diff_bar(c, extra), self.diff_rows(c)]
            .height(Length::Fill)
            .into()
    }

    fn file_steps<'a>(&'a self, c: Ctx<'a>) -> Element<'a, Msg> {
        let (l, top) = (c.l, self.top());
        let (i, n) = self.model.file_place(top).unwrap_or((0, 0));
        let meta = |t: String| {
            l.text(t)
                .size(l.meta())
                .color(color(theme::TEXT_MUTED))
                .wrapping(Wrapping::None)
        };
        let step = |down: bool, icon: Ui, tip: &str| {
            let press = (n > 1).then(|| diff_msg(DiffMsg::StepFile { top, down }));
            kit::button::tool_button(l, icon, tip.to_owned(), press)
        };
        let files = if n == 1 {
            "1 file".to_owned()
        } else {
            format!("{n} files")
        };
        row![
            meta(files),
            step(false, Ui::CaretUp, "Previous File"),
            meta(format!("{i}/{n}")),
            step(true, Ui::CaretDown, "Next File"),
        ]
        .spacing(TOOL_GAP)
        .align_y(iced::alignment::Vertical::Center)
        .into()
    }

    pub(super) fn diff_frame(&self, l: Look) -> Option<Ctx<'_>> {
        let m = &self.model;
        let doc = m.diff.get()?;
        let file_act = if m.available(RepoAction::Stage, 0) {
            Some(("Stage file", RepoAction::Stage))
        } else if m.available(RepoAction::Unstage, 0) {
            Some(("Unstage file", RepoAction::Unstage))
        } else {
            None
        };
        let find = &m.diff_tabs.find;
        let mode = m.mode();
        Some(Ctx {
            l,
            m,
            doc,
            mode,
            generation: m.diff.generation(),
            action: m.hunk_label(),
            file_act,
            marks: find.hits.as_ref().map(|h| &h.marks),
            cols: columns(l, self.diff_list.width(), mode),
            width: self.diff_list.width(),
            review: m.review_shown().map(|(r, d)| (r.session, d.pair())),
            wrap: (m.wraps() && self.wraps.of(doc, mode)).then_some(&self.wraps),
            seen: (0.0, f32::INFINITY),
        })
    }

    pub(super) fn diff_bar<'a>(
        &'a self,
        c: Ctx<'a>,
        extra: Option<Element<'a, Msg>>,
    ) -> Element<'a, Msg> {
        let (l, find) = (c.l, &self.model.diff_tabs.find);
        let mut col = column![toolbar(c, find.open, self.top(), extra)];
        if find.open {
            col = col.push(find_bar(l, find, c.mode, self.top()));
        }
        col.push(kit::line::hline(l)).into()
    }

    pub(super) fn diff_rows<'a>(&'a self, c: Ctx<'a>) -> Element<'a, Msg> {
        let shown = self.model.shown().unwrap_or_default();
        let extra = self.diff_extras(&shown);
        let s = crate::widgets::virtual_list::Sparse::new(self.diff_list.row_height(), &extra);
        let total = s.top(shown.count());
        let offset = self
            .diff_list
            .offset()
            .clamp(0.0, (total - self.diff_list.height()).max(0.0));
        let geo = select::Geo {
            look: c.l,
            doc: c.doc,
            mode: c.mode,
            shown: shown.clone(),
            extra: extra.clone(),
            pitch: self.diff_list.row_height(),
            offset,
            wrap: c.wrap,
        };
        let list = self.diff_list.view_sparse(
            shown.count(),
            &extra,
            move |ix, seen| match shown.entry(ix) {
                Some(Entry::Row(r)) => row_view(
                    Ctx {
                        seen: (seen.start, seen.end),
                        ..c
                    },
                    r,
                ),
                Some(Entry::Card(k)) => self.card_view(c, k),
                Some(Entry::Note) => self.outdated_note(c.l),
                None => space().into(),
            },
            |v| Msg::Scrolled(List::Diff, v),
        );
        select::select(geo, self.diff_all, list)
    }
}

fn counts<'a>(l: Look, added: u32, removed: u32) -> Element<'a, Msg> {
    let count = |t: String, tone: u32| {
        l.text(t)
            .font(theme::mono_font())
            .size(l.meta())
            .color(color(tone))
            .wrapping(Wrapping::None)
    };
    let both = added == 0 && removed == 0;
    let mut line = row![].spacing(4);
    if added > 0 || both {
        line = line.push(count(format!("+{added}"), theme::ADDED));
    }
    if removed > 0 || both {
        line = line.push(count(format!("−{removed}"), theme::REMOVED));
    }
    line.into()
}

fn toolbar<'a>(
    c: Ctx<'a>,
    finding: bool,
    top: usize,
    extra: Option<Element<'a, Msg>>,
) -> Element<'a, Msg> {
    let l = c.l;
    let layout = |mode: Mode, icon: Ui, tip: &str| {
        kit::button::tool_toggle(
            l,
            icon,
            tip.to_owned(),
            c.mode == mode,
            diff_msg(DiffMsg::Layout { mode, top }),
        )
    };
    let left = row![
        kit::button::tool_button(
            l,
            Ui::CaretUpDown,
            "Fold all files".into(),
            Some(diff_msg(DiffMsg::FoldAll)),
        ),
        layout(Mode::Stacked, Ui::List, "Stacked"),
        layout(Mode::Mirror, Ui::TextColumns, "Side by side"),
        wrap_toggle(c, top),
    ]
    .spacing(TOOL_GAP)
    .align_y(iced::alignment::Vertical::Center);
    let roomy = c.width.is_none_or(|w| w >= l.ui * TOTALS_EMS);
    let totals = roomy.then(|| counts(l, c.doc.totals.0, c.doc.totals.1));
    let mut right = row![
        totals,
        kit::button::tool_toggle(
            l,
            Ui::MagnifyingGlass,
            "Find in diff".into(),
            finding,
            diff_msg(DiffMsg::Find(FindAct::Open)),
        ),
    ]
    .spacing(GAP)
    .align_y(iced::alignment::Vertical::Center);
    if let Some(card) = &c.doc.card {
        let id = format!("Commit {}", model::short_id(&card.id));
        right = right
            .push(
                l.text(id)
                    .size(l.meta())
                    .color(color(theme::TEXT_MUTED))
                    .wrapping(Wrapping::None),
            )
            .push(kit::button::tool_button(
                l,
                Ui::Copy,
                "Copy commit id".into(),
                Some(diff_msg(DiffMsg::CopyId)),
            ));
    }
    if let Some(x) = extra {
        right = right.push(x);
    }
    row![left, space::horizontal(), right]
        .height(l.ctrl())
        .width(Length::Fill)
        .padding([0.0, PAD - TOOL_GAP])
        .align_y(iced::alignment::Vertical::Center)
        .into()
}

fn wrap_toggle(c: Ctx<'_>, top: usize) -> Element<'_, Msg> {
    let on = c.m.wraps();
    let press = DiffMsg::Wrap {
        on: !on,
        top: Some(top),
    };
    let tip = if on {
        "Do not wrap lines"
    } else {
        "Wrap lines"
    };
    let button = kit::button::tool_toggle(c.l, Ui::ArrowUDownLeft, tip.into(), on, diff_msg(press));
    container(button).id(WRAP_ID).into()
}

fn find_bar(l: Look, find: &DiffFind, mode: Mode, top: usize) -> Element<'_, Msg> {
    let act = |a: FindAct| diff_msg(DiffMsg::Find(a));
    let count = match &find.hits {
        _ if find.query.is_empty() => String::new(),
        Some(h) => count_text(find.at, h.rows[mode.ix()].len()),
        None => "searching…".to_owned(),
    };
    let field = kit::input::input_submit(
        l,
        FIND_ID,
        None,
        "Find in diff",
        &find.query,
        move |t| act(FindAct::Query(t)),
        Some(act(FindAct::Step { back: false, top })),
    );
    let step = |icon: Ui, tip: &str, a: FindAct| {
        kit::button::small_tool(l, icon, tip.to_owned(), Some(act(a)))
    };
    let line = row![
        container(field).width(Length::FillPortion(3)),
        l.text(count)
            .size(l.meta())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::None),
        row![
            step(
                Ui::CaretUp,
                "Previous match",
                FindAct::Step { back: true, top }
            ),
            step(
                Ui::CaretDown,
                "Next match",
                FindAct::Step { back: false, top }
            ),
        ]
        .spacing(TOOL_GAP),
        space::horizontal(),
        step(Ui::X, "Close find", FindAct::Close),
    ]
    .spacing(GAP)
    .align_y(iced::alignment::Vertical::Center);
    container(line)
        .width(Length::Fill)
        .padding([0.0, PAD])
        .center_y(l.ctrl() + PAD)
        .into()
}

fn row_view(c: Ctx<'_>, r: usize) -> Element<'_, Msg> {
    let (l, doc) = (c.l, c.doc);
    match &doc.rows(c.mode)[r] {
        Row::Author => author(c),
        Row::Subject => card_line(
            l,
            doc.card.as_ref().map(|k| k.subject.as_str()),
            theme::TEXT_STRONG,
        ),
        Row::Body(i) => {
            let line = doc.card.as_ref().and_then(|k| k.body.get(*i));
            card_line(l, line.map(String::as_str), theme::TEXT)
        }
        Row::Note(s) => note_row(l, s),
        Row::FileHeader {
            file,
            added,
            removed,
        } => file_header(c, *file, *added, *removed),
        Row::ExcerptEdge {
            file,
            hunk,
            side,
            more,
        } => edge(c, (*file, *hunk), *side, *more),
        Row::Rule => rule(l),
        Row::HunkHead { file, hunk } => hunk_head(c, *file, *hunk),
        Row::Pair { left, right } => with_hover(c, r, pair(c, r, *left, *right)),
        Row::Line {
            kind,
            old,
            new,
            line,
        } => with_hover(c, r, stacked(c, r, *kind, (*old, *new), *line)),
    }
}

fn hunk_at(doc: &DiffDoc, file: usize, hunk: usize) -> Option<String> {
    let h = doc.files.get(file)?.hunks.get(hunk)?;
    Some(format!(
        "@@ -{},{} +{},{} @@",
        h.old_start, h.old_lines, h.new_start, h.new_lines
    ))
}

fn hunk_head(c: Ctx<'_>, file: usize, hunk: usize) -> Element<'_, Msg> {
    let l = c.l;
    let Some(at) = hunk_at(c.doc, file, hunk) else {
        return space().into();
    };
    let head = |t: &'static str| {
        container(
            l.text(t)
                .size(l.meta())
                .color(color(theme::TEXT_MUTED))
                .wrapping(Wrapping::None),
        )
        .center_x(NO_W)
    };
    let range = l
        .text(at)
        .font(theme::mono_font())
        .size(l.meta())
        .color(color(theme::TEXT_FAINT))
        .wrapping(Wrapping::None);
    let pad = space().width(code_pad(l));
    let line: Element<'_, Msg> = match c.mode {
        Mode::Stacked => row![space().width(BAR_W), head("Old"), head("New"), pad, range].into(),
        Mode::Mirror => row![
            row![space().width(BAR_W), head("Old"), pad, range].width(Length::Fill),
            row![space().width(BAR_W), head("New")].width(Length::Fill),
        ]
        .into(),
    };
    container(line)
        .center_y(l.row_h())
        .width(Length::Fill)
        .clip(true)
        .into()
}

fn author(c: Ctx<'_>) -> Element<'_, Msg> {
    let l = c.l;
    let Some(card) = &c.doc.card else {
        return space().into();
    };
    let mut when = card.date.clone();
    if !card.email.is_empty() {
        when = format!("{when} · {}", card.email);
    }
    let line = row![
        crate::glyphs::person(theme::TEXT_MUTED).view(GLYPH, 1.0),
        l.text(card.author.as_str())
            .color(color(theme::TEXT_STRONG))
            .wrapping(Wrapping::None),
        l.text(when)
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::None),
    ]
    .spacing(GAP)
    .padding([0.0, PAD])
    .align_y(iced::alignment::Vertical::Center);
    row_box(l, line, None)
}

fn card_line(l: Look, text: Option<&str>, tone: u32) -> Element<'_, Msg> {
    let t = l
        .text(text.unwrap_or_default())
        .color(color(tone))
        .wrapping(Wrapping::None);
    row_box(l, container(t).padding([0.0, PAD]), None)
}

fn note_row(l: Look, s: &str) -> Element<'_, Msg> {
    row_box(
        l,
        container(
            l.text(s)
                .color(color(theme::TEXT_MUTED))
                .wrapping(Wrapping::None),
        )
        .padding([0.0, PAD]),
        None,
    )
}

fn open_file(c: Ctx<'_>, file: usize) -> Element<'_, Msg> {
    let (tip, press) = match c.m.open_file_refusal(file) {
        None => (
            "Open File (Alt+Enter)".to_owned(),
            Some(diff_msg(DiffMsg::OpenFile {
                generation: c.m.latest(),
                file,
            })),
        ),
        Some(why) => (format!("Open File: {why}"), None),
    };
    kit::button::small_tool(c.l, Ui::ArrowSquareOut, tip, press)
}

fn file_act_icon(action: RepoAction) -> Ui {
    if action == RepoAction::Unstage {
        Ui::MinusCircle
    } else {
        Ui::PlusCircle
    }
}

fn file_header(c: Ctx<'_>, file: usize, added: u32, removed: u32) -> Element<'_, Msg> {
    let l = c.l;
    let folded = c.m.folded().contains(&file);
    let caret = if folded {
        Ui::CaretRight
    } else {
        Ui::CaretDown
    };
    let chevron = button(icons::ui::bare(caret, l.meta()).color(color(theme::TEXT_FAINT)))
        .padding(0)
        .style(|_, _| button::Style::default())
        .on_press(diff_msg(DiffMsg::FoldFile(file)));
    let (name, dir) = c.doc.name_and_dir(file);
    let path = c.doc.files.get(file).map_or("", |f| f.path());
    let path_text = row![
        l.text(name)
            .size(l.meta())
            .color(color(theme::TEXT))
            .wrapping(Wrapping::None),
        l.text(dir)
            .size(l.meta())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::None),
    ]
    .spacing(6);
    let mut line = row![
        chevron,
        icons::view(l, icons::for_file(path, None), l.ui, false),
        container(path_text).width(Length::Fill).clip(true),
        counts(l, added, removed),
    ]
    .spacing(GAP)
    .align_y(iced::alignment::Vertical::Center);
    let mut acts = row![].spacing(TOOL_GAP);
    if c.doc.key == DiffKey::Changes {
        acts = acts.push(changes_acts(c, file));
    } else if let Some((label, action)) = c.file_act {
        acts = acts.push(kit::button::small_tool(
            l,
            file_act_icon(action),
            label.to_owned(),
            Some(model::Msg::Action { action, top: 0 }.into()),
        ));
    }
    line = line.push(acts.push(open_file(c, file)));
    let h = l.row_h();
    column![
        container(line)
            .padding([0.0, PAD])
            .width(Length::Fill)
            .center_y(h - kit::line::HAIRLINE)
            .clip(true),
        kit::line::hline_strong(l),
    ]
    .height(h)
    .into()
}

fn card_section(doc: &DiffDoc, file: usize) -> Section {
    match doc.op_of(file) {
        HunkOp::Stage => Section::Unstaged,
        HunkOp::Unstage => Section::Staged,
        HunkOp::None => Section::Untracked,
    }
}

fn changes_acts(c: Ctx<'_>, file: usize) -> Element<'_, Msg> {
    let section = card_section(c.doc, file);
    let path = c.doc.files.get(file).map_or("", |f| f.path()).to_owned();
    let tool = |act: FileAct, icon: Ui, tip: &str| {
        let why = c.m.file_refusal(section, act);
        let press = why.is_none().then(|| {
            model::Msg::FileAct {
                generation: c.generation,
                section,
                path: path.clone(),
                act,
            }
            .into()
        });
        kit::button::small_tool(c.l, icon, why.unwrap_or_else(|| tip.to_owned()), press)
    };
    let toggle = FileAct::toggle(section);
    let (icon, tip) = if toggle == FileAct::Stage {
        (Ui::Check, "Stage Changes")
    } else {
        (Ui::Minus, "Unstage Changes")
    };
    row![
        tool(
            FileAct::Discard,
            Ui::ArrowCounterClockwise,
            "Discard Changes"
        ),
        tool(toggle, icon, tip),
    ]
    .spacing(TOOL_GAP)
    .into()
}

fn edge(c: Ctx<'_>, (file, hunk): (usize, usize), side: Side, more: u32) -> Element<'_, Msg> {
    let l = c.l;
    let glyph = match side {
        Side::Top => Ui::ArrowLineUp,
        Side::Bottom => Ui::ArrowLineDown,
    };
    let words = if more == 1 {
        "1 more line".to_owned()
    } else {
        format!("{more} more lines")
    };
    let press = diff_msg(DiffMsg::Expand {
        generation: c.generation,
        revision: c.doc.revision,
        file,
        hunk,
        side,
    });
    let label = row![
        icons::ui::bare(glyph, l.icon_sm()),
        l.text(words).size(l.meta()).wrapping(Wrapping::None),
    ]
    .spacing(6)
    .align_y(iced::alignment::Vertical::Center);
    let b = button(label)
        .padding([0, 6])
        .style(move |_, status| ghost_style(l, status))
        .on_press(press);
    let indent = iced::Padding {
        left: NO_W - 6.0,
        ..iced::Padding::ZERO
    };
    row_box(l, container(b).padding(indent), None)
}

fn ghost_style(l: Look, status: button::Status) -> button::Style {
    let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: hot.then(|| color(l.raised()).into()),
        text_color: color(if hot { theme::TEXT } else { theme::TEXT_FAINT }),
        border: Border {
            radius: l.radius_row().into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

pub(crate) fn rule<'a, M: 'a>(l: Look) -> Element<'a, M> {
    container(kit::line::hline(l))
        .height(l.row_h())
        .width(Length::Fill)
        .align_y(iced::alignment::Vertical::Center)
        .into()
}

fn with_hover<'a>(c: Ctx<'a>, r: usize, base: Element<'a, Msg>) -> Element<'a, Msg> {
    let Some((f, h)) = c.doc.hunk_starts(c.mode, r) else {
        return base;
    };
    let label = if c.doc.file_ops.is_empty() {
        c.action
    } else {
        c.m.hunk_label_for(c.doc.op_of(f))
    };
    let Some(label) = label else {
        return base;
    };
    let l = c.l;
    let raised = l.raised();
    let b = button(l.text(label).size(l.meta()).wrapping(Wrapping::None))
        .padding([2.0, PAD])
        .style(move |_, status| {
            let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(color(raised).into()),
                text_color: color(if hot { theme::TEXT_STRONG } else { theme::TEXT }),
                border: Border {
                    radius: l.radius_row().into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        })
        .on_press(model::Msg::Hunk(c.doc.revision, f, h).into());
    let ground = l.bg();
    let b = container(b).style(move |_| container::Style {
        background: Some(color(ground).into()),
        ..container::Style::default()
    });
    let top = container(b)
        .width(Length::Fill)
        .height(l.row_h())
        .align_x(iced::alignment::Horizontal::Right)
        .align_y(iced::alignment::Vertical::Center);
    hover(base, top)
}

pub(crate) fn line_bg(kind: LineKind) -> Option<Color> {
    match kind {
        LineKind::Added => Some(theme::alpha(theme::ADDED, ROW_TINT)),
        LineKind::Removed => Some(theme::alpha(theme::REMOVED, ROW_TINT)),
        LineKind::Context => None,
    }
}

pub(crate) fn bar_tone(kind: LineKind, modified: bool) -> Option<u32> {
    match kind {
        LineKind::Context => None,
        _ if modified => Some(theme::MODIFIED),
        LineKind::Removed => Some(theme::REMOVED),
        LineKind::Added => Some(theme::ADDED),
    }
}

pub(crate) fn bar<'a, M: 'a>(l: Look, tone: Option<u32>) -> Element<'a, M> {
    tall_bar(tone, l.row_h())
}

pub(crate) fn gutter_width() -> f32 {
    BAR_W + super::NO_W
}

pub(crate) fn tall_bar<'a, M: 'a>(tone: Option<u32>, height: f32) -> Element<'a, M> {
    container(space())
        .width(BAR_W)
        .height(height)
        .style(move |_| container::Style {
            background: tone.map(|t| color(t).into()),
            ..Default::default()
        })
        .into()
}

pub(crate) fn number_tone(kind: LineKind) -> u32 {
    bar_tone(kind, false).unwrap_or(theme::TEXT_FAINT)
}

pub(crate) fn number<'a, M: 'a>(l: Look, n: Option<u32>, tone: u32) -> Element<'a, M> {
    container(
        l.text(n.map(|n| n.to_string()).unwrap_or_default())
            .font(theme::mono_font())
            .size(l.mono)
            .color(color(tone)),
    )
    .width(NO_W)
    .align_x(iced::alignment::Horizontal::Right)
    .padding([0, 4])
    .into()
}

fn pieces(
    text: &str,
    spans: &[highlight::Span],
    tints: &[(Range<usize>, Color)],
) -> Vec<(Range<usize>, u32, Option<Color>)> {
    let segs = highlight::segments(text.len(), spans);
    let mut cuts: Vec<usize> = segs.iter().map(|(r, _)| r.start).collect();
    for (r, _) in tints {
        cuts.extend([r.start, r.end]);
    }
    cuts.push(text.len());
    cuts.retain(|&i| i <= text.len() && text.is_char_boundary(i));
    cuts.sort_unstable();
    cuts.dedup();
    let mut out = Vec::with_capacity(cuts.len());
    let mut seg = 0;
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        while seg + 1 < segs.len() && segs[seg].0.end <= a {
            seg += 1;
        }
        let fg = segs.get(seg).map_or(highlight::TEXT, |(_, c)| *c);
        let bg = tints
            .iter()
            .rev()
            .find(|(r, _)| r.start <= a && a < r.end)
            .map(|(_, c)| *c);
        out.push((a..b, fg, bg));
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Run {
    pub(super) x: f32,
    pub(super) w: f32,
    pub(super) color: Color,
}

pub(super) fn tint_runs(
    text: &str,
    tints: &[(Range<usize>, Color)],
    width: &dyn Fn(&str) -> f32,
) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for (r, _, bg) in pieces(text, &[], tints) {
        let Some(color) = bg else { continue };
        let x = width(&text[..r.start]);
        let end = width(&text[..r.end]);
        match runs.last_mut() {
            Some(last) if last.color == color && (last.x + last.w - x).abs() < 0.01 => {
                last.w = end - last.x;
            }
            _ => runs.push(Run {
                x,
                w: end - x,
                color,
            }),
        }
    }
    runs
}

fn line_tints(c: Ctx<'_>, ix: usize, kind: LineKind) -> Vec<(Range<usize>, Color)> {
    let line = &c.doc.lines[ix];
    let mut tints = Vec::new();
    if let Some(tone) = bar_tone(kind, false) {
        let tint = theme::alpha(tone, WORD_TINT);
        tints.extend(line.word.iter().map(|w| (w.clone(), tint)));
    }
    if let Some(found) = c.marks.and_then(|m| m.get(&ix)) {
        let tint = theme::alpha(theme::COMMIT, theme::SELECTION_TINT);
        tints.extend(found.iter().map(|r| (r.clone(), tint)));
    }
    tints
}

struct Drawn<'a> {
    text: &'a str,
    spans: Vec<highlight::Span>,
    tints: Vec<(Range<usize>, Color)>,
    tail: Option<String>,
    cut: bool,
    marker: Option<String>,
}

fn cut_fit(c: Ctx<'_>, kept: usize, total: usize) -> (usize, Option<String>) {
    let l = c.l;
    let Some(width) = c.width else {
        return (c.cols, Some(diff::marker(total - c.cols.min(kept))));
    };
    let room = code_width(l, width, c.mode);
    let reserve = mono_width(&diff::marker(total), l.mono) + 2.0 * code_pad(l);
    if room < reserve {
        return (c.cols, None);
    }
    let advance = mono_width("0", l.mono).max(1.0);
    let fit = crate::widgets::virtual_list::rows_in(room - reserve, advance, f32::floor);
    (fit, Some(diff::marker(total - fit.min(kept))))
}

fn drawn(c: Ctx<'_>, ix: usize, kind: LineKind) -> Drawn<'_> {
    let line = &c.doc.lines[ix];
    let (cols, marker) = if line.cut == 0 {
        (c.cols, None)
    } else {
        let kept = line.text.chars().count();
        cut_fit(c, kept, kept + line.cut)
    };
    let p = Prefix::new(&line.text, cols);
    let spans = line
        .spans
        .iter()
        .filter_map(|s| {
            let range = p.bytes(&s.range)?;
            Some(highlight::Span { range, ..*s })
        })
        .collect();
    let tints = line_tints(c, ix, kind)
        .into_iter()
        .filter_map(|(r, tone)| Some((p.bytes(&r)?, tone)))
        .collect();
    let whole = p.text.len() == line.text.len() && line.cut == 0;
    Drawn {
        text: p.text,
        spans,
        tints,
        tail: (whole && line.no_newline).then(|| diff::EOL.to_owned()),
        cut: line.cut > 0,
        marker,
    }
}

fn line_spans<'a>(d: &Drawn<'a>) -> Vec<Span<'a>> {
    let mut out: Vec<Span<'a>> = pieces(d.text, &d.spans, &[])
        .into_iter()
        .map(|(r, fg, _)| span(&d.text[r]).color(color(fg)))
        .collect();
    if let Some(t) = &d.tail {
        out.push(span(t.clone()).color(color(theme::TEXT_FAINT)));
    }
    out
}

fn cut_marker<'a>(l: Look, words: String) -> Element<'a, Msg> {
    let words = l
        .text(words)
        .font(theme::mono_font())
        .size(l.mono)
        .color(color(theme::TEXT_FAINT))
        .wrapping(Wrapping::None);
    container(words).padding([0.0, code_pad(l)]).into()
}

fn drawn_text<'a>(l: Look, d: &Drawn<'a>) -> Element<'a, Msg> {
    #[cfg(test)]
    SHAPED.with(|n| n.set(n.get() + d.text.chars().count()));
    let height = l.mono * LINE_REL;
    let text = rich_text(line_spans(d))
        .font(theme::mono_font())
        .size(l.mono)
        .line_height(iced::widget::text::LineHeight::Absolute(height.into()))
        .wrapping(Wrapping::None);
    if d.tints.is_empty() {
        return text.into();
    }
    let runs = tint_runs(d.text, &d.tints, &|t| mono_width(t, l.mono));
    stack![tint_layer(&runs, height), text].into()
}

fn code(c: Ctx<'_>, ix: usize, kind: LineKind, k: usize) -> Element<'_, Msg> {
    if k > 1 {
        return wrap::code(c, ix, kind, k);
    }
    let l = c.l;
    let d = drawn(c, ix, kind);
    let cell = container(drawn_text(l, &d)).padding([0.0, code_pad(l)]);
    if !d.cut {
        return cell.into();
    }
    let mut line = row![cell.width(Length::Fill).clip(true)];
    if let Some(words) = d.marker {
        line = line.push(cut_marker(l, words));
    }
    container(line).width(Length::Fill).clip(true).into()
}

pub(super) fn tint_layer<'a>(runs: &[Run], height: f32) -> Element<'a, Msg> {
    let mut layer = row![];
    let mut at = 0.0;
    for r in runs {
        let color = r.color;
        layer = layer.push(space().width((r.x - at).max(0.0)));
        layer = layer.push(
            container(space())
                .width(r.w)
                .height(height)
                .style(move |_| container::Style {
                    background: Some(color.into()),
                    ..Default::default()
                }),
        );
        at = r.x + r.w;
    }
    layer.into()
}

fn lines_of(c: Ctx<'_>, r: usize) -> usize {
    c.wrap.map_or(1, |w| w.lines(r))
}

fn line_box(l: Look, content: Element<'_, Msg>, bg: Option<Color>, k: usize) -> Element<'_, Msg> {
    if k <= 1 {
        return row_box(l, content, bg);
    }
    container(content)
        .width(Length::Fill)
        .height(wrap::tall(l, k))
        .clip(true)
        .style(move |_| container::Style {
            background: bg.map(Into::into),
            ..Default::default()
        })
        .into()
}

fn first_line(l: Look, el: Element<'_, Msg>, k: usize) -> Element<'_, Msg> {
    if k <= 1 {
        return el;
    }
    container(el).center_y(l.row_h()).into()
}

fn half(c: Ctx<'_>, cell: Option<Cell>, press: Option<Msg>, k: usize) -> Element<'_, Msg> {
    let l = c.l;
    let h = wrap::tall(l, k);
    let Some(cell) = cell else {
        return container(hatch(l, h))
            .width(Length::FillPortion(1))
            .height(h)
            .into();
    };
    let no = number(l, Some(cell.no), number_tone(cell.kind));
    let content = row![
        tall_bar(bar_tone(cell.kind, false), h),
        first_line(l, gutter(c, no, press, cell.no), k),
        code(c, cell.line, cell.kind, k),
    ];
    container(line_box(l, content.into(), line_bg(cell.kind), k))
        .width(Length::FillPortion(1))
        .into()
}

fn pair(c: Ctx<'_>, r: usize, left: Option<Cell>, right: Option<Cell>) -> Element<'_, Msg> {
    let k = lines_of(c, r);
    let mid = container(kit::line::vline(c.l)).height(wrap::tall(c.l, k));
    let press = open_at(c.doc, c.generation, c.mode, r, right.map(|x| x.no));
    let press = press.or_else(|| comment_at(c, r, CommentSide::New));
    let old = comment_at(c, r, CommentSide::Old);
    row![half(c, left, old, k), mid, half(c, right, press, k)].into()
}

fn stacked(
    c: Ctx<'_>,
    r: usize,
    kind: LineKind,
    (old, new): (Option<u32>, Option<u32>),
    line: usize,
) -> Element<'_, Msg> {
    let l = c.l;
    let modified = c.doc.lines[line].paired;
    let (sign, tone) = match kind {
        LineKind::Added => ("+", theme::ADDED),
        LineKind::Removed => ("-", theme::REMOVED),
        LineKind::Context => (" ", theme::TEXT_FAINT),
    };
    let no = number_tone(kind);
    let on_old = old.and_then(|n| Some((n, comment_at(c, r, CommentSide::Old)?)));
    let old_no = match on_old {
        Some((n, press)) => gutter(c, number(l, old, no), Some(press), n),
        None => number(l, old, no),
    };
    let press = open_at(c.doc, c.generation, c.mode, r, new);
    let press = press.or_else(|| new.and(comment_at(c, r, CommentSide::New)));
    let k = lines_of(c, r);
    let sign = l
        .text(sign)
        .font(theme::mono_font())
        .size(l.mono)
        .color(color(tone))
        .width(l.mono);
    let new_no = gutter(c, number(l, new, no), press, new.unwrap_or_default());
    let content = row![
        tall_bar(bar_tone(kind, modified), wrap::tall(l, k)),
        first_line(l, old_no, k),
        first_line(l, new_no, k),
        first_line(l, sign.into(), k),
        code(c, line, kind, k),
    ];
    line_box(l, content.into(), line_bg(kind), k)
}

fn comment_at(c: Ctx<'_>, r: usize, side: CommentSide) -> Option<Msg> {
    let (session, pair) = c.review?;
    model::cell_of(c.doc, c.mode, r, side)?;
    let m = model::ReviewMsg::Gutter {
        session,
        pair,
        row: r,
        side,
    };
    Some(model::Msg::Review(m).into())
}

fn gutter<'a>(c: Ctx<'a>, no: Element<'a, Msg>, press: Option<Msg>, line: u32) -> Element<'a, Msg> {
    let review = c.review.is_some() && press.is_some();
    let el = opens(no, press);
    if !review {
        return el;
    }
    let tip = format!("Comment on line {line}");
    kit::button::with_tip(c.l, el, tip, iced::widget::tooltip::Position::Top)
}

pub(super) fn open_at(
    doc: &DiffDoc,
    generation: u64,
    mode: Mode,
    ix: usize,
    new: Option<u32>,
) -> Option<Msg> {
    if !matches!(doc.key, DiffKey::Path { .. }) {
        return None;
    }
    let file = doc.files.get(doc.file_at(mode, ix)?)?;
    let path = file.new_path.clone()?;
    Some(
        model::Msg::OpenFromDiff {
            generation,
            rel: path,
            line: new?,
        }
        .into(),
    )
}

#[cfg(test)]
mod slow;
#[cfg(test)]
mod tests;
