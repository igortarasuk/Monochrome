use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{canvas, column, container, mouse_area, row, space, tooltip};
use iced::{Element, Length, Task};
use mono_git::read::RefScope;

use super::chrome::mono_width;
use super::explorer_view::{lead, state_letter};
use super::log::{Chip, ChipKind, GraphCell, LANE_W, LogDoc, hidden_edges, lane_colour, lanes_in};
use super::model::{self, DetailDoc, DetailRow, HistoryMsg};
use super::{List, Msg, RepoView, faint};
use crate::icons::{self, ui::Ui};
use crate::kit;
use crate::kit::row::{BAR, BAR_PAD, RowState, caret, list_button, list_row};
use crate::layout::elide_to;
use crate::theme::{self, Look, color};
use crate::widgets::menu::{self, Placement, Trigger};
use crate::widgets::tag::{tag, tag_width};

pub(crate) const SCOPES: [(&str, RefScope); 3] = [
    ("Current branch", RefScope::Head),
    ("All branches", RefScope::Standard),
    ("All refs", RefScope::All),
];

pub(crate) const SEARCH_ID: &str = "repo-history-search";

const GRAPH_W: f32 = 240.0;
const DATE_W: f32 = 150.0;
const AUTHOR_W: f32 = 160.0;
const COMMIT_W: f32 = 90.0;
const DETAIL_W: f32 = 360.0;
const DESC_MIN: f32 = 160.0;
const CELL_PAD: f32 = 6.0;
const GAP: f32 = 4.0;
const GLYPH: f32 = 12.0;
const MIN_LANES: usize = 3;
const PAD: f32 = theme::MAX_PAD;
const BAR_GAP: f32 = theme::MAX_PAD;
const TOOL_GAP: f32 = 2.0;
const HEAD_PAD: f32 = 4.0;
const LIST_INSET: f32 = 4.0;
const ROW_EDGE: f32 = BAR + 2.0 * BAR_PAD;

pub(crate) fn scaled(l: Look, base: f32) -> f32 {
    (base * l.ui / 13.0).round()
}

pub(crate) fn detail_width(l: Look) -> f32 {
    scaled(l, DETAIL_W)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Columns {
    pub graph: f32,
    pub desc: f32,
    pub date: Option<f32>,
    pub author: Option<f32>,
    pub commit: f32,
}

fn graph_floor(l: Look) -> f32 {
    let lanes = crate::widgets::virtual_list::px(MIN_LANES, LANE_W);
    lanes.max(kit::section::label_width(l, "Graph").ceil() + 2.0 * CELL_PAD)
}

pub(crate) fn columns(l: Look, width: f32, lanes: usize) -> Columns {
    let commit = scaled(l, COMMIT_W);
    let min = scaled(l, DESC_MIN);
    let floor = graph_floor(l);
    let need = (crate::widgets::virtual_list::px(lanes.max(MIN_LANES), LANE_W) + 2.0 * CELL_PAD)
        .max(floor);
    let mut c = Columns {
        graph: need.min(scaled(l, GRAPH_W)),
        desc: 0.0,
        date: Some(scaled(l, DATE_W)),
        author: Some(scaled(l, AUTHOR_W)),
        commit,
    };
    let fixed = |c: &Columns| c.graph + c.commit + c.date.unwrap_or(0.0) + c.author.unwrap_or(0.0);
    if width - fixed(&c) < min {
        c.author = None;
    }
    if width - fixed(&c) < min {
        c.date = None;
    }
    if width - fixed(&c) < min {
        c.graph = (width - commit - min).clamp(floor, c.graph);
    }
    c.desc = (width - fixed(&c)).max(0.0);
    c
}

pub(crate) fn chip_label(c: &Chip) -> String {
    match c.kind {
        ChipKind::Branch { head: true } => format!("HEAD → {}", c.text),
        ChipKind::Remote => format!("☁ {}", c.text),
        ChipKind::Branch { head: false } | ChipKind::Tag | ChipKind::Head => c.text.clone(),
    }
}

pub(crate) fn chip_tone(l: Look, c: &Chip, lane: u32) -> u32 {
    match c.kind {
        ChipKind::Branch { head: true } | ChipKind::Head => theme::COMMIT,
        ChipKind::Remote => l.ink_muted(),
        ChipKind::Tag => theme::TAG,
        ChipKind::Branch { head: false } => lane,
    }
}

pub(crate) fn fit_chips(
    labels: &[String],
    room: f32,
    width: &dyn Fn(&str) -> f32,
) -> (Option<String>, Option<String>) {
    let Some(first) = labels.first() else {
        return (None, None);
    };
    let more = (labels.len() > 1).then(|| format!("+{}", labels.len() - 1));
    let left = room - more.as_deref().map_or(0.0, |m| width(m) + GAP);
    (Some(elide_to(first, left, width)), more)
}

fn chip_width(l: Look, text: &str) -> f32 {
    tag_width(l, text)
}

fn cut(l: Look, s: &str, room: f32) -> String {
    elide_to(s, room, &|t| super::chrome::ui_width(t, l.ui))
}

fn cell<'a>(l: Look, w: f32, content: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    container(content)
        .width(w)
        .height(l.row_h())
        .padding([0.0, CELL_PAD])
        .align_y(Vertical::Center)
        .clip(true)
        .into()
}

fn history(m: HistoryMsg) -> Msg {
    model::Msg::History(m).into()
}

fn muted<'a>(l: Look, s: impl Into<String>) -> iced::widget::Text<'a> {
    l.text(s.into())
        .color(color(l.ink_muted()))
        .wrapping(Wrapping::None)
}

fn meta<'a>(l: Look, s: impl Into<String>) -> iced::widget::Text<'a> {
    muted(l, s).size(l.meta())
}

fn side<'a>(l: Look, content: impl Into<Element<'a, Msg>>, width: f32) -> Element<'a, Msg> {
    let tone = l.surface();
    container(content)
        .width(width)
        .height(Length::Fill)
        .clip(true)
        .style(move |_| kit::line::fill(tone))
        .into()
}

#[derive(Clone, Copy)]
struct RowCtx<'a> {
    l: Look,
    doc: &'a LogDoc,
    cols: Columns,
    shown: Option<&'a [usize]>,
    selected: Option<&'a str>,
    hovered: Option<&'a str>,
    focused: bool,
    generation: u64,
    cards: Option<&'a model::BranchDoc>,
    cards_live: Option<u64>,
}

fn description(c: RowCtx<'_>, ix: usize, selected: bool) -> Element<'_, Msg> {
    let (l, doc) = (c.l, c.doc);
    let room = (c.cols.desc - 2.0 * CELL_PAD).max(0.0);
    let hue = lane_colour(doc.graph.rows[ix].lane);
    let chips = &doc.refs[ix];
    let labels: Vec<String> = chips.iter().map(chip_label).collect();
    let branch = chips
        .first()
        .filter(|c| matches!(c.kind, ChipKind::Branch { .. }));
    let mr = branch.and_then(|chip| {
        c.cards
            .and_then(|d| super::mr_view::branch_mr(d, &chip.text))
    });
    let mr_w = mr.map_or(0.0, |mr| {
        let (word, _) = crate::widgets::tag::mr_look(mr.state);
        chip_width(l, &format!("MR !{} {word}", mr.number)) + GAP
    });
    let half = (room / 2.0 - mr_w).max(0.0);
    let (first, more) = fit_chips(&labels, half, &|t| chip_width(l, t));
    let mut line = row![].spacing(GAP).align_y(Vertical::Center);
    let mut used = 0.0;
    if let (Some(text), Some(chip)) = (first, chips.first()) {
        used += chip_width(l, &text) + GAP;
        let mut tags = row![tag(l, text, chip_tone(l, chip, hue), chip.default)].spacing(GAP);
        if let Some(mr) = mr {
            used += mr_w;
            let press = c.cards_live.map(|generation| {
                model::Msg::OpenMr {
                    generation,
                    url: mr.url.clone(),
                }
                .into()
            });
            tags = tags.push(super::mr_view::mr_chip(l, mr, press));
        }
        if let Some(m) = more {
            used += chip_width(l, &m) + GAP;
            tags = tags.push(tag(l, m, l.ink_muted(), false));
        }
        let all = labels.join("\n");
        line = line.push(kit::tip::with_tip(l, tags, all, tooltip::Position::Bottom));
    }
    let upstream = doc.upstream_tag_of(ix);
    if let Some(t) = upstream {
        used += chip_width(l, t) + GAP;
        line = line.push(tag(l, t, l.ink_muted(), false));
    }
    let subject = cut(l, &doc.commits[ix].subject, (room - used).max(0.0));
    let tone = subject_tone(l, selected, upstream.is_some());
    line = line.push(l.text(subject).color(color(tone)).wrapping(Wrapping::None));
    cell(l, c.cols.desc, line)
}

fn subject_tone(l: Look, selected: bool, upstream_only: bool) -> u32 {
    match (selected, upstream_only) {
        (true, _) => l.ink_strong(),
        (false, true) => l.ink_muted(),
        (false, false) => l.ink(),
    }
}

fn table_row(c: RowCtx<'_>, ix: usize) -> Element<'_, Msg> {
    let (l, doc, cols) = (c.l, c.doc, c.cols);
    let commit = &doc.commits[ix];
    let on = c.selected == Some(commit.id.as_str());
    let over = c.hovered == Some(commit.id.as_str());
    let graph = canvas(GraphCell {
        row: &doc.graph.rows[ix],
        head: doc.head == Some(ix),
        current: doc.current_lane(),
        columns: lanes_in(cols.graph - 2.0 * CELL_PAD),
        hidden: hidden_edges(&doc.graph.rows[ix], c.shown),
        border: l.border(),
    })
    .width((cols.graph - 2.0 * CELL_PAD).max(LANE_W))
    .height(l.row_h());
    let mut line = row![cell(l, cols.graph, graph), description(c, ix, on)];
    if let Some(w) = cols.date {
        line = line.push(cell(l, w, muted(l, doc.dates[ix].as_str())));
    }
    if let Some(w) = cols.author {
        let name = cut(l, &commit.author, w - 2.0 * CELL_PAD - GLYPH - GAP);
        let who = row![
            crate::glyphs::person(l.ink_muted()).view(GLYPH, 1.0),
            l.text(name).wrapping(Wrapping::None),
        ]
        .spacing(GAP)
        .align_y(Vertical::Center);
        line = line.push(cell(l, w, who));
    }
    let short = l
        .text(doc.short[ix].as_str())
        .font(theme::mono_font())
        .size(l.mono)
        .color(color(l.ink_muted()))
        .wrapping(Wrapping::None);
    line = line.push(cell(l, cols.commit, short));
    let state = RowState::of(on, c.focused, over);
    let body = list_row(l, line.height(l.row_h()), state);
    let (id, generation) = (commit.id.clone(), c.generation);
    let open = HistoryMsg::OpenDiff {
        generation,
        id: id.clone(),
    };
    let area = mouse_area(body)
        .on_press(history(HistoryMsg::Select(id.clone())))
        .on_double_click(history(open))
        .on_enter(Msg::HistoryHover(id.clone(), true))
        .on_exit(Msg::HistoryHover(id.clone(), false))
        .interaction(iced::mouse::Interaction::Pointer);
    Trigger::new(area, move |at| {
        history(HistoryMsg::Menu {
            generation,
            id: id.clone(),
            at: (at.x, at.y),
        })
    })
    .into()
}

fn header(l: Look, cols: Columns) -> Element<'static, Msg> {
    let label = |s: &'static str| kit::section::label_text(l, s);
    let mut line = row![
        cell(l, cols.graph, label("Graph")),
        cell(l, cols.desc, label("Description")),
    ];
    if let Some(w) = cols.date {
        line = line.push(cell(l, w, label("Date")));
    }
    if let Some(w) = cols.author {
        line = line.push(cell(l, w, label("Author")));
    }
    line = line.push(cell(l, cols.commit, label("Commit")));
    container(line)
        .width(Length::Fill)
        .padding(iced::Padding {
            left: BAR + BAR_PAD,
            right: BAR_PAD,
            ..iced::Padding::ZERO
        })
        .clip(true)
        .into()
}

fn small<'a>(l: Look, icon: Ui, tip: &str, press: Msg) -> Element<'a, Msg> {
    kit::button::small_tool(l, icon, tip.to_owned(), Some(press))
}

impl RepoView {
    pub(crate) fn history_tab(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let mut top = column![self.history_search(l), kit::line::hline(l)];
        if let Some(n) = m.notice() {
            top = top.push(
                container(
                    l.text(n.to_owned())
                        .color(color(l.ink_muted()))
                        .wrapping(Wrapping::WordOrGlyph),
                )
                .padding([HEAD_PAD, PAD]),
            );
        }
        let table: Element<'_, Msg> = match m.log.get() {
            Some(doc) => {
                iced::widget::responsive(move |size| self.history_table(l, doc, size.width)).into()
            }
            None if m.no_repo() => faint(l, model::NO_REPO),
            None if m.start_failed => faint(l, "no repository"),
            None => faint(l, "reading log…"),
        };
        let mut body =
            row![container(table).width(Length::Fill).height(Length::Fill)].height(Length::Fill);
        if let Some(id) = m.history.selected.as_deref() {
            body = body.push(kit::line::vline(l)).push(self.detail_pane(l, id));
        }
        top.push(body).height(Length::Fill).into()
    }

    fn history_search(&self, l: Look) -> Element<'_, Msg> {
        let h = &self.model.history;
        let field = kit::input::input_submit(
            l,
            SEARCH_ID,
            Some(Ui::MagnifyingGlass),
            "Search commits…",
            &h.query,
            |q| history(HistoryMsg::Query(q)),
            Some(history(HistoryMsg::Step { back: false })),
        );
        let mut bar = row![container(field).width(Length::Fill)]
            .spacing(BAR_GAP)
            .align_y(Vertical::Center);
        for (label, scope) in SCOPES {
            bar = bar.push(kit::chip::choice(
                l,
                label,
                h.scope == scope,
                history(HistoryMsg::Scope(scope)),
            ));
        }
        let mut tools = row![].spacing(TOOL_GAP).align_y(Vertical::Center);
        if let Some((at, n)) = self.model.history_count() {
            bar = bar.push(meta(l, format!("{at}/{n}")));
            let step = |icon, tip: &str, back| {
                kit::button::tool_button(
                    l,
                    icon,
                    tip.to_owned(),
                    Some(history(HistoryMsg::Step { back })),
                )
            };
            tools = tools
                .push(step(Ui::CaretUp, "Previous match", true))
                .push(step(Ui::CaretDown, "Next match", false));
        }
        tools = tools.push(kit::button::tool_toggle(
            l,
            Ui::TextAa,
            "Match case".into(),
            h.case,
            history(HistoryMsg::Case),
        ));
        container(bar.push(tools))
            .width(Length::Fill)
            .padding([0.0, PAD])
            .center_y(l.header())
            .into()
    }

    fn history_table<'a>(&'a self, l: Look, doc: &'a LogDoc, width: f32) -> Element<'a, Msg> {
        let m = &self.model;
        let cols = columns(l, (width - ROW_EDGE).max(0.0), doc.graph.lane_count);
        let shown = m.history_rows();
        let n = shown.map_or(doc.commits.len(), <[usize]>::len);
        let c = RowCtx {
            l,
            doc,
            cols,
            shown,
            selected: m.history.selected.as_deref(),
            hovered: self.pointer.history_hover.as_deref(),
            focused: !m.takes_keys() && m.ask.is_none(),
            generation: m.log.generation(),
            cards: m
                .branch_state
                .branches
                .get()
                .map(std::convert::AsRef::as_ref),
            cards_live: m
                .branches_live()
                .then(|| m.branch_state.branches.generation()),
        };
        let list: Element<'a, Msg> = if m.history_filtering() {
            faint(l, "filtering…")
        } else if n == 0 {
            faint(l, "no commit matches")
        } else {
            self.lists.history.view(
                n,
                move |ix| table_row(c, shown.map_or(ix, |rows| rows[ix])),
                |v| Msg::Scrolled(List::History, v),
            )
        };
        column![header(l, cols), list].height(Length::Fill).into()
    }

    fn detail_pane<'a>(&'a self, l: Look, id: &'a str) -> Element<'a, Msg> {
        let m = &self.model;
        if m.history.folded {
            let unfold = small(
                l,
                Ui::CaretLeft,
                "Show the commit",
                history(HistoryMsg::Fold),
            );
            let head = container(unfold).center_x(l.ctrl()).center_y(l.row_h());
            return side(l, column![head], l.ctrl());
        }
        let w = detail_width(l);
        let room = w - 2.0 * PAD;
        let head = row![
            small(
                l,
                Ui::CaretRight,
                "Fold the commit",
                history(HistoryMsg::Fold)
            ),
            space::horizontal(),
            small(l, Ui::X, "Close the commit", history(HistoryMsg::Close)),
        ]
        .height(l.row_h())
        .align_y(Vertical::Center);
        let log = m.log.get();
        let commit = log.and_then(|d| d.row_of(id).map(|r| (d, r)));
        let detail = m.history.detail(id);
        let author = detail
            .map(|d| d.detail.author.clone())
            .or_else(|| commit.map(|(d, r)| d.commits[r].author.clone()))
            .unwrap_or_default();
        let date = detail
            .map(|d| d.date.clone())
            .or_else(|| commit.map(|(d, r)| d.dates[r].clone()))
            .unwrap_or_default();
        let who = row![
            crate::glyphs::person(l.ink_muted()).view(GLYPH, 1.0),
            l.text(cut(l, &author, room - GLYPH - GAP))
                .color(color(l.ink_strong()))
                .wrapping(Wrapping::None),
        ]
        .spacing(GAP)
        .height(l.row_h())
        .align_y(Vertical::Center);
        let mut about = column![who, meta(l, date)].spacing(GAP);
        if let Some(d) = detail {
            about = about.push(meta(
                l,
                elide_to(&d.detail.mail, room, &|t| {
                    super::chrome::ui_width(t, l.meta())
                }),
            ));
        }
        let copy = small(
            l,
            Ui::Copy,
            "Copy commit id",
            history(HistoryMsg::Copy(id.to_owned())),
        );
        let full = elide_to(id, room - l.chip() - GAP, &|t| mono_width(t, l.meta()));
        about = about.push(
            row![
                l.text(full)
                    .font(theme::mono_font())
                    .size(l.meta())
                    .color(color(l.ink_muted()))
                    .wrapping(Wrapping::None),
                space::horizontal(),
                copy
            ]
            .spacing(GAP)
            .align_y(Vertical::Center),
        );
        let subject = detail
            .map(|d| d.detail.subject.clone())
            .or_else(|| commit.map(|(d, r)| d.commits[r].subject.clone()))
            .unwrap_or_default();
        let mut message = column![
            l.text(subject)
                .color(color(l.ink_strong()))
                .wrapping(Wrapping::WordOrGlyph)
        ]
        .spacing(GAP);
        let generation = m.log.generation();
        let mut files = None;
        match (detail, m.history.failure(id)) {
            (Some(d), _) => {
                if !d.detail.body.is_empty() {
                    message = message.push(message_body(l, d));
                }
                files = Some(self.changed_files(l, d, id, generation));
            }
            (None, Some(e)) => {
                message = message.push(
                    l.text(format!("{}: {}", e.title, e.detail))
                        .color(color(theme::ERROR))
                        .wrapping(Wrapping::WordOrGlyph),
                );
            }
            (None, None) => message = message.push(faint(l, "reading the commit…")),
        }
        let mut col = column![
            container(head).padding([0.0, HEAD_PAD]),
            container(about).padding([0.0, PAD]),
            kit::section::section_label(l, "Message", None),
            container(message).padding([0.0, PAD]),
        ]
        .height(Length::Fill);
        if let Some(files) = files {
            col = col.push(files);
        }
        side(l, col, w)
    }

    fn changed_files<'a>(
        &'a self,
        l: Look,
        d: &'a DetailDoc,
        id: &'a str,
        generation: u64,
    ) -> Element<'a, Msg> {
        let n = d.detail.files.len();
        let noun = if n == 1 {
            "Changed File"
        } else {
            "Changed Files"
        };
        let open = HistoryMsg::OpenDiff {
            generation,
            id: id.to_owned(),
        };
        let count = |s: String, tone: u32| {
            l.text(s)
                .font(theme::mono_font())
                .size(l.meta())
                .color(color(tone))
                .wrapping(Wrapping::None)
        };
        let trailing = row![
            count(format!("+{}", d.added), theme::ADDED),
            count(format!("−{}", d.removed), theme::REMOVED),
            small(l, Ui::ArrowSquareOut, "Open diff", history(open)),
        ]
        .spacing(GAP)
        .align_y(Vertical::Center);
        let label = kit::section::section_label(l, &format!("{n} {noun}"), Some(trailing.into()));
        let list = self.lists.detail.view(
            d.rows.len(),
            |ix| file_row(l, d, &d.rows[ix], id, generation),
            |v| Msg::Scrolled(List::HistoryFiles, v),
        );
        column![
            container(label).clip(true),
            container(list)
                .padding([0.0, LIST_INSET])
                .height(Length::Fill)
        ]
        .height(Length::Fill)
        .into()
    }

    pub(crate) fn history_menu_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        let open = self.model.history.menu.as_ref()?;
        let items = self.model.history_menu_items();
        let (x, y) = open.at;
        let view = menu::view_plain(
            l,
            items,
            self.model.menu_nav.clone(),
            Placement::At(iced::Point::new(x, y)),
        );
        Some(view.map(|m| match m {
            menu::Msg::Act(act) => history(HistoryMsg::Pick(act)),
            menu::Msg::Hover(path) | menu::Msg::Open(path) => model::Msg::MenuHover(path).into(),
            menu::Msg::Dismiss => model::Msg::Escape.into(),
        }))
    }
    pub(super) fn history_pointed(&mut self, id: String, on: bool) -> Task<Msg> {
        if on {
            let rows = self.history_rows_key();
            self.pointer.history_hover_at = self.history_slot(&id).map(|s| (s, rows));
            self.pointer.history_hover = Some(id);
        } else if self.pointer.history_hover.as_ref() == Some(&id) {
            self.pointer.history_hover = None;
            self.pointer.history_hover_at = None;
        }
        Task::none()
    }
}

fn message_body(l: Look, d: &DetailDoc) -> Element<'_, Msg> {
    let text = d.detail.body.join("\n");
    let mut t = l
        .text(text)
        .color(color(l.ink()))
        .wrapping(Wrapping::WordOrGlyph);
    if d.listy {
        t = t.font(theme::mono_font()).size(l.mono);
    }
    container(crate::kit::scroll::vertical(t).height(Length::Shrink))
        .max_height(l.row_h() * 8.0)
        .into()
}

fn file_row<'a>(
    l: Look,
    d: &'a DetailDoc,
    r: &'a DetailRow,
    id: &'a str,
    generation: u64,
) -> Element<'a, Msg> {
    let name = |text: &'a str, tone: u32| {
        container(l.text(text).color(color(tone)).wrapping(Wrapping::None))
            .width(Length::Fill)
            .clip(true)
    };
    match r {
        DetailRow::Dir { name: n, depth } => {
            let icon = icons::folder(l, true, l.ui, false);
            let face =
                lead(l, *depth, None, caret(l, false, false, None), icon).push(name(n, l.ink()));
            list_row(l, face, RowState::Rest)
        }
        DetailRow::File {
            name: n,
            depth,
            file,
        } => {
            let f = &d.detail.files[*file];
            let mark = model::marker_of(f.kind);
            let tone = theme::marker(mark);
            let icon = icons::view(l, icons::for_file(&f.path, None), l.ui, false);
            let face = lead(l, *depth, None, caret(l, false, false, None), icon)
                .push(name(n, tone))
                .push(state_letter(l, mark, tone));
            let press = HistoryMsg::OpenFile {
                generation,
                id: id.to_owned(),
                path: f.path.clone(),
            };
            list_button(l, face, RowState::Rest, Some(history(press)))
        }
    }
}

#[cfg(test)]
mod tests;
