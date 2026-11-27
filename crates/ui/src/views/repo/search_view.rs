use std::ops::Range;

use iced::alignment::{Horizontal, Vertical};
use iced::widget::text::{Span as Piece, Wrapping};
use iced::widget::{button, column, container, rich_text, row, span, stack, text_input};
use iced::{Border, Element, Length, Padding};

use super::chrome::mono_width;
use super::diff_view::{LINE_REL, Run, tint_layer, tint_runs};
use super::model::{
    self, Done, FileHits, Finder, FinderMsg, Row, SearchField, SearchMsg, Span, Toggle,
    match_positions,
};
use super::{List, Msg, NO_W, RepoView};
use crate::icons::{self, ui::Ui};
use crate::keymap;
use crate::kit::{self, popover, row::RowState};
use crate::palette;
use crate::theme::{self, Look, color};
use crate::widgets::alt_guard::alt_guard;

const QUERY_ID: &str = "search-query";
const INCLUDE_ID: &str = "search-include";
const EXCLUDE_ID: &str = "search-exclude";
const REPLACE_ID: &str = "search-replace";
pub(super) const FINDER_BOX_ID: &str = "finder-box";
pub(crate) const FINDER_CARD_ID: &str = "finder";
pub(crate) const FINDER_W: f32 = 640.0;
const FINDER_GAP: f32 = 4.0;
const TOOL_GAP: f32 = 2.0;

fn toggle_icon(t: Toggle) -> Option<Ui> {
    match t {
        Toggle::Case => Some(Ui::TextAa),
        Toggle::Word => Some(Ui::TextUnderline),
        Toggle::Pattern => Some(Ui::Asterisk),
        Toggle::Filters | Toggle::Replace => None,
    }
}

pub(super) fn field_id(f: SearchField) -> iced::widget::Id {
    iced::widget::Id::from(match f {
        SearchField::Query => QUERY_ID,
        SearchField::Include => INCLUDE_ID,
        SearchField::Exclude => EXCLUDE_ID,
        SearchField::Replace => REPLACE_ID,
    })
}

fn sm(m: SearchMsg) -> Msg {
    model::Msg::Search(m).into()
}

pub(crate) fn segments(text: &str, spans: &[Span]) -> Vec<(String, bool)> {
    let chars: Vec<char> = text.chars().collect();
    let mut on = vec![false; chars.len()];
    for s in spans {
        let from = usize::try_from(s.col.max(1) - 1).unwrap_or(usize::MAX);
        let to = from.saturating_add(usize::try_from(s.len).unwrap_or(0));
        for slot in on.iter_mut().take(to).skip(from) {
            *slot = true;
        }
    }
    let mut out: Vec<(String, bool)> = Vec::new();
    for (c, hit) in chars.into_iter().zip(on) {
        match out.last_mut() {
            Some((piece, h)) if *h == hit => piece.push(c),
            _ => out.push((c.to_string(), hit)),
        }
    }
    out
}

fn span_bytes(text: &str, spans: &[Span]) -> Vec<Range<usize>> {
    let mut at: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    at.push(text.len());
    let last = at.len() - 1;
    spans
        .iter()
        .filter_map(|s| {
            let from = usize::try_from(s.col.max(1) - 1).ok()?.min(last);
            let len = usize::try_from(s.len).unwrap_or(0);
            let to = from.saturating_add(len).min(last);
            (from < to).then(|| at[from]..at[to])
        })
        .collect()
}

fn match_runs(l: Look, text: &str, spans: &[Span]) -> Vec<Run> {
    let tints: Vec<_> = span_bytes(text, spans)
        .into_iter()
        .map(|r| (r, theme::hit_span()))
        .collect();
    tint_runs(text, &tints, &|t| mono_width(t, l.mono))
}

pub(crate) fn accent_runs(path: &str, at: &[usize]) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    for (i, c) in path.chars().enumerate() {
        let hit = at.contains(&i);
        match out.last_mut() {
            Some((piece, h)) if *h == hit => piece.push(c),
            _ => out.push((c.to_string(), hit)),
        }
    }
    out
}

pub(crate) fn dir_and_name(path: &str) -> (&str, &str) {
    path.rsplit_once('/')
        .map_or(("", path), |(d, n)| (&path[..=d.len()], n))
}

fn chip<'a>(l: Look, label: &str, on: bool, press: Option<Msg>) -> Element<'a, Msg> {
    let tone = if on { theme::ACCENT } else { theme::TEXT_MUTED };
    let mut b = button(
        l.text(label.to_owned())
            .size(l.mono)
            .color(color(tone))
            .wrapping(Wrapping::None),
    )
    .padding([1, 6])
    .style(move |_, status| button::Style {
        background: if on {
            Some(theme::chip_on().into())
        } else if status == button::Status::Hovered {
            Some(theme::hover_tint().into())
        } else {
            None
        },
        text_color: color(tone),
        border: Border {
            radius: l.radius_row().into(),
            ..Border::default()
        },
        ..button::Style::default()
    });
    if let Some(m) = press {
        b = b.on_press(m);
    }
    b.into()
}

fn input<'a>(l: Look, f: SearchField, hint: &str, value: &str, submit: bool) -> Element<'a, Msg> {
    let mut t = text_input(hint, value)
        .id(field_id(f))
        .size(l.mono)
        .padding([2, 6])
        .width(Length::Fill)
        .on_input(move |t| sm(SearchMsg::Field(f, t)));
    if submit {
        t = t.on_submit(sm(SearchMsg::Submit));
    }
    alt_guard(t)
}

impl RepoView {
    pub(super) fn search_tab(&self, l: Look) -> Element<'_, Msg> {
        let s = &self.model.search;
        let live = self.model.search_live().is_some();
        let body: Element<'_, Msg> = match &s.done {
            Some(d) if d.out.rows.is_empty() => centred(l, "No matches", None),
            Some(d) => self.search_list.view(
                d.out.rows.len(),
                |ix| self.search_row(l, d, ix, live),
                |v| Msg::Scrolled(List::Search, v),
            ),
            None if s.running => centred(l, "Searching…", None),
            None => empty_state(l),
        };
        let mut col = column![self.search_head(l)];
        if let Some(e) = &s.error {
            col = col.push(note(l, e, theme::ERROR));
        }
        if let Some(line) = self.search_line(l) {
            col = col.push(line);
        }
        col.push(container(body).height(Length::Fill))
            .push(container(mode_bar(l)).padding(kit::row::PAD))
            .into()
    }

    fn search_line(&self, l: Look) -> Option<Element<'_, Msg>> {
        let s = &self.model.search;
        let line = |t: &str, tone| note(l, t, tone);
        if let Some(n) = &s.notice {
            return Some(line(n, theme::ERROR));
        }
        if let Some(r) = &s.replaced {
            return Some(line(r, theme::TEXT_MUTED));
        }
        let d = s.done.as_ref()?;
        d.out.results.stopped.then(|| {
            line(
                &format!("stopped at {}", thousands(model::MAX_HITS)),
                theme::TEXT_MUTED,
            )
        })
    }

    fn search_head(&self, l: Look) -> Element<'_, Msg> {
        let s = &self.model.search;
        let all = s
            .done
            .as_ref()
            .is_some_and(|d| s.collapsed.len() >= d.out.results.files.len());
        let fold = chip(
            l,
            if all { "⊞" } else { "⊟" },
            false,
            s.done.as_ref().map(|_| sm(SearchMsg::FoldAll)),
        );
        let on = |t: Toggle| match t {
            Toggle::Case => s.fields.case,
            Toggle::Word => s.fields.word,
            Toggle::Pattern => s.fields.pattern,
            Toggle::Filters => s.filters,
            Toggle::Replace => s.replace,
        };
        let query = alt_guard(kit::input::input_submit(
            l,
            QUERY_ID,
            Some(Ui::MagnifyingGlass),
            "Search",
            &s.fields.text,
            |t| sm(SearchMsg::Field(SearchField::Query, t)),
            Some(sm(SearchMsg::Submit)),
        ));
        let mut tools = row![].spacing(TOOL_GAP).align_y(Vertical::Center);
        for (t, icon) in [Toggle::Case, Toggle::Word, Toggle::Pattern]
            .into_iter()
            .filter_map(|t| toggle_icon(t).map(|i| (t, i)))
        {
            let tip = format!("{} ({})", t.title(), keymap::toggle_chord(t).label());
            tools = tools.push(kit::button::tool_toggle(
                l,
                icon,
                tip,
                on(t),
                sm(SearchMsg::Toggle(t)),
            ));
        }
        let step = |label, back| chip(l, label, false, Some(sm(SearchMsg::Step { back })));
        let bar = row![
            fold,
            container(query).width(Length::Fill),
            tools,
            chip(
                l,
                Toggle::Filters.chip(),
                s.filters,
                Some(sm(SearchMsg::Toggle(Toggle::Filters))),
            ),
            chip(
                l,
                Toggle::Replace.chip(),
                s.replace,
                Some(sm(SearchMsg::Toggle(Toggle::Replace))),
            ),
            step("‹", true),
            step("›", false),
            l.text(s.count_text())
                .size(l.meta())
                .color(color(theme::TEXT_MUTED))
                .wrapping(Wrapping::None),
        ]
        .spacing(kit::row::GAP)
        .height(l.ctrl())
        .align_y(Vertical::Center);
        let mut col = column![
            container(bar).padding([0.0, kit::row::PAD]),
            kit::line::hline(l)
        ];
        let mut extra = column![].spacing(kit::row::GAP).padding(kit::row::PAD);
        if s.filters {
            extra = extra.push(
                row![
                    input(
                        l,
                        SearchField::Include,
                        "Files to include: src/**, *.rs",
                        &s.fields.include,
                        true
                    ),
                    input(
                        l,
                        SearchField::Exclude,
                        "Files to exclude: target/**",
                        &s.fields.exclude,
                        true
                    ),
                ]
                .spacing(kit::row::GAP),
            );
        }
        if s.replace {
            let generation = self.model.latest();
            let all = chip(
                l,
                "Replace all",
                false,
                (!s.replacing).then(|| sm(SearchMsg::ReplaceAll(generation))),
            );
            extra = extra.push(
                row![
                    input(
                        l,
                        SearchField::Replace,
                        "Replace with",
                        &s.replacement,
                        false
                    ),
                    all,
                ]
                .spacing(kit::row::GAP)
                .align_y(Vertical::Center),
            );
        }
        if s.filters || s.replace {
            col = col.push(extra).push(kit::line::hline(l));
        }
        col.into()
    }

    fn search_row<'a>(&'a self, l: Look, d: &'a Done, ix: usize, live: bool) -> Element<'a, Msg> {
        let results = &d.out.results;
        match d.out.rows[ix] {
            Row::File(f) => self.file_header(l, d, &results.files[f], live),
            Row::Line { file, line } => {
                let current = self.model.search.current.and_then(|n| results.locate(n));
                let marked = current
                    .is_some_and(|(f, k)| f == file && results.files[f].spans[k].line == line);
                Self::line_row(l, d, &results.files[file], line, marked, live)
            }
            Row::Edge { file, above, line } => {
                let f = &results.files[file];
                let press = live.then(|| {
                    sm(SearchMsg::Reveal {
                        generation: d.generation,
                        path: f.path.clone(),
                        above,
                        anchor: line,
                    })
                });
                let glyph = if above {
                    Ui::ArrowLineUp
                } else {
                    Ui::ArrowLineDown
                };
                let cell =
                    container(icons::ui::bare(glyph, l.icon_sm()).color(color(theme::TEXT_FAINT)))
                        .width(NO_W)
                        .align_x(Horizontal::Right);
                kit::row::list_button(l, cell, RowState::Rest, press)
            }
        }
    }

    fn file_header<'a>(
        &'a self,
        l: Look,
        d: &'a Done,
        f: &'a FileHits,
        live: bool,
    ) -> Element<'a, Msg> {
        let collapsed = self.model.search.collapsed.contains(&f.path);
        let (dir, name) = dir_and_name(&f.path);
        let caret = if collapsed {
            Ui::CaretRight
        } else {
            Ui::CaretDown
        };
        let caret = button(icons::ui::bare(caret, l.meta()).color(color(theme::TEXT_FAINT)))
            .padding(0)
            .style(|_, _| button::Style::default())
            .on_press(sm(SearchMsg::Fold(f.path.clone())));
        let meta = |s: String, tone: u32| {
            l.text(s)
                .size(l.meta())
                .color(color(tone))
                .wrapping(Wrapping::None)
        };
        let mut path = row![
            meta(name.to_owned(), theme::TEXT),
            meta(dir.to_owned(), theme::TEXT_MUTED),
        ]
        .spacing(kit::section::GAP);
        if let Some(c) = &f.crumb {
            path = path.push(meta(c.clone(), theme::TEXT_FAINT));
        }
        let count = meta(f.spans.len().to_string(), theme::TEXT_MUTED).font(theme::mono_font());
        let mut head = row![
            caret,
            icons::view(l, self.file_icon(&f.path), l.ui, false),
            container(path).width(Length::Fill).clip(true),
            count,
        ]
        .spacing(kit::row::GAP)
        .align_y(Vertical::Center);
        if self.model.search.replace {
            let press = live.then(|| {
                sm(SearchMsg::ReplaceIn {
                    generation: d.generation,
                    path: f.path.clone(),
                })
            });
            head = head.push(chip(l, "Replace in file", false, press));
        }
        let chord = keymap::open_file_chord().label();
        let open = live.then(|| {
            sm(SearchMsg::OpenFile {
                generation: d.generation,
                path: f.path.clone(),
            })
        });
        head = head.push(kit::button::small_tool(
            l,
            Ui::ArrowSquareOut,
            format!("Open File ({chord})"),
            open,
        ));
        let h = l.row_h();
        column![
            container(head)
                .padding(
                    Padding::from([0.0, kit::row::PAD]).right(kit::row::PAD + kit::row::SCROLLBAR)
                )
                .width(Length::Fill)
                .center_y(h - kit::line::HAIRLINE)
                .clip(true),
            kit::line::hline_strong(l),
        ]
        .height(h)
        .into()
    }

    fn line_row<'a>(
        l: Look,
        d: &'a Done,
        f: &'a FileHits,
        line: u32,
        marked: bool,
        acts: bool,
    ) -> Element<'a, Msg> {
        let text = f.lines.get(&line).map_or("", String::as_str);
        let spans = f.spans_on(line);
        let tone = color(if spans.is_empty() {
            theme::TEXT_MUTED
        } else {
            theme::TEXT
        });
        let pieces = segments(text, spans)
            .into_iter()
            .map(|(piece, hit)| -> Piece<'static> {
                span(piece).color(if hit { color(theme::TEXT_STRONG) } else { tone })
            })
            .collect::<Vec<_>>();
        let number = container(
            l.text(line.to_string())
                .font(theme::mono_font())
                .size(l.meta())
                .color(color(theme::TEXT_FAINT))
                .wrapping(Wrapping::None),
        )
        .width(NO_W)
        .align_x(Horizontal::Right);
        let height = l.mono * LINE_REL;
        let text_el = rich_text(pieces)
            .font(theme::mono_font())
            .size(l.mono)
            .line_height(iced::widget::text::LineHeight::Absolute(height.into()))
            .wrapping(Wrapping::None);
        let runs = match_runs(l, text, spans);
        let code: Element<'a, Msg> = if runs.is_empty() {
            text_el.into()
        } else {
            stack![tint_layer(&runs, height), text_el].into()
        };
        let line_box = row![number, container(code).width(Length::Fill).clip(true)]
            .spacing(kit::row::GAP)
            .padding(Padding {
                right: kit::row::SCROLLBAR,
                ..Padding::ZERO
            })
            .align_y(Vertical::Center);
        let col = spans.first().map_or(0, |s| s.col);
        let press = acts.then(|| {
            sm(SearchMsg::Press {
                generation: d.generation,
                path: f.path.clone(),
                line,
                col,
            })
        });
        let state = if marked {
            RowState::Selected
        } else {
            RowState::Rest
        };
        kit::row::list_button(l, line_box, state, press)
    }

    pub(crate) fn finder_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        let f = self.model.finder()?;
        let close: Msg = model::Msg::Finder(FinderMsg::Close).into();
        Some(popover::centred(
            palette::top(l),
            FINDER_W,
            close,
            move |cap| self.finder_card(l, f, cap),
        ))
    }

    fn finder_card<'a>(&'a self, l: Look, f: &'a Finder, cap: f32) -> Element<'a, Msg> {
        let live = f
            .ranked
            .as_ref()
            .is_some_and(|r| r.generation == self.model.latest());
        let input = kit::input::input(
            l,
            FINDER_BOX_ID,
            Some(Ui::MagnifyingGlass),
            "Go to file…",
            &f.query,
            |t| model::Msg::Finder(FinderMsg::Query(t)).into(),
        );
        let say = |s: &str| -> Element<'a, Msg> {
            container(faint(l, s))
                .padding([0.0, kit::row::PAD])
                .height(l.row_h())
                .center_y(l.row_h())
                .into()
        };
        let list: Element<'_, Msg> = match &f.ranked {
            None => say(f.error.as_deref().unwrap_or("reading files…")),
            Some(_) if f.rows() == 0 => say("no file matches"),
            Some(r) => {
                let ranked = r.generation;
                let h = popover::list_height(l.row_h(), f.rows(), cap, palette::chrome(l));
                container(self.finder_list.view(
                    f.rows(),
                    |ix| finder_row(l, f, ix, live.then_some(ranked)),
                    |v| Msg::Scrolled(List::Finder, v),
                ))
                .height(h)
                .into()
            }
        };
        let body = column![input, list].spacing(FINDER_GAP);
        popover::card(l, FINDER_CARD_ID, body, FINDER_W, cap)
    }
}

fn finder_row<'a>(l: Look, f: &'a Finder, ix: usize, generation: Option<u64>) -> Element<'a, Msg> {
    let path = f.path(ix).map(|p| p.to_string_lossy().into_owned());
    let path = path.unwrap_or_default();
    let state = RowState::of(ix == f.selected, true, false);
    let tone = kit::row::tones(state.selected(), true).label;
    let at = match_positions(&f.query, &path);
    let pieces: Vec<_> = accent_runs(&path, &at)
        .into_iter()
        .map(|(piece, hit)| -> Piece<'static> {
            span(piece).color(if hit { color(theme::ACCENT) } else { tone })
        })
        .collect();
    let name: Element<'a, Msg> = if at.is_empty() {
        l.text(path.clone())
            .color(tone)
            .wrapping(Wrapping::None)
            .into()
    } else {
        rich_text(pieces).size(l.ui).wrapping(Wrapping::None).into()
    };
    let label = row![
        icons::view(l, icons::for_file(&path, None), l.ui, false),
        name
    ]
    .spacing(kit::row::GAP)
    .align_y(Vertical::Center);
    let press = generation.map(|generation| {
        model::Msg::Finder(FinderMsg::Pick {
            generation,
            path,
            pin: false,
        })
        .into()
    });
    kit::row::list_button(l, label, state, press)
}

fn faint<'a>(l: Look, s: &str) -> Element<'a, Msg> {
    l.text(s.to_owned()).color(color(theme::TEXT_FAINT)).into()
}

fn note<'a>(l: Look, s: &str, tone: u32) -> Element<'a, Msg> {
    l.text(s.to_owned())
        .size(l.mono)
        .color(color(tone))
        .wrapping(Wrapping::None)
        .into()
}

pub(crate) fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

fn centred<'a>(l: Look, title: &str, rest: Option<Element<'a, Msg>>) -> Element<'a, Msg> {
    let mut col = column![
        l.text(title.to_owned())
            .size(l.ui * 1.3)
            .color(color(theme::TEXT_STRONG))
    ]
    .spacing(6)
    .align_x(Horizontal::Center);
    if let Some(r) = rest {
        col = col.push(r);
    }
    container(col)
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into()
}

fn empty_state<'a>(l: Look) -> Element<'a, Msg> {
    let mut rows = column![faint(l, "Start typing to search. For more options:")]
        .spacing(4)
        .align_x(Horizontal::Center);
    for t in Toggle::ALL {
        let key = keymap::toggle_chord(t).label();
        let line = row![
            l.text(t.title())
                .color(color(theme::TEXT_MUTED))
                .width(Length::Fixed(l.ui * 18.0)),
            l.text(key)
                .width(Length::Fixed(l.mono * 10.5))
                .size(l.mono)
                .color(color(theme::TEXT_FAINT))
                .font(theme::mono_font()),
        ]
        .spacing(theme::MAX_PAD);
        rows = rows.push(
            button(line)
                .padding([1, 6])
                .style(button::text)
                .on_press(sm(SearchMsg::Toggle(t))),
        );
    }
    centred(l, "Search All Files", Some(rows.into()))
}

fn mode_bar<'a>(l: Look) -> Element<'a, Msg> {
    row![
        chip(l, "Text", true, None),
        chip(l, "Symbols", false, None),
        l.text("needs LSP")
            .size(l.mono)
            .color(color(theme::TEXT_FAINT)),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .into()
}

#[cfg(test)]
mod tests;
