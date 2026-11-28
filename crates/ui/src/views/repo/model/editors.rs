use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, Mutex};

use mono_core::editor::layout::display_col;
use mono_core::editor::load::{Binary, Loader, Piece, Progress};
use mono_core::editor::wrap::Wrap;
use mono_core::editor::{
    CheckEnd, Checked, Command, EditorModel, HunksDone, MinimapDone, Opened, Parsed, SaveDone,
    SaveError, Taken,
};
use mono_core::settings::TrailingNewline;
use mono_git::state::Snapshot;

use super::ask::Closing;
use super::bars::{Bar, BarAct, BarKind};
use super::blame::Blames;
use super::{Effect, ErrorCard, RepoModel, Tab, in_changes};

const GUESS: (usize, usize) = (40, 120);

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Input {
    Command(Command),
    Scroll { top: usize, left: usize },
    ScrollRows { top: usize, sub: usize },
    ToggleWrap,
    Save,
    Bar(BarKind),
    Fold(FoldAct),
    BlameCard(String),
    OpenCommit(String),
    CopySha(String),
    Menu(iced::Point),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FoldAct {
    Toggle(usize),
    Fold,
    Unfold,
    FoldAll,
    UnfoldAll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExternalAct {
    Reload,
    Keep,
    Close,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EditorInput {
    pub input: Input,
    pub rows: usize,
    pub cols: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct EditorView {
    pub top: usize,
    pub left: usize,
    pub sub: usize,
    pub wrap: bool,
    pub rows: usize,
    pub cols: usize,
}

impl EditorView {
    fn size(self) -> (usize, usize) {
        if self.rows == 0 || self.cols == 0 {
            GUESS
        } else {
            (self.rows, self.cols)
        }
    }

    pub(crate) fn new(wrap: bool) -> Self {
        Self {
            wrap,
            ..Self::default()
        }
    }

    pub(crate) fn wrapping(self) -> Wrap {
        if self.wrap {
            Wrap::Cols(self.size().1)
        } else {
            Wrap::None
        }
    }

    pub(crate) fn lines(self) -> Range<usize> {
        self.top..self.top + self.size().0
    }

    pub(crate) fn shown(self, model: &EditorModel) -> Range<usize> {
        let rows = model.visible_rows(self.top, self.size().0);
        let end = rows.last().map_or(self.top, |l| l + 1);
        self.top..end.max(self.top)
    }

    pub(super) fn reveal(&mut self, model: &EditorModel) {
        if self.wrap {
            return self.reveal_row(model);
        }
        let doc = model.doc();
        let (line, col) = doc.line_col(doc.selection().head);
        let dcol = display_col(doc.text().line(line), col);
        let (rows, cols) = self.size();
        self.top = model.visible_line(self.top);
        if line < self.top {
            self.top = line;
        } else if model.rows_between(self.top, line) >= rows {
            let back = i64::try_from(rows.saturating_sub(1)).unwrap_or(0);
            self.top = model.step_rows(line, -back);
        }
        if dcol < self.left {
            self.left = dcol;
        } else if dcol >= self.left + cols {
            self.left = dcol + 1 - cols;
        }
    }

    fn reveal_row(&mut self, model: &EditorModel) {
        let (wrap, rows) = (self.wrapping(), self.size().0);
        let row = model.cursor_row(wrap);
        let at = (row.line, row.sub);
        let shown = model.visible_line(self.top);
        if shown != self.top {
            (self.top, self.sub) = (shown, 0);
        }
        if at < (self.top, self.sub) {
            (self.top, self.sub) = at;
        } else if model.rows_between_wrapped((self.top, self.sub), at, wrap, rows) >= rows {
            let back = i64::try_from(rows.saturating_sub(1)).unwrap_or(0);
            (self.top, self.sub) = model.step_wrapped(at, -back, wrap);
        }
        self.left = 0;
    }

    pub(super) fn center(&mut self, model: &EditorModel, line: usize) {
        let back = i64::try_from(self.size().0 / 3).unwrap_or(0);
        (self.top, self.sub) = if self.wrap {
            model.step_wrapped((line, 0), -back, self.wrapping())
        } else {
            (model.step_rows(line, -back), 0)
        };
        self.left = 0;
    }
}

pub(crate) struct Handoff<T>(Arc<Mutex<Option<T>>>);

impl<T> Handoff<T> {
    pub(crate) fn new(value: T) -> Self {
        Self(Arc::new(Mutex::new(Some(value))))
    }

    pub(crate) fn take(&self) -> Option<T> {
        self.0.lock().ok()?.take()
    }
}

impl<T> Clone for Handoff<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> std::fmt::Debug for Handoff<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Handoff")
    }
}

pub(crate) fn opened_msg(rel: String, r: Option<Result<Opened, ErrorCard>>) -> super::Msg {
    match r {
        None => super::Msg::DocLoaded(rel, Err(ErrorCard::died())),
        Some(Err(e)) => super::Msg::DocLoaded(rel, Err(e)),
        Some(Ok(Opened::Binary(b))) => super::Msg::DocBinary(rel, b),
        Some(Ok(Opened::Text { model, rest: None })) => {
            super::Msg::DocLoaded(rel, Ok(Arc::new(*model)))
        }
        Some(Ok(Opened::Text {
            model,
            rest: Some(loader),
        })) => super::Msg::DocPartial(rel, Handoff::new((model, loader))),
    }
}

pub(crate) fn step_msg(rel: String, r: Option<(Piece, Option<Loader>)>) -> super::Msg {
    match r {
        Some(step) => super::Msg::DocPiece(rel, Handoff::new(step)),
        None => super::Msg::DocStepLost(rel),
    }
}

pub(crate) fn binary_notice(rel: &str, b: Binary) -> String {
    format!(
        "{rel}: {}, {}: not shown as text",
        b.kind.name(),
        size_text(b.size)
    )
}

fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    #[allow(clippy::cast_precision_loss, reason = "a size for a notice")]
    let mut v = bytes as f64 / 1024.0;
    let mut unit = 0;
    while v >= 1024.0 && unit + 1 < UNITS.len() {
        v /= 1024.0;
        unit += 1;
    }
    format!("{v:.1} {}", UNITS[unit])
}

pub(crate) fn loading_text(p: Progress) -> String {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a share between 0 and 100"
    )]
    let pct = (p.fraction() * 100.0).floor() as u32;
    format!("Loading {pct}%")
}

#[derive(Debug)]
pub(crate) enum Doc {
    Loading {
        goto: Option<(usize, usize)>,
        base: Option<(u64, Option<String>)>,
    },
    Failed(ErrorCard),
    Binary(Binary),
    Open(Box<EditorModel>),
}

#[derive(Debug)]
pub(crate) enum PdfDoc {
    Opening,
    Failed(String),
    Open(PdfOpen),
}

pub(crate) const MIN_ZOOM: f32 = 0.25;
pub(crate) const MAX_ZOOM: f32 = 4.0;
pub(crate) const ZOOM_STEP: f32 = 1.25;
pub(crate) const PAGE_GAP: f32 = crate::theme::MAX_PAD;
const WIDTH_STEP: f32 = 2.0;

#[derive(Debug)]
pub(crate) struct Shown {
    pub scale: f32,
    #[cfg(test)]
    pub w: u32,
    pub handle: iced::widget::image::Handle,
    pub alloc: Option<iced::advanced::image::Allocation>,
}

#[derive(Debug)]
pub(crate) struct PdfOpen {
    pub sizes: Vec<crate::pdf::Size>,
    pub drawn: HashMap<usize, Shown>,
    pub coming: HashMap<usize, Shown>,
    pub asked: HashSet<usize>,
    pub error: Option<String>,
    pub zoom: f32,
    pub width: f32,
}

impl PdfOpen {
    pub(crate) fn scale(&self, ix: usize) -> f32 {
        let w = self.sizes.get(ix).map_or(0.0, |s| s.w);
        crate::pdf::fit(w, self.width * self.zoom)
    }

    pub(crate) fn heights(&self) -> Vec<f32> {
        (0..self.sizes.len())
            .map(|ix| self.sizes[ix].h * self.scale(ix) + PAGE_GAP)
            .collect()
    }

    pub(crate) fn fresh(&self, ix: usize) -> bool {
        self.drawn
            .get(&ix)
            .is_some_and(|s| (s.scale - self.scale(ix)).abs() < f32::EPSILON)
    }

    fn rescale(&mut self) {
        self.asked.clear();
        self.error = None;
    }
}

#[derive(Debug, Default)]
pub(crate) struct Editors {
    pub docs: HashMap<String, Doc>,
    pub pdfs: HashMap<String, PdfDoc>,
    pub views: HashMap<(u32, String), EditorView>,
    pub trailing: TrailingNewline,
    pub bars: HashMap<u32, Bar>,
    pub blames: Blames,
    pub soft_wrap: bool,
}

impl Editors {
    pub(crate) fn any_dirty(&self) -> bool {
        self.docs
            .values()
            .any(|d| matches!(d, Doc::Open(m) if m.is_dirty()))
    }

    pub(crate) fn model(&self, rel: &str) -> Option<&EditorModel> {
        match self.docs.get(rel)? {
            Doc::Open(m) => Some(m),
            Doc::Loading { .. } | Doc::Failed(_) | Doc::Binary(_) => None,
        }
    }

    pub(crate) fn view(&self, group: u32, rel: &str) -> EditorView {
        self.views
            .get(&(group, rel.to_owned()))
            .copied()
            .unwrap_or(EditorView::new(self.soft_wrap))
    }

    pub(super) fn settle_views(&mut self, layout: &mono_core::layout::splits::Splits<Tab>) {
        for g in layout.groups() {
            for t in &g.tabs {
                if let Tab::File(rel) = t {
                    self.view_mut(g.id, rel);
                }
            }
        }
    }

    pub(super) fn view_mut(&mut self, group: u32, rel: &str) -> &mut EditorView {
        let wrap = self.soft_wrap;
        self.views
            .entry((group, rel.to_owned()))
            .or_insert_with(|| EditorView::new(wrap))
    }

    fn visible(&self, focus: u32, rel: &str) -> Range<usize> {
        let view = self
            .views
            .get(&(focus, rel.to_owned()))
            .or_else(|| {
                self.views
                    .iter()
                    .find(|((_, r), _)| r == rel)
                    .map(|(_, v)| v)
            })
            .copied()
            .unwrap_or_default();
        match self.model(rel) {
            Some(m) => view.shown(m),
            None => view.lines(),
        }
    }

    pub(super) fn jobs(&mut self, focus: u32, rel: &str) -> Vec<Effect> {
        let visible = self.visible(focus, rel);
        let Some(Doc::Open(m)) = self.docs.get_mut(rel) else {
            return Vec::new();
        };
        let mut fx = Vec::new();
        if let Some(job) = m.parse_job(visible) {
            fx.push(Effect::Parse(rel.to_owned(), job));
        } else if let Some(job) = m.minimap_job() {
            fx.push(Effect::Minimap(rel.to_owned(), job));
        }
        if let Some(job) = m.hunk_job() {
            fx.push(Effect::Hunks(rel.to_owned(), job));
        }
        fx
    }
}

fn take<T: Clone>(a: Arc<T>) -> T {
    Arc::try_unwrap(a).unwrap_or_else(|a| (*a).clone())
}

impl RepoModel {
    fn focus_group(&self) -> u32 {
        self.tabs.focus_group()
    }

    pub(super) fn ensure_doc(&mut self, rel: &str) -> Vec<Effect> {
        if self.editors.docs.contains_key(rel) {
            return self.editors.jobs(self.focus_group(), rel);
        }
        self.editors.docs.insert(
            rel.to_owned(),
            Doc::Loading {
                goto: None,
                base: None,
            },
        );
        vec![
            Effect::LoadDoc(rel.to_owned()),
            Effect::ReadBase(self.latest(), rel.to_owned()),
        ]
    }

    pub(super) fn open_at(&mut self, rel: &str, line: u32) -> Vec<Effect> {
        if !super::super::file::inside(rel) {
            return Vec::new();
        }
        self.open_at_col(rel, line, 1)
    }

    pub(super) fn open_at_col(&mut self, rel: &str, line: u32, col: u32) -> Vec<Effect> {
        if !super::super::file::inside(rel) {
            return Vec::new();
        }
        self.tabs.open(Tab::File(rel.to_owned()));
        self.touch_recent(rel);
        self.place_cursor(rel, line, col)
    }

    pub(super) fn place_cursor(&mut self, rel: &str, line: u32, col: u32) -> Vec<Effect> {
        let fx = self.ensure_doc(rel);
        let line = usize::try_from(line.max(1) - 1).unwrap_or(0);
        let col = usize::try_from(col.max(1) - 1).unwrap_or(0);
        let group = self.focus_group();
        match self.editors.docs.get_mut(rel) {
            Some(Doc::Loading { goto, .. }) => *goto = Some((line, col)),
            Some(Doc::Open(m)) => {
                m.go_to(line, col);
                let wrap = self.editors.soft_wrap;
                self.editors
                    .views
                    .entry((group, rel.to_owned()))
                    .or_insert_with(|| EditorView::new(wrap))
                    .center(m, line);
            }
            Some(Doc::Failed(_) | Doc::Binary(_)) | None => {}
        }
        fx.into_iter()
            .chain(self.editors.jobs(group, rel))
            .collect()
    }

    pub(super) fn doc_loaded(
        &mut self,
        rel: &str,
        r: Result<Arc<EditorModel>, ErrorCard>,
    ) -> Vec<Effect> {
        if !matches!(self.editors.docs.get(rel), Some(Doc::Loading { .. })) {
            return Vec::new();
        }
        let Some(Doc::Loading { goto, base }) = self.editors.docs.remove(rel) else {
            return Vec::new();
        };
        let doc = match r {
            Ok(m) => {
                let mut m = take(m);
                if let Some((g, text)) = base {
                    m.set_base(g, text);
                }
                if let Some((line, col)) = goto {
                    m.go_to(line, col);
                    for ((_, r), v) in &mut self.editors.views {
                        if r == rel {
                            v.center(&m, line);
                        }
                    }
                    let group = self.focus_group();
                    self.editors.view_mut(group, rel).center(&m, line);
                }
                Doc::Open(Box::new(m))
            }
            Err(e) => Doc::Failed(e),
        };
        let opened = matches!(doc, Doc::Open(_));
        self.editors.docs.insert(rel.to_owned(), doc);
        let mut fx = self.editors.jobs(self.focus_group(), rel);
        if opened {
            fx.extend(self.blame_jobs([rel]));
            fx.extend(self.committed_reads([rel.to_owned()]));
        }
        fx
    }

    fn committed_spec(&self, rel: &str) -> Option<String> {
        let layer = self.committed.get()?.as_ref().as_ref()?;
        let change = layer.changes.iter().find(|c| c.path == rel)?;
        let from = change.from.as_deref().unwrap_or(rel);
        Some(format!("{}:{from}", layer.base))
    }

    pub(super) fn committed_reads(
        &mut self,
        rels: impl IntoIterator<Item = String>,
    ) -> Vec<Effect> {
        let g = self.committed.generation();
        let mut fx = Vec::new();
        for rel in rels {
            if !matches!(self.editors.docs.get(&rel), Some(Doc::Open(_))) {
                continue;
            }
            let spec = self.committed_spec(&rel);
            let worktree = rel
                .strip_prefix(mono_git::worktree::DIR)
                .is_some_and(|r| r.starts_with('/'));
            if spec.is_some() || worktree {
                fx.push(Effect::ReadCommitted(g, rel, spec));
            } else {
                fx.extend(self.committed_read(g, &rel, None));
            }
        }
        fx
    }

    pub(super) fn committed_read(
        &mut self,
        generation: u64,
        rel: &str,
        text: Option<String>,
    ) -> Vec<Effect> {
        if generation != self.committed.generation() {
            return Vec::new();
        }
        let Some(Doc::Open(m)) = self.editors.docs.get_mut(rel) else {
            return Vec::new();
        };
        m.set_committed_base(text);
        self.editors.jobs(self.focus_group(), rel)
    }

    pub(super) fn doc_partial(
        &mut self,
        rel: &str,
        h: &Handoff<(Box<EditorModel>, Loader)>,
    ) -> Vec<Effect> {
        let Some((model, loader)) = h.take() else {
            return Vec::new();
        };
        let wanted = matches!(self.editors.docs.get(rel), Some(Doc::Loading { .. }));
        let mut fx = self.doc_loaded(rel, Ok(Arc::new(*model)));
        if wanted {
            fx.push(Effect::LoadStep(rel.to_owned(), Handoff::new(loader)));
        }
        fx
    }

    pub(super) fn doc_binary(&mut self, rel: &str, b: Binary) -> Vec<Effect> {
        if !matches!(self.editors.docs.get(rel), Some(Doc::Loading { .. })) {
            return Vec::new();
        }
        self.editors.docs.insert(rel.to_owned(), Doc::Binary(b));
        if b.kind != mono_core::editor::text::BinaryKind::Pdf {
            return Vec::new();
        }
        self.editors.pdfs.insert(rel.to_owned(), PdfDoc::Opening);
        vec![Effect::OpenPdf(rel.to_owned())]
    }

    pub(super) fn pdf_opened(
        &mut self,
        rel: &str,
        r: Result<Vec<crate::pdf::Size>, String>,
    ) -> Vec<Effect> {
        if !self.editors.pdfs.contains_key(rel) {
            return Vec::new();
        }
        let state = match r {
            Ok(sizes) if sizes.is_empty() => PdfDoc::Failed("no pages".into()),
            Ok(sizes) => PdfDoc::Open(PdfOpen {
                sizes,
                drawn: HashMap::new(),
                coming: HashMap::new(),
                asked: HashSet::new(),
                error: None,
                zoom: 1.0,
                width: 0.0,
            }),
            Err(why) => PdfDoc::Failed(why),
        };
        self.editors.pdfs.insert(rel.to_owned(), state);
        Vec::new()
    }

    pub(super) fn pdf_drawn(
        &mut self,
        rel: &str,
        page: usize,
        scale: f32,
        r: Result<Arc<crate::pdf::Page>, String>,
    ) -> Vec<Effect> {
        let Some(PdfDoc::Open(open)) = self.editors.pdfs.get_mut(rel) else {
            return Vec::new();
        };
        if !open.asked.contains(&page) {
            return Vec::new();
        }
        if (open.scale(page) - scale).abs() > f32::EPSILON {
            open.asked.remove(&page);
            return Vec::new();
        }
        match r {
            Ok(drawn) => {
                let (w, h) = (drawn.w, drawn.h);
                let rgba = Arc::try_unwrap(drawn).map_or_else(|p| p.rgba.clone(), |p| p.rgba);
                let handle = iced::widget::image::Handle::from_rgba(w, h, rgba);
                let shown = Shown {
                    scale,
                    #[cfg(test)]
                    w,
                    handle: handle.clone(),
                    alloc: None,
                };
                open.coming.insert(page, shown);
                vec![Effect::AllocPdf {
                    rel: rel.to_owned(),
                    page,
                    handle,
                }]
            }
            Err(why) => {
                open.asked.remove(&page);
                open.error = Some(why);
                Vec::new()
            }
        }
    }

    pub(super) fn pdf_allocated(
        &mut self,
        rel: &str,
        page: usize,
        id: iced::advanced::image::Id,
        r: Result<iced::advanced::image::Allocation, String>,
    ) -> Vec<Effect> {
        let Some(PdfDoc::Open(open)) = self.editors.pdfs.get_mut(rel) else {
            return Vec::new();
        };
        if open.coming.get(&page).is_none_or(|c| c.handle.id() != id) {
            return Vec::new();
        }
        let Some(mut shown) = open.coming.remove(&page) else {
            return Vec::new();
        };
        if (shown.scale - open.scale(page)).abs() > f32::EPSILON {
            return Vec::new();
        }
        open.asked.remove(&page);
        if let Err(why) = &r {
            tracing::debug!("pdf page {page} of {rel} not allocated: {why}");
        }
        shown.alloc = r.ok();
        open.drawn.insert(page, shown);
        Vec::new()
    }

    pub(super) fn pdf_wanted(
        &mut self,
        rel: &str,
        width: f32,
        offset: f32,
        height: f32,
    ) -> Vec<Effect> {
        let Some(PdfDoc::Open(open)) = self.editors.pdfs.get_mut(rel) else {
            return Vec::new();
        };
        if width > 0.0 && (open.width - width).abs() > WIDTH_STEP {
            open.width = width;
            open.rescale();
        }
        if open.width <= 0.0 {
            return Vec::new();
        }
        let seen = crate::widgets::virtual_list::sized_range(offset, height, &open.heights());
        let first = seen.start.saturating_sub(1);
        let end = seen.end.saturating_add(1).min(open.sizes.len());
        open.drawn.retain(|ix, _| (first..end).contains(ix));
        let gone: Vec<usize> = open
            .coming
            .keys()
            .copied()
            .filter(|ix| !(first..end).contains(ix))
            .collect();
        for ix in gone {
            open.coming.remove(&ix);
            open.asked.remove(&ix);
        }
        let want: Vec<usize> = (first..end)
            .filter(|ix| !open.fresh(*ix) && open.asked.insert(*ix))
            .collect();
        want.into_iter()
            .map(|page| Effect::DrawPdf {
                rel: rel.to_owned(),
                page,
                scale: open.scale(page),
            })
            .collect()
    }

    pub(super) fn pdf_zoom(&mut self, rel: &str, step: i8) -> Vec<Effect> {
        let Some(PdfDoc::Open(open)) = self.editors.pdfs.get_mut(rel) else {
            return Vec::new();
        };
        let want = match step {
            0 => 1.0,
            s if s > 0 => open.zoom * ZOOM_STEP,
            _ => open.zoom / ZOOM_STEP,
        };
        let zoom = want.clamp(MIN_ZOOM, MAX_ZOOM);
        if (zoom - open.zoom).abs() < f32::EPSILON {
            return Vec::new();
        }
        open.zoom = zoom;
        open.rescale();
        Vec::new()
    }

    pub(super) fn pdf_paths(&self) -> HashSet<String> {
        self.editors.pdfs.keys().cloned().collect()
    }

    pub(super) fn doc_piece(
        &mut self,
        rel: &str,
        h: &Handoff<(Piece, Option<Loader>)>,
    ) -> Vec<Effect> {
        let Some((piece, more)) = h.take() else {
            return Vec::new();
        };
        let Some(Doc::Open(m)) = self.editors.docs.get_mut(rel) else {
            return Vec::new();
        };
        match m.take_piece(piece) {
            Taken::Loading(_) => more
                .map(|l| Effect::LoadStep(rel.to_owned(), Handoff::new(l)))
                .into_iter()
                .collect(),
            Taken::Done => {
                let mut fx = self.editors.jobs(self.focus_group(), rel);
                fx.extend(self.blame_jobs([rel]));
                fx
            }
            Taken::Binary(b) => {
                self.editors.docs.insert(rel.to_owned(), Doc::Binary(b));
                Vec::new()
            }
            Taken::Failed(e) => {
                self.error(ErrorCard::plain(
                    "Cannot read the whole file",
                    format!("{rel}: {e}"),
                ));
                Vec::new()
            }
            Taken::Stale => Vec::new(),
        }
    }

    pub(super) fn doc_step_lost(&mut self, rel: &str) {
        if matches!(self.editors.docs.get(rel), Some(Doc::Open(m)) if m.loading().is_some()) {
            self.editors
                .docs
                .insert(rel.to_owned(), Doc::Failed(ErrorCard::died()));
        }
    }

    pub(super) fn base_read(
        &mut self,
        generation: u64,
        rel: &str,
        text: Option<String>,
    ) -> Vec<Effect> {
        match self.editors.docs.get_mut(rel) {
            Some(Doc::Open(m)) => m.set_base(generation, text),
            Some(Doc::Loading { base, .. }) => {
                if base.as_ref().is_none_or(|(g, _)| generation >= *g) {
                    *base = Some((generation, text));
                }
            }
            Some(Doc::Failed(_) | Doc::Binary(_)) | None => {}
        }
        self.editors.jobs(self.focus_group(), rel)
    }

    pub(super) fn job_lost(&mut self, rel: &str) {
        if let Some(Doc::Open(m)) = self.editors.docs.get_mut(rel) {
            m.job_lost();
        }
        self.error(ErrorCard::died());
    }

    pub(super) fn parsed(&mut self, rel: &str, p: Arc<Parsed>) -> Vec<Effect> {
        if let Some(Doc::Open(m)) = self.editors.docs.get_mut(rel) {
            m.parsed(take(p));
        }
        self.editors.jobs(self.focus_group(), rel)
    }

    pub(super) fn minimap_done(&mut self, rel: &str, d: Arc<MinimapDone>) -> Vec<Effect> {
        if let Some(Doc::Open(m)) = self.editors.docs.get_mut(rel) {
            m.minimap_done(take(d));
        }
        self.editors.jobs(self.focus_group(), rel)
    }

    pub(super) fn hunks_done(&mut self, rel: &str, d: Arc<HunksDone>) -> Vec<Effect> {
        if let Some(Doc::Open(m)) = self.editors.docs.get_mut(rel) {
            m.hunks_done(take(d));
        }
        self.editors.jobs(self.focus_group(), rel)
    }

    pub(super) fn saved(&mut self, rel: &str, d: SaveDone) -> Vec<Effect> {
        let latest = self.latest();
        let Some(Doc::Open(m)) = self.editors.docs.get_mut(rel) else {
            return Vec::new();
        };
        let mut written = false;
        let mut fx = match m.saved(d) {
            Ok(Some(next)) => vec![Effect::Save(rel.to_owned(), next)],
            Ok(None) => {
                written = true;
                self.editors
                    .blames
                    .ask(rel)
                    .map(Effect::Blame)
                    .into_iter()
                    .collect()
            }
            Err(SaveError::ChangedOnDisk) => {
                vec![Effect::Check(rel.to_owned(), m.check_job(latest, false))]
            }
            Err(SaveError::Failed(e)) => {
                self.error(ErrorCard::plain("Cannot save the file", e));
                Vec::new()
            }
        };
        fx.extend(self.after_save());
        if written {
            fx.extend(self.lint_saved(rel));
        }
        fx
    }

    pub(super) fn checked(&mut self, rel: &str, c: Arc<Checked>) -> Vec<Effect> {
        let latest = self.latest();
        let Some(Doc::Open(m)) = self.editors.docs.get_mut(rel) else {
            return Vec::new();
        };
        let mut fx = Vec::new();
        let before = m.version();
        let end = m.checked(take(c));
        let reloaded = m.version() != before && !m.is_dirty();
        match end {
            CheckEnd::Done => {}
            CheckEnd::Again { reload } => {
                fx.push(Effect::Check(rel.to_owned(), m.check_job(latest, reload)));
            }
            CheckEnd::Refused(why) => self.error(ErrorCard::plain(
                "Cannot reload the file",
                format!("{rel}: {why}; your buffer is kept"),
            )),
        }
        if reloaded {
            self.lint_reloaded(rel);
        }
        fx.extend(self.editors.jobs(self.focus_group(), rel));
        fx.extend(self.searches_of(rel));
        fx
    }

    pub(super) fn external(&mut self, rel: &str, act: ExternalAct) -> Vec<Effect> {
        let latest = self.latest();
        let Some(Doc::Open(m)) = self.editors.docs.get_mut(rel) else {
            return Vec::new();
        };
        match act {
            ExternalAct::Reload => vec![Effect::Check(rel.to_owned(), m.check_job(latest, true))],
            ExternalAct::Keep => {
                m.keep_mine();
                Vec::new()
            }
            ExternalAct::Close => {
                let tab = Tab::File(rel.to_owned());
                if !self.tabs.shows(&tab) {
                    return Vec::new();
                }
                let group = self.group_of(&tab);
                if self.asks(Closing::Tab {
                    group,
                    tab: tab.clone(),
                }) {
                    return Vec::new();
                }
                self.close_tab(&tab)
            }
        }
    }

    pub(super) fn edit(&mut self, group: u32, rel: &str, e: EditorInput) -> Vec<Effect> {
        let wrap = self.editors.soft_wrap;
        let Some(Doc::Open(m)) = self.editors.docs.get_mut(rel) else {
            return Vec::new();
        };
        let view = self
            .editors
            .views
            .entry((group, rel.to_owned()))
            .or_insert_with(|| EditorView::new(wrap));
        view.rows = e.rows;
        view.cols = e.cols;
        match e.input {
            Input::Command(c) => {
                let changed = m.command_in(c, view.wrapping());
                view.reveal(m);
                self.tabs.focus_in(group);
                self.explorer.focused = false;
                if changed {
                    self.tabs.pin(&Tab::File(rel.to_owned()));
                    let mut fx = self.editors.jobs(group, rel);
                    fx.extend(self.searches_of(rel));
                    return fx;
                }
            }
            Input::Scroll { top, left } => {
                view.top = m.visible_line(top.min(m.doc().text().len_lines().saturating_sub(1)));
                view.left = left;
                view.sub = 0;
            }
            Input::ScrollRows { top, sub } => {
                let line = m.visible_line(top.min(m.doc().text().len_lines().saturating_sub(1)));
                (view.top, view.sub, view.left) = (line, if line == top { sub } else { 0 }, 0);
            }
            Input::ToggleWrap => {
                view.wrap = !view.wrap;
                (view.sub, view.left) = (0, 0);
                m.clear_goal();
                view.reveal(m);
                self.tabs.focus_in(group);
            }
            Input::Fold(act) => {
                let line = m.doc().line_col(m.doc().selection().head).0;
                match act {
                    FoldAct::Toggle(l) => m.toggle(l),
                    FoldAct::Fold => m.fold(line),
                    FoldAct::Unfold => m.unfold(line),
                    FoldAct::FoldAll => m.fold_all(),
                    FoldAct::UnfoldAll => m.unfold_all(),
                };
                view.reveal(m);
                self.tabs.focus_in(group);
            }
            Input::BlameCard(oid) => return self.card_opened(&oid),
            Input::OpenCommit(oid) => {
                let key = super::super::diff::DiffKey::Commit(oid);
                return self.apply(super::Msg::Select(key));
            }
            Input::CopySha(oid) => return vec![Effect::CopyText(oid)],
            Input::Save => match m.save_job(self.editors.trailing) {
                Ok(job) => {
                    let mut fx: Vec<Effect> = job
                        .map(|j| Effect::Save(rel.to_owned(), j))
                        .into_iter()
                        .collect();
                    fx.extend(self.editors.jobs(group, rel));
                    fx.extend(self.searches_of(rel));
                    return fx;
                }
                Err(e) => {
                    self.error(ErrorCard::plain("Cannot save the file", e));
                    return Vec::new();
                }
            },
            Input::Bar(kind) => {
                self.tabs.focus_in(group);
                return self.bar(group, BarAct::Open(kind));
            }
            Input::Menu(_) => {
                self.tabs.focus_in(group);
                return Vec::new();
            }
        }
        self.editors.jobs(group, rel)
    }

    pub(super) fn editors_snapshot(
        &mut self,
        snap: &Snapshot,
        prev: Option<&Snapshot>,
    ) -> Vec<Effect> {
        let head_moved = prev.is_none_or(|p| p.head != snap.head || p.ahead != snap.ahead);
        let named: Vec<String> = self
            .editors
            .docs
            .iter()
            .filter(|(_, d)| matches!(d, Doc::Open(_)))
            .map(|(rel, _)| rel)
            .filter(|rel| {
                head_moved || in_changes(snap, rel) || prev.is_some_and(|p| in_changes(p, rel))
            })
            .cloned()
            .collect();
        let mut fx: Vec<Effect> = named
            .iter()
            .filter_map(|rel| Some((rel, self.editors.model(rel)?)))
            .flat_map(|(rel, m)| {
                [
                    Effect::ReadBase(snap.generation, rel.clone()),
                    Effect::Check(rel.clone(), m.check_job(snap.generation, false)),
                ]
            })
            .collect();
        fx.extend(self.blame_jobs(named.iter().map(String::as_str)));
        fx.extend(self.unnamed_clean_checks(&named, snap.generation));
        fx
    }

    fn unnamed_clean_checks(&self, named: &[String], generation: u64) -> Vec<Effect> {
        self.editors
            .docs
            .iter()
            .filter(|(rel, _)| !named.contains(rel))
            .filter_map(|(rel, d)| match d {
                Doc::Open(m) if !m.is_dirty() => {
                    Some(Effect::Check(rel.clone(), m.check_job(generation, false)))
                }
                _ => None,
            })
            .collect()
    }

    pub(super) fn file_open(&self, rel: &str) -> bool {
        self.tabs.shows(&Tab::File(rel.to_owned()))
            || self.tabs.shows(&Tab::Preview(rel.to_owned()))
    }

    pub(super) fn drop_unshown(&mut self, rel: &str) {
        if self.file_open(rel) {
            return;
        }
        if self.editors.model(rel).is_some_and(EditorModel::is_dirty) {
            return;
        }
        self.editors.docs.remove(rel);
        self.editors.views.retain(|(_, r), _| r != rel);
        self.editors.blames.forget(rel);
        self.editors.pdfs.remove(rel);
    }

    #[cfg(test)]
    pub(crate) fn file_error(&self) -> Option<&ErrorCard> {
        match self.tabs.active() {
            Some(Tab::File(rel)) => match self.editors.docs.get(rel)? {
                Doc::Failed(e) => Some(e),
                _ => None,
            },
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
