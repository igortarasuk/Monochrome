//! What a tab group shows: the tab body picked by the active tab, the empty state, the file pane
//! with its editor and minimap, and the PDF pane.

use iced::widget::{column, container, mouse_area, row};
use iced::{Element, Length};

use super::diff::DiffKey;
use super::model;
use super::{
    HEADER_PAD, List, Msg, RepoView, chrome, editor_id, empty, error_card, faint, plexus,
    preview_view,
};
use crate::icons::ui::Ui;
use crate::kit;
use crate::tabs::Tab;
use crate::theme::{self, Look, color};
use crate::widgets::editor::Editor;

const BACKGROUND_ALPHA: f32 = 0.16;
impl RepoView {
    pub(crate) fn group_view(
        &self,
        l: Look,
        group: u32,
        keys: bool,
        backdrop: &empty::Backdrop<'_>,
    ) -> Element<'_, Msg> {
        let m = &self.model;
        let focused = group == m.tabs.focus_group();
        let mut col = column![].spacing(theme::MAX_PAD).height(Length::Fill);
        if focused {
            for (ix, e) in m.errors.iter().enumerate() {
                col = col.push(error_card(l, Some(ix), e));
            }
        }
        let tab = m.tabs.layout().group(group).and_then(|g| g.active_tab());
        let body = match tab {
            Some(Tab::File(rel)) => self.file_pane(l, group, rel, keys && focused),
            Some(Tab::Diff(key)) if focused || m.selection.as_ref() == Some(key) => {
                self.diff_tab(l, key)
            }
            Some(Tab::Diff(_)) => faint(l, "press the tab to show this diff"),
            Some(Tab::Search) => self.search_tab(l),
            Some(Tab::History) => self.history_tab(l),
            Some(Tab::Session) => self.session_tab(l),
            Some(Tab::Preview(rel)) => self.preview_tab(l, group, rel),
            Some(Tab::Page(_)) | None if m.snapshot.is_none() => match backdrop.picture {
                Some(pix) => iced::widget::stack![pix.cover(BACKGROUND_ALPHA), faint(l, "")].into(),
                None => faint(l, ""),
            },
            Some(Tab::Page(_)) | None => self.empty_state(l, group, backdrop),
        };
        mouse_area(col.push(body))
            .on_press(model::Msg::Split(model::SplitAct::FocusGroup(group)).into())
            .into()
    }

    pub(super) fn empty_state(
        &self,
        l: Look,
        group: u32,
        backdrop: &empty::Backdrop<'_>,
    ) -> Element<'_, Msg> {
        let rows = empty::rows();
        if let Some(pix) = backdrop.picture {
            let front = empty::view(l, rows, None);
            return iced::widget::stack![pix.cover(BACKGROUND_ALPHA), front].into();
        }
        let sessions: Vec<String> = self
            .start
            .loaded
            .stored
            .iter()
            .take(plexus::LABELS)
            .map(|s| empty::session_label(s.listed.id))
            .collect();
        let plexus = plexus::Plexus {
            look: l,
            seed: empty::seed(self.id, group),
            block: iced::Size::ZERO,
            labels: empty::labels(l, backdrop.projects, &sessions),
            live: backdrop.focused,
        };
        empty::view(l, rows, Some(plexus))
    }

    pub(crate) fn detail(&self, l: Look) -> Element<'_, Msg> {
        faint(
            l,
            if self.model.start_failed {
                "no repository"
            } else {
                "task, file and commit details arrive later"
            },
        )
    }

    pub(super) fn diff_tab(&self, l: Look, key: &DiffKey) -> Element<'_, Msg> {
        let m = &self.model;
        if m.selection.as_ref() == Some(key) {
            return self.diff_pane(l);
        }
        let gone = match key {
            DiffKey::Path { section, path } => m
                .snapshot
                .as_ref()
                .is_some_and(|s| !model::in_snapshot(s, *section, path)),
            DiffKey::Commit(_)
            | DiffKey::CommitFile { .. }
            | DiffKey::Session(_)
            | DiffKey::Changes => false,
        };
        faint(
            l,
            if gone {
                "no longer changed in this snapshot"
            } else {
                "reading diff…"
            },
        )
    }

    pub(super) fn pdf_pane<'a>(
        &'a self,
        l: Look,
        rel: &str,
        open: &'a model::PdfOpen,
    ) -> Element<'a, Msg> {
        let heights = open.heights();
        let seen = crate::widgets::virtual_list::sized_range(
            self.pdf_list.offset(),
            self.pdf_list.height(),
            &heights,
        );
        let zoom = |step: i8| Msg::from(model::Msg::PdfZoom(rel.to_owned(), step));
        let shown = seen.start.min(open.sizes.len().saturating_sub(1)) + 1;
        let muted = |t: String| l.text(t).size(l.meta()).color(color(theme::TEXT_MUTED));
        let out = (open.zoom > model::MIN_ZOOM).then(|| zoom(-1));
        let into = (open.zoom < model::MAX_ZOOM).then(|| zoom(1));
        let mut bar = row![
            muted(format!("Page {shown} of {}", open.sizes.len())),
            iced::widget::space::horizontal(),
            kit::button::icon_button_maybe(l, Ui::Minus, false, out),
            muted(zoom_label(open.zoom)),
            kit::button::icon_button_maybe(l, Ui::Plus, false, into),
            kit::button::text_button(l, kit::button::Kind::Ghost, FIT, Some(zoom(0))),
        ]
        .spacing(kit::row::GAP)
        .align_y(iced::alignment::Vertical::Center);
        if let Some(why) = &open.error {
            bar = bar.push(
                l.text(why.clone())
                    .size(l.meta())
                    .color(color(theme::ERROR)),
            );
        }
        let list = self.pdf_list.view_sized(
            &heights,
            |ix| pdf_page_row(l, open, ix),
            |p| Msg::Scrolled(List::Pdf, p),
        );
        column![bar, list]
            .spacing(kit::row::GAP)
            .padding(HEADER_PAD)
            .into()
    }

    pub(super) fn binary_pane(
        &self,
        l: Look,
        rel: &str,
        b: mono_core::editor::load::Binary,
    ) -> Element<'_, Msg> {
        let Some(state) = self.model.editors.pdfs.get(rel) else {
            return faint(l, &model::binary_notice(rel, b));
        };
        match state {
            model::PdfDoc::Opening => faint(l, "reading the document…"),
            model::PdfDoc::Failed(why) => faint(l, &format!("{rel}: {why}")),
            model::PdfDoc::Open(open) => self.pdf_pane(l, rel, open),
        }
    }

    pub(super) fn file_pane(&self, l: Look, group: u32, rel: &str, keys: bool) -> Element<'_, Msg> {
        let m = &self.model;
        let model = match m.editors.docs.get(rel) {
            Some(model::Doc::Open(d)) => d.as_ref(),
            Some(model::Doc::Failed(e)) => return error_card(l, None, e),
            Some(model::Doc::Binary(b)) => return self.binary_pane(l, rel, *b),
            Some(model::Doc::Loading { .. }) | None => return faint(l, "reading file…"),
        };
        let tail = if model.loading().is_some() {
            Some("read-only while loading".to_owned())
        } else {
            model
                .read_only()
                .then(|| "read-only: not valid in its encoding".to_owned())
        };
        let view = m.editors.view(group, rel);
        let path = rel.to_owned();
        let mut h = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(&(group, rel), &mut h);
        let bar = m.editors.bars.get(&group);
        let matches: &[std::ops::Range<usize>] = match bar.and_then(|b| b.drawn(rel)) {
            Some(f) if bar.is_some_and(|b| b.kind != model::BarKind::GoTo) => {
                let text = model.doc().text();
                let lines = view.shown(model);
                let n = text.len_lines();
                let from = text.line_to_char(lines.start.min(n - 1));
                let to = text.line_to_char(lines.end.min(n - 1));
                let a = f.matches.partition_point(|r| r.end < from);
                let b = f.matches.partition_point(|r| r.start <= to);
                &f.matches[a..b.max(a)]
            }
            _ => &[],
        };
        let editor = Editor::new(
            editor_id(group),
            model,
            (view.top, view.left),
            l,
            std::hash::Hasher::finish(&h),
            move |input| {
                model::Msg::Edit {
                    group,
                    rel: path.clone(),
                    input,
                }
                .into()
            },
        )
        .matches(matches)
        .wrap(view.wrap, view.sub)
        .blame(m.inline_blame_of(group, rel, self.offset))
        .lint(m.lint_marks_shown(rel))
        .scrollbar(!l.minimap)
        .active(keys);
        let icon = self.file_icon(rel);
        let symbols = model.symbols().map_or_else(Vec::new, |s| {
            s.path.iter().map(model::symbol_label).collect()
        });
        let stale = model
            .symbols()
            .is_some_and(|s| s.version != model.version());
        let parts = chrome::parts(chrome::crumbs(&self.name, rel), symbols, stale);
        let owner = Some((group, rel.to_owned()));
        let mut col = column![chrome::breadcrumb(l, parts, icon, tail, owner)]
            .spacing(4)
            .height(Length::Fill);
        if let Some(b) = chrome::external_bar(l, rel, model.external()) {
            col = col.push(b);
        }
        if let Some(b) = bar {
            col = col.push(chrome::bar(l, group, rel, b, model));
        }
        let editor = Element::from(editor);
        let body = if model::is_markdown(rel) {
            preview_view::float(editor, preview_view::toggle(l, rel, group, false))
        } else {
            editor
        };
        if !l.minimap {
            return col.push(body).into();
        }
        let lint = m.lint_marks_shown(rel);
        let lint_key = m.problems_generation() * 2 + u64::from(lint.is_empty());
        let map = minimap_of(l, (group, rel), model, view, (lint, lint_key));
        col.push(row![body, map]).into()
    }
}

fn minimap_of<'a>(
    l: Look,
    (group, rel): (u32, &str),
    doc: &'a mono_core::editor::EditorModel,
    view: model::EditorView,
    (lint, lint_key): (&'a [model::LineMark], u64),
) -> Element<'a, Msg> {
    use crate::widgets::minimap::{self, Feed, Minimap};
    let (rows, version) = doc
        .minimap()
        .map_or((&[][..], 0), |mm| (mm.rows.as_slice(), mm.version));
    let (hv, hg) = doc.hunks_key();
    let feed = Feed {
        rows,
        version,
        hunks: doc.hunks(),
        committed: doc.committed_hunks(),
        lint,
        marks: (hv, hg, lint_key),
        committed_key: doc.committed_key(),
    };
    let path = rel.to_owned();
    let total = doc.doc().text().len_lines();
    let visible = view.shown(doc).len();
    let on_scroll = move |top| -> Msg {
        let input = if view.wrap {
            model::Input::ScrollRows { top, sub: 0 }
        } else {
            model::Input::Scroll {
                top,
                left: view.left,
            }
        };
        model::Msg::Edit {
            group,
            rel: path.clone(),
            input: model::EditorInput {
                input,
                rows: view.rows,
                cols: view.cols,
            },
        }
        .into()
    };
    let map = Minimap::new(l, feed, (total, view.top, visible), on_scroll);
    let hairline = crate::kit::line::vline(l);
    let canvas = iced::widget::canvas(map)
        .width(minimap::WIDTH)
        .height(Length::Fill);
    row![hairline, container(canvas).id(minimap::id())].into()
}

fn zoom_label(zoom: f32) -> String {
    format!("{}%", (zoom * 100.0).round())
}

const FIT: &str = "Fit";

fn pdf_page_row<'a>(l: Look, open: &model::PdfOpen, ix: usize) -> Element<'a, Msg> {
    let h = (open.heights().get(ix).copied().unwrap_or(0.0) - model::PAGE_GAP).max(1.0);
    let w = open
        .sizes
        .get(ix)
        .map_or(1.0, |s| s.w * open.scale(ix))
        .max(1.0);
    let page: Element<'a, Msg> = match open.drawn.get(&ix) {
        Some(drawn) => iced::widget::image(drawn.handle.clone())
            .content_fit(iced::ContentFit::Contain)
            .width(Length::Fixed(w))
            .height(Length::Fixed(h))
            .into(),
        None => container(iced::widget::space::vertical())
            .width(Length::Fixed(w))
            .height(Length::Fixed(h))
            .style(move |_| iced::widget::container::background(color(l.surface())))
            .into(),
    };
    container(page)
        .center_x(Length::Fill)
        .padding(iced::Padding::ZERO.bottom(model::PAGE_GAP))
        .into()
}

#[cfg(test)]
mod tests;
