use iced::alignment::{Horizontal, Vertical};
use iced::widget::text::{Span as Piece, Wrapping};
use iced::widget::{column, container, responsive, rich_text, row, space, span};
use iced::{Color, Element, Length};

use super::model::{self, CAPPED, Mode, Nav, ProjectHit, Row};
use super::{Msg, SearchView};
use crate::icons::{self, ui::Ui};
use crate::keymap;
use crate::kit::{self, row::RowState};
use crate::layout::elide_to;
use crate::theme::{self, Look, color};
use crate::views::repo::accent_runs;
use crate::views::repo::chrome::{ui_width, width_in};
use crate::widgets::alt_guard::alt_guard;
use mono_core::store::sessions::SessionHit;

pub(crate) const QUERY_ID: &str = "global-search-query";

pub(crate) const MODES_ID: &str = "global-search-modes";

const PLACEHOLDER: &str = "Search projects, files and sessions";

fn msg(m: model::Msg) -> Msg {
    Msg::Model(m)
}

pub(crate) fn heights(l: Look, rows: &[Row]) -> Vec<f32> {
    rows.iter()
        .map(|r| match r {
            Row::Heading(..) => l.row_h() + kit::section::TOP,
            Row::File(_) | Row::Session(_) => l.row2(),
            Row::Project(_) | Row::Capped => l.row_h(),
        })
        .collect()
}

fn accented<'a>(l: Look, text: &str, at: &[usize], tone: Color) -> Element<'a, Msg> {
    if at.is_empty() {
        return l
            .text(text.to_owned())
            .color(tone)
            .wrapping(Wrapping::None)
            .into();
    }
    let pieces: Vec<Piece<'static>> = accent_runs(text, at)
        .into_iter()
        .map(|(piece, hit)| span(piece).color(if hit { color(theme::ACCENT) } else { tone }))
        .collect();
    rich_text(pieces)
        .size(l.ui)
        .font(theme::ui_font())
        .wrapping(Wrapping::None)
        .into()
}

fn line<'a>(l: Look, s: &str, tone: u32) -> Element<'a, Msg> {
    container(
        l.text(s.to_owned())
            .size(l.meta())
            .color(color(tone))
            .wrapping(Wrapping::None),
    )
    .width(Length::Fill)
    .clip(true)
    .into()
}

fn wrapped<'a>(l: Look, s: impl Into<String>, tone: u32) -> iced::widget::Text<'a> {
    l.text(s.into())
        .color(color(tone))
        .align_x(Horizontal::Center)
        .wrapping(Wrapping::WordOrGlyph)
}

fn centred<'a>(l: Look, title: &str) -> Element<'a, Msg> {
    container(wrapped(l, title, theme::TEXT_MUTED))
        .center(Length::Fill)
        .into()
}

fn empty_state<'a>(l: Look) -> Element<'a, Msg> {
    let keys = Mode::ALL.map(|m| keymap::search_mode_chord(m).label());
    let widest = |ws: &mut dyn Iterator<Item = f32>| ws.fold(0.0_f32, f32::max).ceil();
    let label_w = widest(&mut Mode::ALL.iter().map(|m| ui_width(m.title(), l.ui)));
    let key_w = widest(
        &mut keys
            .iter()
            .map(|k| width_in(k, l.meta(), theme::mono_font())),
    );
    let w = kit::row::BAR + kit::row::BAR_PAD + label_w + kit::row::GAP + key_w + kit::row::PAD;
    let mut rows = column![].align_x(Horizontal::Center);
    for (mode, key) in Mode::ALL.into_iter().zip(keys) {
        let line = row![
            l.text(mode.title())
                .color(color(theme::TEXT_MUTED))
                .wrapping(Wrapping::None)
                .width(label_w),
            l.text(key)
                .size(l.meta())
                .color(color(theme::TEXT_FAINT))
                .font(theme::mono_font())
                .wrapping(Wrapping::None),
        ]
        .spacing(kit::row::GAP)
        .align_y(Vertical::Center);
        let press = Some(msg(model::Msg::Mode(mode)));
        rows = rows.push(container(kit::row::list_button(l, line, RowState::Rest, press)).width(w));
    }
    let project =
        keymap::chord_for(keymap::Action::SearchProject).map_or_else(String::new, |c| c.label());
    let hint = wrapped(
        l,
        format!("{project} searches text inside one project"),
        theme::TEXT_FAINT,
    )
    .size(l.meta());
    let say = wrapped(l, PLACEHOLDER, theme::TEXT_MUTED);
    container(
        column![say, rows, hint]
            .spacing(kit::row::GAP)
            .align_x(Horizontal::Center),
    )
    .center(Length::Fill)
    .into()
}

fn project_row<'a>(
    l: Look,
    p: &ProjectHit,
    state: RowState,
    width: f32,
    press: Msg,
) -> Element<'a, Msg> {
    let t = kit::row::tones(state.selected(), true);
    let room = kit::row::two_line_room(l, width);
    let meta = |s: &str| ui_width(s, l.meta());
    let group = p.group.as_deref().unwrap_or("");
    let group_room = (room / 3.0).min(meta(group));
    let name_room = if group.is_empty() {
        room
    } else {
        (room - group_room - kit::row::GAP).max(0.0)
    };
    let name = elide_to(&p.name, name_room, &|s| ui_width(s, l.ui));
    let line = row![
        icons::ui::bare(Ui::Folder, l.icon()).color(t.icon),
        l.text(name).color(t.label).wrapping(Wrapping::None),
        space::horizontal(),
        l.text(elide_to(group, group_room, &meta))
            .size(l.meta())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::None),
    ]
    .spacing(kit::row::GAP)
    .padding(iced::Padding::ZERO.right(kit::row::SCROLLBAR))
    .align_y(Vertical::Center);
    kit::row::list_button(l, line, state, Some(press))
}

fn file_row<'a>(
    l: Look,
    f: &model::FileHit,
    state: RowState,
    width: f32,
    press: Msg,
) -> Element<'a, Msg> {
    let t = kit::row::tones(state.selected(), true);
    let room = kit::row::two_line_room(l, width);
    let shown = elide_to(&f.path, room, &|s| ui_width(s, l.ui));
    let keep = shown.chars().count() - usize::from(shown != f.path);
    let at: Vec<usize> = f.matched.iter().copied().filter(|&i| i < keep).collect();
    kit::row::two_line_row(
        l,
        icons::view(l, icons::for_file(&f.path, None), l.ui, false),
        accented(l, &shown, &at, t.label),
        kit::row::fit_meta(l, &[&f.project], room),
        None,
        state,
        Some(press),
    )
}

fn session_row<'a>(
    l: Look,
    s: &SessionHit,
    state: RowState,
    width: f32,
    press: Msg,
) -> Element<'a, Msg> {
    let t = kit::row::tones(state.selected(), true);
    let room = kit::row::two_line_room(l, width);
    let project = s.repo_name.as_deref().unwrap_or("no project");
    let excerpt = s.excerpt.as_ref().map_or("", |e| e.text.as_str());
    let title = elide_to(&s.title, room, &|x| ui_width(x, l.ui));
    kit::row::two_line_row(
        l,
        icons::ui::bare(Ui::Sparkle, l.icon()).color(t.icon).into(),
        l.text(title).color(t.label).wrapping(Wrapping::None).into(),
        kit::row::fit_meta(l, &[project, excerpt], room),
        None,
        state,
        Some(press),
    )
}

fn capped<'a>(l: Look) -> Element<'a, Msg> {
    container(
        l.text(CAPPED)
            .size(l.meta())
            .color(color(theme::TEXT_FAINT))
            .wrapping(Wrapping::None),
    )
    .width(Length::Fill)
    .padding([0.0, kit::row::PAD])
    .center_y(l.row_h())
    .clip(true)
    .into()
}

impl SearchView {
    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let input = alt_guard(kit::input::input_submit(
            l,
            QUERY_ID,
            Some(Ui::MagnifyingGlass),
            PLACEHOLDER,
            m.query(),
            |q| msg(model::Msg::Query(q)),
            Some(msg(model::Msg::Key(Nav::Enter))),
        ));
        let modes = Mode::ALL
            .into_iter()
            .fold(row![].spacing(kit::row::GAP), |bar, mode| {
                bar.push(kit::chip::choice(
                    l,
                    mode.title(),
                    mode == m.mode(),
                    msg(model::Msg::Mode(mode)),
                ))
            })
            .wrap()
            .vertical_spacing(kit::row::GAP);
        let body: Element<'_, Msg> = if !m.rows().is_empty() {
            responsive(move |size| {
                self.list.view_sized(
                    &heights(l, m.rows()),
                    |ix| self.row(l, ix, size.width - kit::row::SCROLLBAR),
                    Msg::Scrolled,
                )
            })
            .into()
        } else if !m.has_query() {
            empty_state(l)
        } else if m.pending() {
            centred(l, "Searching…")
        } else {
            centred(l, "No matches")
        };
        let modes = container(modes).id(MODES_ID);
        let mut col = column![input, modes].spacing(kit::row::GAP);
        if let Some(n) = m.notice() {
            col = col.push(line(l, n, theme::ERROR));
        }
        if let Some(n) = m.transcripts_note() {
            col = col.push(line(l, &n, theme::TEXT_MUTED));
        }
        column![
            kit::block::bar(l, container(col).padding(kit::row::PAD)),
            kit::block::body(l, container(body).padding(kit::row::PAD)),
        ]
        .spacing(kit::block::GAP)
        .height(Length::Fill)
        .into()
    }

    fn row(&self, l: Look, ix: usize, width: f32) -> Element<'_, Msg> {
        let m = &self.model;
        let state = RowState::of(ix == m.selected(), true, false);
        let press = msg(model::Msg::Press(ix));
        let h = heights(l, &m.rows()[ix..=ix])[0];
        let missing = || space().height(h).into();
        match m.rows()[ix] {
            Row::Heading(kind, n) => {
                kit::section::section_label(l, &format!("{} · {n}", kind.title()), None)
            }
            Row::Capped => capped(l),
            Row::Project(i) => m
                .project(i)
                .map_or_else(missing, |p| project_row(l, p, state, width, press)),
            Row::File(i) => m
                .file(i)
                .map_or_else(missing, |f| file_row(l, f, state, width, press)),
            Row::Session(i) => m
                .session(i)
                .map_or_else(missing, |s| session_row(l, s, state, width, press)),
        }
    }
}
