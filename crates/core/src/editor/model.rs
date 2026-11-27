use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use ropey::Rope;
use tree_sitter::{InputEdit, Tree};

use super::document::{Document, Motion, Selection, reload_patch};
use super::file::{CHUNK, DiskStamp, Stamping, stamp_file, stamp_now, write_atomic};
use super::find::{self, FindJob, Found, Query};
use super::folds::Folds;
use super::hunks::{Hunk, hunks};
use super::layout::{char_at_col, display_col, matching_bracket};
use super::load::{Binary, Body, First, Loader, Piece, Progress, read_text};
use super::minimap::{Bar, minimap_rows};
use super::text::{
    Encoding, Format, Indent, LineEnding, LoadError, detect_indent, encode_to, unencodable,
};
use super::wrap::{self, Row, RowCache, Wrap};
use crate::settings::TrailingNewline;
use crate::syntax::{self, Comment, FoldRange, Lang, Span, Symbol};

static NEXT_INSTANCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

const MARGIN: usize = 100;
const SHIFT_LIMIT: usize = 1_000;
const UNSAVED_CAP: usize = 10_000;
const MINIMAP_COLOURED: usize = 20_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Type(String),
    Paste(String),
    Newline,
    Backspace,
    Delete,
    Indent,
    Outdent,
    Cut,
    Undo,
    Redo,
    Move(Motion, bool),
    Click(usize, bool),
    Word(usize),
    SelectAll,
    SelectNext,
    ToggleComment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveEncoding {
    Utf8,
    Utf8Bom,
    AsOpened,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum External {
    #[default]
    None,
    Changed,
    Deleted,
}

#[derive(Clone, Debug)]
struct Highlights {
    version: u64,
    lines: Range<usize>,
    spans: Vec<Vec<Span>>,
}

impl Highlights {
    fn shift(&mut self, e: &InputEdit) -> bool {
        let (row, old_end, new_end) = (
            e.start_position.row,
            e.old_end_position.row,
            e.new_end_position.row,
        );
        if old_end == new_end || row >= self.lines.end {
            return true;
        }
        if old_end < self.lines.start {
            let start = self.lines.start - old_end + new_end;
            self.lines = start..start + self.spans.len();
            return true;
        }
        if row < self.lines.start {
            return false;
        }
        let lo = self.lines.start;
        let from = row + 1 - lo;
        let to = (old_end + 1).min(self.lines.end) - lo;
        self.spans
            .splice(from..to, std::iter::repeat_n(Vec::new(), new_end - row));
        self.lines = lo..lo + self.spans.len();
        true
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Symbols {
    pub version: u64,
    pub offset: usize,
    pub path: Vec<Symbol>,
    pub siblings: Vec<Vec<Symbol>>,
}

#[derive(Clone, Debug)]
pub struct Minimap {
    pub version: u64,
    pub rows: Arc<Vec<Vec<Bar>>>,
}

#[derive(Clone, Debug)]
struct Hunks {
    version: u64,
    generation: u64,
    list: Vec<Hunk>,
    committed: Vec<Hunk>,
    seq: u64,
}

#[derive(Clone, Debug)]
pub struct EditorModel {
    instance: u64,
    doc: Document,
    encoding: Encoding,
    eol: LineEnding,
    indent: Indent,
    lang: Option<Lang>,
    opened: Encoding,
    disk_format: (Encoding, LineEnding),
    lossless: bool,
    epoch: u64,
    saved_step: u64,
    tree: Option<Tree>,
    tree_version: u64,
    pending: Vec<(u64, InputEdit)>,
    parsing: bool,
    highlights: Option<Highlights>,
    symbols: Option<Symbols>,
    minimap: Option<Minimap>,
    mapping: bool,
    base: Option<(u64, Arc<str>)>,
    committed_base: Option<Arc<str>>,
    committed_seq: u64,
    hunks: Option<Hunks>,
    diffing: bool,
    brackets: Option<(usize, usize)>,
    disk: Option<DiskStamp>,
    saving: Option<u64>,
    save_again: bool,
    trailing: TrailingNewline,
    seen: Option<DiskStamp>,
    unreadable: bool,
    force: bool,
    checked_at: u64,
    external: External,
    folds: Folds,
    folds_at: Option<u64>,
    unsaved: Vec<(u64, InputEdit)>,
    unsaved_lost: bool,
    save_version: Option<u64>,
    loading: Option<Progress>,
}

fn by_rows(m: Motion) -> bool {
    matches!(
        m,
        Motion::Up
            | Motion::Down
            | Motion::PageUp(_)
            | Motion::PageDown(_)
            | Motion::Home
            | Motion::End
    )
}

#[derive(Clone, Debug)]
pub struct ParseJob {
    lang: Option<Lang>,
    text: Rope,
    tree: Option<Tree>,
    edits: Vec<InputEdit>,
    version: u64,
    epoch: u64,
    lines: Range<usize>,
    highlight: bool,
    cursor: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct MinimapJob {
    lang: Option<Lang>,
    text: Rope,
    tree: Option<Tree>,
    version: u64,
}

#[derive(Clone, Debug)]
pub struct MinimapDone {
    version: u64,
    rows: Vec<Vec<Bar>>,
}

impl MinimapJob {
    pub fn run(self) -> MinimapDone {
        let n = self.text.len_lines().min(MINIMAP_COLOURED);
        let spans = match (self.lang, self.tree.as_ref()) {
            (Some(l), Some(t)) => syntax::highlight_lines(l, t, &self.text, 0..n),
            _ => Vec::new(),
        };
        MinimapDone {
            version: self.version,
            rows: minimap_rows(&self.text, &spans),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Parsed {
    version: u64,
    epoch: u64,
    tree: Option<Tree>,
    lines: Range<usize>,
    spans: Vec<Vec<Span>>,
    folds: Option<Vec<FoldRange>>,
    highlight: bool,
    symbols: Option<Symbols>,
}

impl ParseJob {
    pub fn run(self) -> Parsed {
        let mut tree = self.tree;
        let reparsed = tree.is_none() || !self.edits.is_empty();
        if let Some(t) = tree.as_mut() {
            for e in &self.edits {
                t.edit(e);
            }
        }
        let tree = match self.lang {
            None => None,
            Some(_) if tree.is_some() && self.edits.is_empty() => tree,
            Some(l) => syntax::parse(l, &self.text, tree.as_ref()),
        };
        let n = self.text.len_lines();
        let lines = self.lines.start.min(n)..self.lines.end.min(n);
        let spans = match (self.lang, tree.as_ref()) {
            (Some(l), Some(t)) if self.highlight => {
                syntax::highlight_lines(l, t, &self.text, lines.clone())
            }
            _ => Vec::new(),
        };
        let folds = (reparsed || self.lang.is_none())
            .then(|| syntax::ranges_of(self.lang, tree.as_ref(), &self.text));
        let symbols = match (self.cursor, self.lang, tree.as_ref()) {
            (Some(at), Some(l), Some(t)) => Some(Symbols {
                version: self.version,
                offset: at,
                path: syntax::symbol_path(l, t, &self.text, at),
                siblings: syntax::symbol_siblings(l, t, &self.text, at),
            }),
            _ => None,
        };
        Parsed {
            version: self.version,
            epoch: self.epoch,
            tree,
            lines,
            spans,
            folds,
            highlight: self.highlight,
            symbols,
        }
    }
}

#[derive(Clone, Debug)]
pub struct HunkJob {
    base: Arc<str>,
    committed: Option<Arc<str>>,
    text: Rope,
    version: u64,
    generation: u64,
    seq: u64,
}

#[derive(Clone, Debug)]
pub struct HunksDone {
    version: u64,
    generation: u64,
    list: Vec<Hunk>,
    committed: Vec<Hunk>,
    seq: u64,
}

impl HunkJob {
    pub fn run(self) -> HunksDone {
        HunksDone {
            version: self.version,
            generation: self.generation,
            list: hunks(&self.base, &self.text),
            committed: self
                .committed
                .map(|c| hunks(&c, &self.text))
                .unwrap_or_default(),
            seq: self.seq,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SaveJob {
    text: Rope,
    encoding: Encoding,
    eol: LineEnding,
    step: u64,
    expect: Option<DiskStamp>,
    force: bool,
}

#[derive(Debug)]
pub enum Opened {
    Text {
        model: Box<EditorModel>,
        rest: Option<Loader>,
    },
    Binary(Binary),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Taken {
    Loading(Progress),
    Done,
    Binary(Binary),
    Failed(LoadError),
    Stale,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SaveError {
    #[error("changed on disk since it was opened: not overwritten")]
    ChangedOnDisk,
    #[error("{0}")]
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveDone {
    step: u64,
    format: (Encoding, LineEnding),
    outcome: Result<DiskStamp, SaveError>,
}

impl SaveJob {
    pub fn run(self, path: &Path) -> SaveDone {
        let outcome = (|| {
            if let Some(why) = unencodable(&self.text, self.encoding) {
                return Err(SaveError::Failed(why));
            }
            if !self.force {
                if matches!(stamp_file(path), Err(LoadError::NotRegular)) {
                    return Err(SaveError::ChangedOnDisk);
                }
                let now = stamp_now(path).map_err(SaveError::Failed)?;
                if now.is_some() && now != self.expect {
                    return Err(SaveError::ChangedOnDisk);
                }
            }
            let mut stamp = None;
            write_atomic(path, |out| {
                let mut w = Stamping::new(out);
                encode_to(&self.text, self.encoding, self.eol, &mut w)?;
                stamp = Some(w.stamp.finish());
                Ok(())
            })
            .map_err(|e| SaveError::Failed(format!("{}: {e}", path.display())))?;
            stamp.ok_or_else(|| SaveError::Failed("nothing was written".into()))
        })();
        SaveDone {
            step: self.step,
            format: (self.encoding, self.eol),
            outcome,
        }
    }

    pub fn lost(&self) -> SaveDone {
        SaveDone {
            step: self.step,
            format: (self.encoding, self.eol),
            outcome: Err(SaveError::Failed("the save stopped".into())),
        }
    }
}

#[derive(Clone, Debug)]
pub struct CheckJob {
    generation: u64,
    expect: Option<DiskStamp>,
    reload: bool,
    text: Rope,
    version: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Fresh {
    format: Format,
    patch: Option<(Range<usize>, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Disk {
    Gone,
    Read(DiskStamp, Option<Result<Fresh, LoadError>>),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckEnd {
    Done,
    Refused(String),
    Again { reload: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    generation: u64,
    reload: bool,
    version: u64,
    disk: Disk,
}

impl CheckJob {
    pub fn run(self, path: &Path) -> Checked {
        let gone = |e: &LoadError| matches!(e, LoadError::Io(_)) && !path.exists();
        let disk = match stamp_file(path) {
            Ok(stamp) if Some(stamp) == self.expect => Disk::Read(stamp, None),
            Ok(stamp) => match read_text(path) {
                Ok((text, format, read)) => Disk::Read(
                    read,
                    Some(Ok(Fresh {
                        patch: reload_patch(&self.text, &text),
                        format,
                    })),
                ),
                Err(e) if gone(&e) => Disk::Gone,
                Err(LoadError::Binary) => Disk::Read(stamp, Some(Err(LoadError::Binary))),
                Err(e) => Disk::Failed(e.to_string()),
            },
            Err(e) if gone(&e) => Disk::Gone,
            Err(e) => Disk::Failed(e.to_string()),
        };
        Checked {
            generation: self.generation,
            reload: self.reload,
            version: self.version,
            disk,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reaction {
    Ignore,
    Same,
    Reload,
    Ask(External),
}

#[derive(Clone, Copy, Debug)]
struct Facts {
    dirty: bool,
    saving: bool,
    known: Option<DiskStamp>,
    now: Option<DiskStamp>,
    decodable: bool,
    asked: bool,
}

fn decide(f: Facts) -> Reaction {
    if f.saving {
        Reaction::Ignore
    } else if f.now == f.known {
        Reaction::Same
    } else if f.now.is_none() {
        Reaction::Ask(External::Deleted)
    } else if f.decodable && (f.asked || !f.dirty) {
        Reaction::Reload
    } else {
        Reaction::Ask(External::Changed)
    }
}

fn trailing_fix(text: &Rope, policy: TrailingNewline) -> Option<(Range<usize>, String)> {
    let n = text.len_chars();
    match policy {
        TrailingNewline::Keep => None,
        TrailingNewline::Ensure => (n > 0 && text.char(n - 1) != '\n').then(|| (n..n, "\n".into())),
        TrailingNewline::Strip => {
            let k = (0..n).rev().take_while(|i| text.char(*i) == '\n').count();
            (k > 0).then(|| (n - k..n, String::new()))
        }
    }
}

fn encoding_name(e: Encoding) -> String {
    match e {
        Encoding::Utf8 { bom: false } => "UTF-8".into(),
        Encoding::Utf8 { bom: true } => "UTF-8 BOM".into(),
        Encoding::Utf16 { little: true, .. } => "UTF-16 LE".into(),
        Encoding::Utf16 { little: false, .. } => "UTF-16 BE".into(),
        Encoding::Legacy(l) => l.name().to_owned(),
    }
}

impl EditorModel {
    pub fn open(path: &Path, rel: &str) -> Result<Opened, LoadError> {
        Self::open_with(path, rel, CHUNK)
    }

    pub(crate) fn open_with(path: &Path, rel: &str, chunk: usize) -> Result<Opened, LoadError> {
        let (text, format, stamp, rest) = match Loader::begin(path, chunk)? {
            First::Binary(b) => return Ok(Opened::Binary(b)),
            First::Text {
                text,
                format,
                stamp,
                rest,
            } => (text, format, stamp, rest),
        };
        let progress = rest.as_ref().map(Loader::progress);
        let mut model = Self::from_text(&text, format, rel, progress);
        model.disk = stamp;
        let rest = rest.map(|mut l| {
            l.id = model.instance;
            l
        });
        Ok(Opened::Text {
            model: Box::new(model),
            rest,
        })
    }

    pub fn load(path: &Path, rel: &str) -> Result<Self, LoadError> {
        let (mut model, mut rest) = match Self::open(path, rel)? {
            Opened::Binary(_) => return Err(LoadError::Binary),
            Opened::Text { model, rest } => (*model, rest),
        };
        while let Some(loader) = rest.take() {
            let (piece, more) = loader.next();
            rest = more;
            match model.take_piece(piece) {
                Taken::Loading(_) | Taken::Done | Taken::Stale => {}
                Taken::Binary(_) => return Err(LoadError::Binary),
                Taken::Failed(e) => return Err(e),
            }
        }
        if model.loading.is_none() {
            model.parse_now();
        }
        Ok(model)
    }

    #[cfg(test)]
    pub(crate) fn from_bytes(bytes: &[u8], rel: &str) -> Result<Self, LoadError> {
        let d = super::text::decode(bytes)?;
        let format = Format {
            encoding: d.encoding,
            eol: d.eol,
            lossless: d.lossless,
        };
        Ok(Self::from_text(&d.text, format, rel, None))
    }

    fn from_text(text: &str, f: Format, rel: &str, loading: Option<Progress>) -> Self {
        let lang = syntax::detect(rel, text.lines().next());
        let doc = Document::new(text);
        let indent = detect_indent(doc.text());
        let mut model = Self {
            instance: NEXT_INSTANCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            lang,
            encoding: f.encoding,
            eol: f.eol,
            opened: f.encoding,
            disk_format: (f.encoding, f.eol),
            indent,
            lossless: f.lossless,
            epoch: 0,
            saved_step: doc.step_id(),
            doc,
            tree: None,
            tree_version: 0,
            pending: Vec::new(),
            parsing: false,
            highlights: None,
            symbols: None,
            minimap: None,
            mapping: false,
            base: None,
            committed_base: None,
            committed_seq: 0,
            hunks: None,
            diffing: false,
            brackets: None,
            disk: None,
            saving: None,
            save_again: false,
            trailing: TrailingNewline::Keep,
            seen: None,
            unreadable: false,
            force: false,
            checked_at: 0,
            external: External::None,
            folds: Folds::default(),
            folds_at: None,
            unsaved: Vec::new(),
            unsaved_lost: false,
            save_version: None,
            loading,
        };
        if loading.is_none() {
            model.parse_now();
        }
        model.brackets = matching_bracket(model.doc.text(), 0);
        model
    }

    fn parse_now(&mut self) {
        if self.folds_at == Some(self.doc.version()) {
            return;
        }
        let text = self.doc.text();
        let tree = self.lang.and_then(|l| syntax::parse(l, text, None));
        self.folds
            .set_ranges(syntax::ranges_of(self.lang, tree.as_ref(), text), &[]);
        self.lang = self.lang.filter(|_| tree.is_some());
        self.tree = tree;
        self.tree_version = self.doc.version();
        self.pending.clear();
        self.folds_at = Some(self.doc.version());
    }

    #[cfg(test)]
    pub(crate) fn format_and_disk(&self) -> (Format, Option<DiskStamp>) {
        let f = Format {
            encoding: self.encoding,
            eol: self.eol,
            lossless: self.lossless,
        };
        (f, self.disk)
    }

    pub fn loading(&self) -> Option<Progress> {
        self.loading
    }

    pub fn take_piece(&mut self, piece: Piece) -> Taken {
        if piece.id != self.instance || self.loading.is_none() {
            return Taken::Stale;
        }
        match piece.body {
            Body::Text {
                text,
                restart,
                progress,
                end,
            } => {
                if let Some(encoding) = restart {
                    self.doc.replace_loaded(text);
                    self.saved_step = self.doc.step_id();
                    self.encoding = encoding;
                    self.opened = encoding;
                } else {
                    self.doc.append_loaded(text);
                }
                let Some((stamp, f)) = end else {
                    self.loading = Some(progress);
                    return Taken::Loading(progress);
                };
                self.loading = None;
                self.encoding = f.encoding;
                self.opened = f.encoding;
                self.eol = f.eol;
                self.disk_format = (f.encoding, f.eol);
                self.lossless = f.lossless;
                self.saved_step = self.doc.step_id();
                self.disk = Some(stamp);
                self.seen = Some(stamp);
                Taken::Done
            }
            Body::Binary(b) => {
                self.stop_loading();
                Taken::Binary(b)
            }
            Body::Failed(e) => {
                self.stop_loading();
                Taken::Failed(e)
            }
        }
    }

    fn stop_loading(&mut self) {
        self.loading = None;
        self.lossless = false;
    }

    pub fn doc(&self) -> &Document {
        &self.doc
    }

    pub fn indent(&self) -> Indent {
        self.indent
    }

    pub fn read_only(&self) -> bool {
        !self.lossless || self.loading.is_some()
    }

    pub fn is_dirty(&self) -> bool {
        self.doc.step_id() != self.saved_step || (self.encoding, self.eol) != self.disk_format
    }

    pub fn saving(&self) -> bool {
        self.saving.is_some()
    }

    pub fn lang(&self) -> Option<Lang> {
        self.lang
    }

    pub fn set_lang(&mut self, lang: Option<Lang>) {
        if lang == self.lang {
            return;
        }
        self.lang = lang;
        self.tree = None;
        self.pending.clear();
        self.highlights = None;
        self.symbols = None;
        self.minimap = None;
        self.mapping = false;
        self.parsing = false;
        self.folds_at = None;
        self.epoch += 1;
    }

    pub fn set_indent(&mut self, indent: Indent) {
        self.indent = indent;
    }

    pub fn set_line_ending(&mut self, crlf: bool) -> bool {
        if self.read_only() {
            return false;
        }
        self.eol = LineEnding { crlf, mixed: false };
        true
    }

    pub fn set_encoding(&mut self, e: SaveEncoding) -> bool {
        if self.read_only() {
            return false;
        }
        self.encoding = match e {
            SaveEncoding::Utf8 => Encoding::Utf8 { bom: false },
            SaveEncoding::Utf8Bom => Encoding::Utf8 { bom: true },
            SaveEncoding::AsOpened => self.opened,
        };
        true
    }

    pub fn encoding_name(&self) -> String {
        encoding_name(self.encoding)
    }

    pub fn opened_encoding_name(&self) -> String {
        encoding_name(self.opened)
    }

    pub fn line_ending_name(&self) -> &'static str {
        match (self.eol.mixed, self.eol.crlf) {
            (true, _) => "Mixed",
            (false, true) => "CRLF",
            (false, false) => "LF",
        }
    }

    pub fn version(&self) -> u64 {
        self.doc.version()
    }

    pub fn job_lost(&mut self) {
        self.parsing = false;
        self.diffing = false;
        self.mapping = false;
    }

    pub fn brackets(&self) -> Option<(usize, usize)> {
        self.brackets
    }

    pub fn spans(&self, line: usize) -> &[Span] {
        self.highlights
            .as_ref()
            .filter(|h| h.lines.contains(&line))
            .and_then(|h| h.spans.get(line - h.lines.start))
            .map_or(&[], Vec::as_slice)
    }

    pub fn highlighted(&self, visible: Range<usize>) -> bool {
        let n = self.doc.text().len_lines();
        let want = visible.start.min(n)..visible.end.min(n);
        self.lang.is_none()
            || self.highlights.as_ref().is_some_and(|h| {
                h.version == self.doc.version()
                    && h.lines.start <= want.start
                    && want.end <= h.lines.end
            })
    }

    pub fn hunks(&self) -> &[Hunk] {
        self.hunks.as_ref().map_or(&[], |h| h.list.as_slice())
    }

    pub fn saved_line(&self, line: usize) -> Option<usize> {
        if !self.is_dirty() {
            return Some(line);
        }
        if self.unsaved_lost {
            return None;
        }
        self.unsaved.iter().rev().try_fold(line, |l, (_, e)| {
            let (start, old, new) = (e.start_position, e.old_end_position, e.new_end_position);
            if l < start.row {
                Some(l)
            } else if l > new.row {
                Some(l - new.row + old.row)
            } else if l == new.row
                && (l > start.row || start.column == 0)
                && new.column == 0
                && old.column == 0
            {
                Some(old.row)
            } else {
                None
            }
        })
    }

    pub fn saved_lines(&self) -> Option<usize> {
        let now = self.doc.text().len_lines();
        if !self.is_dirty() {
            return Some(now);
        }
        if self.unsaved_lost {
            return None;
        }
        let grown: i64 = self
            .unsaved
            .iter()
            .map(|(_, e)| {
                let rows = |p: tree_sitter::Point| i64::try_from(p.row).unwrap_or(0);
                rows(e.new_end_position) - rows(e.old_end_position)
            })
            .sum();
        usize::try_from(i64::try_from(now).ok()? - grown).ok()
    }

    pub fn fold_ranges(&self) -> &[FoldRange] {
        self.folds.ranges()
    }

    pub fn fold_range_at(&self, line: usize) -> Option<FoldRange> {
        self.folds.range_at(line)
    }

    pub fn folded_at(&self, line: usize) -> Option<FoldRange> {
        self.folds.folded_at(line)
    }

    pub fn visible_rows(&self, top: usize, rows: usize) -> Vec<usize> {
        self.folds
            .visible_rows(top, rows, self.doc.text().len_lines())
    }

    pub fn step_rows(&self, line: usize, delta: i64) -> usize {
        self.folds.step(line, delta, self.doc.text().len_lines())
    }

    pub fn rows_between(&self, a: usize, b: usize) -> usize {
        self.folds.rows_between(a, b)
    }

    pub fn visible_line(&self, line: usize) -> usize {
        self.folds.visible_line(line)
    }

    pub fn rows(&self, (top, sub): (usize, usize), n: usize, wrap: Wrap) -> Vec<Row> {
        wrap::rows_from(self.doc.text(), &self.folds, (top, sub), n, wrap)
    }

    pub fn rows_cached(
        &self,
        cache: &mut RowCache,
        at: (usize, usize),
        n: usize,
        wrap: Wrap,
    ) -> Vec<Row> {
        let key = (self.instance, self.version());
        cache.rows_from(self.doc.text(), &self.folds, key, at, n, wrap)
    }

    pub fn step_cached(
        &self,
        cache: &mut RowCache,
        at: (usize, usize),
        delta: i64,
        wrap: Wrap,
    ) -> (usize, usize) {
        let key = (self.instance, self.version());
        cache.step(self.doc.text(), &self.folds, key, at, delta, wrap)
    }

    pub fn row_of(&self, line: usize, ch: usize, wrap: Wrap) -> Row {
        wrap::row_of(self.doc.text(), line, ch, wrap)
    }

    pub fn clear_goal(&mut self) {
        self.doc.clear_goal();
    }

    pub fn cursor_row(&self, wrap: Wrap) -> Row {
        let (line, ch) = self.doc.line_col(self.doc.selection().head);
        self.row_of(line, ch, wrap)
    }

    pub fn step_wrapped(&self, at: (usize, usize), delta: i64, wrap: Wrap) -> (usize, usize) {
        wrap::step(self.doc.text(), &self.folds, at, delta, wrap)
    }

    pub fn rows_between_wrapped(
        &self,
        a: (usize, usize),
        b: (usize, usize),
        wrap: Wrap,
        cap: usize,
    ) -> usize {
        wrap::rows_between(self.doc.text(), &self.folds, a, b, wrap, cap)
    }

    pub fn command_in(&mut self, cmd: Command, wrap: Wrap) -> bool {
        match (cmd, wrap) {
            (Command::Move(m, extend), Wrap::Cols(_)) if by_rows(m) => {
                self.row_move(m, extend, wrap);
                self.brackets = matching_bracket(self.doc.text(), self.doc.selection().head);
                self.reveal_cursor();
                false
            }
            (cmd, _) => self.command(cmd),
        }
    }

    fn row_move(&mut self, m: Motion, extend: bool, wrap: Wrap) {
        let text = self.doc.text();
        let (line, ch) = self.doc.line_col(self.doc.selection().head);
        let row = wrap::row_of(text, line, ch, wrap);
        let base = text.line_to_char(line);
        let rows = match m {
            Motion::Up => -1,
            Motion::Down => 1,
            Motion::PageUp(n) => -i64::try_from(n.max(1)).unwrap_or(i64::MAX),
            Motion::PageDown(n) => i64::try_from(n.max(1)).unwrap_or(i64::MAX),
            Motion::Home if row.sub > 0 && ch != row.start => {
                return self.doc.set_cursor(base + row.start, extend);
            }
            Motion::End if !row.last && ch != row.cursor_end() => {
                return self.doc.set_cursor(base + row.cursor_end(), extend);
            }
            _ => return self.doc.motion(m, extend),
        };
        let slice = text.line(line);
        let goal = self
            .doc
            .goal()
            .unwrap_or_else(|| row.indent + display_col(slice, ch).saturating_sub(row.start_col));
        let to = wrap::step(text, &self.folds, (line, row.sub), rows, wrap);
        if to == (line, row.sub) {
            let total = text.len_lines();
            if rows > 0 && self.folds.visible_line(total - 1) != total - 1 {
                return self.doc.motion(Motion::End, extend);
            }
            let end = if rows < 0 { 0 } else { text.len_chars() };
            return self.doc.set_cursor(end, extend);
        }
        let target = wrap::line_rows(text, to.0, wrap)[to.1];
        let slice = text.line(to.0);
        let col = target.start_col + goal.saturating_sub(target.indent);
        let at = char_at_col(slice, col).clamp(target.start, target.cursor_end());
        let pos = text.line_to_char(to.0) + at;
        self.doc.place(pos, extend, Some(goal));
    }

    fn cursor_to_header(&mut self) {
        let (line, col) = self.doc.line_col(self.doc.selection().head);
        let shown = self.folds.visible_line(line);
        if shown != line {
            let pos = self.doc.pos(shown, col);
            self.doc.select(Selection::cursor(pos));
            self.brackets = matching_bracket(self.doc.text(), pos);
        }
    }

    pub fn fold(&mut self, line: usize) -> bool {
        let done = self.folds.fold(line).is_some();
        self.cursor_to_header();
        done
    }

    pub fn unfold(&mut self, line: usize) -> bool {
        self.folds.unfold(line)
    }

    pub fn fold_all(&mut self) -> bool {
        let done = self.folds.fold_all();
        self.cursor_to_header();
        done
    }

    pub fn unfold_all(&mut self) -> bool {
        self.folds.unfold_all()
    }

    pub fn toggle(&mut self, line: usize) -> bool {
        if self.folds.folded_at(line).is_some() {
            self.unfold(line)
        } else {
            self.fold(line)
        }
    }

    pub fn toggle_at_cursor(&mut self) -> bool {
        let line = self.doc.line_col(self.doc.selection().head).0;
        self.toggle(line)
    }

    pub fn command(&mut self, cmd: Command) -> bool {
        let editing = !matches!(
            cmd,
            Command::Move(..)
                | Command::Click(..)
                | Command::Word(_)
                | Command::SelectAll
                | Command::SelectNext
        );
        if editing && self.read_only() {
            return false;
        }
        let v0 = self.doc.version();
        let edits = match cmd {
            Command::Type(s) => self.doc.type_text(&s),
            Command::Paste(s) => self.doc.paste(&s),
            Command::Newline => self.doc.newline(),
            Command::Backspace => self.doc.backspace(),
            Command::Delete => self.doc.delete_forward(),
            Command::Indent => self.doc.indent(self.indent),
            Command::Outdent => self.doc.outdent(self.indent),
            Command::Cut => self.doc.delete_selection(),
            Command::Undo => self.doc.undo(),
            Command::Redo => self.doc.redo(),
            Command::Move(m, extend) => {
                self.vertical(m, extend);
                Vec::new()
            }
            Command::Click(pos, extend) => {
                self.doc.set_cursor(pos, extend);
                Vec::new()
            }
            Command::Word(pos) => {
                self.doc.select_word(pos);
                Vec::new()
            }
            Command::SelectAll => {
                self.doc.select_all();
                Vec::new()
            }
            Command::SelectNext => {
                self.doc.select_next();
                Vec::new()
            }
            Command::ToggleComment => self
                .doc
                .toggle_comment(self.lang.map_or(Comment::None, Lang::comment)),
        };
        let changed = self.record(v0, edits);
        self.reveal_cursor();
        changed
    }

    fn vertical(&mut self, m: Motion, extend: bool) {
        let rows = match m {
            Motion::Up => -1,
            Motion::Down => 1,
            Motion::PageUp(n) => -i64::try_from(n.max(1)).unwrap_or(i64::MAX),
            Motion::PageDown(n) => i64::try_from(n.max(1)).unwrap_or(i64::MAX),
            _ => 0,
        };
        if rows == 0 || !self.folds.any() {
            self.doc.motion(m, extend);
            return;
        }
        let total = self.doc.text().len_lines();
        let line = self.doc.line_col(self.doc.selection().head).0;
        let target = self.folds.step(line, rows, total);
        let motion = match target.cmp(&line) {
            std::cmp::Ordering::Greater => Motion::PageDown(target - line),
            std::cmp::Ordering::Less => Motion::PageUp(line - target),
            std::cmp::Ordering::Equal
                if rows > 0 && self.folds.visible_line(total - 1) != total - 1 =>
            {
                Motion::End
            }
            std::cmp::Ordering::Equal => m,
        };
        self.doc.motion(motion, extend);
    }

    fn reveal_cursor(&mut self) {
        let line = self.doc.line_col(self.doc.selection().head).0;
        self.folds.reveal(line);
    }

    fn record(&mut self, v0: u64, edits: Vec<InputEdit>) -> bool {
        let changed = !edits.is_empty();
        if edits.len() > SHIFT_LIMIT {
            self.highlights = None;
        }
        self.folds.shift(&edits, edits.len() <= SHIFT_LIMIT);
        let v = v0 + 1;
        self.unsaved
            .extend(edits.iter().enumerate().map(|(i, e)| (v + i as u64, *e)));
        if self.unsaved.len() > UNSAVED_CAP {
            self.unsaved.clear();
            self.unsaved_lost = true;
        }
        for (i, e) in edits.into_iter().enumerate() {
            if let Some(h) = self.highlights.as_mut()
                && !h.shift(&e)
            {
                self.highlights = None;
            }
            self.pending.push((v0 + 1 + i as u64, e));
        }
        self.brackets = matching_bracket(self.doc.text(), self.doc.selection().head);
        changed
    }

    pub fn go_to_line(&mut self, line: usize) {
        self.go_to(line, 0);
    }

    pub fn go_to(&mut self, line: usize, col: usize) {
        let pos = self.doc.pos(line, col);
        self.doc.select(Selection::cursor(pos));
        self.brackets = matching_bracket(self.doc.text(), pos);
        self.reveal_cursor();
    }

    pub fn select_range(&mut self, r: Range<usize>) {
        self.doc.select(Selection {
            anchor: r.start,
            head: r.end,
        });
        self.brackets = matching_bracket(self.doc.text(), self.doc.selection().head);
        self.reveal_cursor();
    }

    pub fn find_job(&self, query: Query) -> FindJob {
        FindJob {
            text: self.doc.text().clone(),
            query,
            version: self.doc.version(),
        }
    }

    pub fn replace_one(&mut self, found: &Found, with: &str) -> Option<bool> {
        if found.version != self.doc.version() || self.read_only() {
            return None;
        }
        let sel = self.doc.selection().range();
        let m = &found.matches;
        let Some(i) = find::current(m, &sel) else {
            if let Some(next) = find::step(m, &sel, false) {
                self.select_range(m[next].clone());
            }
            return Some(false);
        };
        let v0 = self.doc.version();
        let edits = self.doc.replace_ranges(&[(m[i].clone(), with.to_owned())]);
        self.record(v0, edits);
        let delta = with.chars().count().cast_signed() - m[i].len().cast_signed();
        let shifted = |r: &Range<usize>| {
            let at = |p: usize| (p.cast_signed() + delta).cast_unsigned();
            at(r.start)..at(r.end)
        };
        if let Some(next) = m.get(i + 1) {
            self.select_range(shifted(next));
        } else if i > 0 {
            self.select_range(m[0].clone());
        } else {
            let end = m[i].start + with.chars().count();
            self.select_range(end..end);
        }
        Some(true)
    }

    pub fn replace_all(&mut self, found: &Found, with: &str) -> Option<usize> {
        if found.version != self.doc.version() || self.read_only() {
            return None;
        }
        let edits: Vec<(Range<usize>, String)> = found
            .matches
            .iter()
            .map(|r| (r.clone(), with.to_owned()))
            .collect();
        let v0 = self.doc.version();
        let changes = self.doc.replace_ranges(&edits);
        self.record(v0, changes);
        Some(edits.len())
    }

    pub fn external(&self) -> External {
        self.external
    }

    pub fn check_job(&self, generation: u64, reload: bool) -> CheckJob {
        CheckJob {
            generation,
            expect: self.disk,
            reload,
            text: self.doc.text().clone(),
            version: self.doc.version(),
        }
    }

    pub fn checked(&mut self, c: Checked) -> CheckEnd {
        if self.loading.is_some() {
            return if c.reload {
                CheckEnd::Refused("the file is still loading".into())
            } else {
                CheckEnd::Done
            };
        }
        if !c.reload {
            if c.generation < self.checked_at {
                return CheckEnd::Done;
            }
            self.checked_at = c.generation;
        }
        let (now, text) = match c.disk {
            Disk::Gone => (None, None),
            Disk::Read(stamp, text) => (Some(stamp), text),
            Disk::Failed(why) => {
                if self.saving.is_some() {
                    return CheckEnd::Done;
                }
                self.unreadable = true;
                self.external = External::Changed;
                return if c.reload {
                    CheckEnd::Refused(why)
                } else {
                    CheckEnd::Done
                };
            }
        };
        self.unreadable = false;
        if now.is_some() && now != self.disk && text.is_none() {
            return CheckEnd::Done;
        }
        let (decoded, why) = match text {
            Some(Ok(fresh)) => (Some(fresh), None),
            Some(Err(e)) => (None, Some(e.to_string())),
            None => (None, None),
        };
        let facts = Facts {
            dirty: self.is_dirty(),
            saving: self.saving.is_some(),
            known: self.disk,
            now,
            decodable: decoded.is_some(),
            asked: c.reload,
        };
        match decide(facts) {
            Reaction::Ignore => CheckEnd::Done,
            Reaction::Same => {
                self.external = External::None;
                CheckEnd::Done
            }
            Reaction::Reload => match (now, decoded) {
                (Some(_), Some(_)) if c.version != self.doc.version() => {
                    CheckEnd::Again { reload: c.reload }
                }
                (Some(stamp), Some(fresh)) => {
                    self.take_disk(stamp, fresh.format, fresh.patch);
                    CheckEnd::Done
                }
                _ => CheckEnd::Done,
            },
            Reaction::Ask(e) => {
                self.seen = now;
                self.external = e;
                match why {
                    Some(why) if c.reload => CheckEnd::Refused(why),
                    _ => CheckEnd::Done,
                }
            }
        }
    }

    fn take_disk(&mut self, stamp: DiskStamp, d: Format, patch: Option<(Range<usize>, String)>) {
        let v0 = self.doc.version();
        let edits = self.doc.reload(patch);
        self.record(v0, edits);
        self.doc.seal();
        self.saved_step = self.doc.step_id();
        self.unsaved.clear();
        self.unsaved_lost = false;
        self.encoding = d.encoding;
        self.opened = d.encoding;
        self.eol = d.eol;
        self.disk_format = (d.encoding, d.eol);
        self.lossless = d.lossless;
        self.disk = Some(stamp);
        self.seen = Some(stamp);
        self.external = External::None;
    }

    pub fn keep_mine(&mut self) {
        self.disk = self.seen;
        self.force = self.unreadable;
        self.external = External::None;
    }

    pub fn parse_job(&mut self, visible: Range<usize>) -> Option<ParseJob> {
        if self.parsing || self.loading.is_some() {
            return None;
        }
        let version = self.doc.version();
        let Some(lang) = self.lang else {
            if self.folds_at == Some(version) {
                return None;
            }
            self.parsing = true;
            return Some(ParseJob {
                lang: None,
                text: self.doc.text().clone(),
                tree: None,
                edits: Vec::new(),
                version,
                epoch: self.epoch,
                lines: 0..0,
                highlight: false,
                cursor: None,
            });
        };
        let n = self.doc.text().len_lines();
        let want = visible.start.min(n)..visible.end.min(n);
        let current = self.tree.is_some() && self.pending.is_empty();
        let highlight = !(current && self.highlighted(want.clone()));
        let head = self.doc.selection().head;
        let symbols_behind = self
            .symbols
            .as_ref()
            .is_none_or(|s| (s.version, s.offset) != (version, head));
        if !highlight && !symbols_behind {
            return None;
        }
        self.parsing = true;
        Some(ParseJob {
            lang: Some(lang),
            text: self.doc.text().clone(),
            tree: self.tree.clone(),
            edits: self.pending.iter().map(|(_, e)| *e).collect(),
            version,
            epoch: self.epoch,
            lines: want.start.saturating_sub(MARGIN)..want.end + MARGIN,
            highlight,
            cursor: symbols_behind.then_some(head),
        })
    }

    pub fn minimap_job(&mut self) -> Option<MinimapJob> {
        let version = self.doc.version();
        let current = self.minimap.as_ref().is_some_and(|m| m.version == version);
        let tree_ready = self.lang.is_none() || (self.tree.is_some() && self.pending.is_empty());
        if self.mapping || current || !tree_ready || self.loading.is_some() {
            return None;
        }
        self.mapping = true;
        Some(MinimapJob {
            lang: self.lang,
            text: self.doc.text().clone(),
            tree: self.lang.and(self.tree.clone()),
            version,
        })
    }

    pub fn minimap_done(&mut self, d: MinimapDone) {
        self.mapping = false;
        if self.minimap.as_ref().is_none_or(|m| d.version >= m.version) {
            self.minimap = Some(Minimap {
                version: d.version,
                rows: Arc::new(d.rows),
            });
        }
    }

    fn takes_symbols(&self, s: &Symbols) -> bool {
        let head = self.doc.selection().head;
        self.symbols.as_ref().is_none_or(|old| {
            s.version > old.version
                || (s.version == old.version && (s.offset == head || old.offset != head))
        })
    }

    pub fn hunks_key(&self) -> (u64, u64) {
        self.hunks
            .as_ref()
            .map_or((0, 0), |h| (h.version, h.generation))
    }

    pub fn symbols(&self) -> Option<&Symbols> {
        self.symbols.as_ref()
    }

    pub fn minimap(&self) -> Option<&Minimap> {
        self.minimap.as_ref()
    }

    pub fn parsed(&mut self, p: Parsed) {
        if p.epoch != self.epoch {
            return;
        }
        self.parsing = false;
        match p.tree {
            Some(tree) if self.tree.is_none() || p.version > self.tree_version => {
                self.tree = Some(tree);
                self.tree_version = p.version;
                self.pending.retain(|(v, _)| *v > p.version);
            }
            Some(_) => {}
            None => self.lang = None,
        }
        let v = p.version;
        let later: Vec<InputEdit> = self
            .pending
            .iter()
            .filter(|(at, _)| *at > v)
            .map(|(_, e)| *e)
            .collect();
        if let Some(folds) = p.folds
            && later.len() <= SHIFT_LIMIT
            && self.folds_at.is_none_or(|at| v >= at)
        {
            self.folds.set_ranges(folds, &later);
            self.folds_at = Some(v);
        }
        if self.lang.is_none() {
            self.pending.retain(|(at, _)| *at > v);
        }
        if let Some(s) = p.symbols
            && self.takes_symbols(&s)
        {
            self.symbols = Some(s);
        }
        if p.highlight
            && self
                .highlights
                .as_ref()
                .is_none_or(|h| p.version >= h.version)
        {
            let mut h = Highlights {
                version: p.version,
                lines: p.lines,
                spans: p.spans,
            };
            let mut kept = true;
            for (_, e) in self.pending.iter().filter(|(v, _)| *v > p.version) {
                kept = kept && h.shift(e);
            }
            self.highlights = kept.then_some(h);
        }
    }

    pub fn set_base(&mut self, generation: u64, base: Option<String>) {
        if self.base.as_ref().is_some_and(|(g, _)| generation < *g) {
            return;
        }
        if let Some(b) = base {
            self.base = Some((generation, b.into()));
        } else {
            self.base = None;
            self.hunks = None;
        }
    }

    pub fn set_committed_base(&mut self, base: Option<String>) {
        if self.committed_base.as_deref() == base.as_deref() {
            return;
        }
        self.committed_base = base.map(Into::into);
        self.committed_seq += 1;
    }

    pub fn committed_key(&self) -> u64 {
        self.hunks.as_ref().map_or(0, |h| h.seq)
    }

    pub fn committed_hunks(&self) -> &[Hunk] {
        self.hunks.as_ref().map_or(&[], |h| h.committed.as_slice())
    }

    pub fn hunk_job(&mut self) -> Option<HunkJob> {
        let (generation, base) = self.base.clone()?;
        let version = self.doc.version();
        let seq = self.committed_seq;
        let current = self
            .hunks
            .as_ref()
            .is_some_and(|h| h.version == version && h.generation == generation && h.seq == seq);
        if self.diffing || current || self.loading.is_some() {
            return None;
        }
        self.diffing = true;
        Some(HunkJob {
            base,
            committed: self.committed_base.clone(),
            text: self.doc.text().clone(),
            version,
            generation,
            seq,
        })
    }

    pub fn hunks_done(&mut self, d: HunksDone) {
        self.diffing = false;
        let newer = self
            .hunks
            .as_ref()
            .is_none_or(|h| d.version >= h.version && d.generation >= h.generation);
        if newer && self.base.is_some() {
            let committed = if d.seq == self.committed_seq {
                d.committed
            } else {
                self.hunks.take().map(|h| h.committed).unwrap_or_default()
            };
            self.hunks = Some(Hunks {
                version: d.version,
                generation: d.generation,
                list: d.list,
                committed,
                seq: d.seq,
            });
        }
    }

    pub fn save_job(&mut self, policy: TrailingNewline) -> Result<Option<SaveJob>, String> {
        if self.loading.is_some() {
            return Err("the file is still loading".into());
        }
        if self.read_only() {
            return Err("read-only: the file's bytes would not survive a save".into());
        }
        self.trailing = policy;
        self.doc.seal();
        if self.saving.is_some() {
            self.save_again = true;
            return Ok(None);
        }
        if let Some(fix) = trailing_fix(self.doc.text(), policy) {
            let v0 = self.doc.version();
            let edits = self.doc.replace_ranges(&[fix]);
            self.record(v0, edits);
        }
        let step = self.doc.step_id();
        self.saving = Some(step);
        self.save_version = Some(self.doc.version());
        Ok(Some(SaveJob {
            text: self.doc.text().clone(),
            encoding: self.encoding,
            eol: self.eol,
            step,
            expect: self.disk,
            force: self.force,
        }))
    }

    pub fn saved(&mut self, d: SaveDone) -> Result<Option<SaveJob>, SaveError> {
        if self.saving != Some(d.step) {
            return Ok(None);
        }
        self.saving = None;
        let again = std::mem::take(&mut self.save_again);
        let stamp = d.outcome?;
        if let Some(sv) = self.save_version.take() {
            self.unsaved.retain(|(v, _)| *v > sv);
            if self.doc.version() == sv {
                self.unsaved_lost = false;
            }
        }
        self.saved_step = d.step;
        self.disk_format = d.format;
        self.disk = Some(stamp);
        self.seen = Some(stamp);
        self.force = false;
        self.unreadable = false;
        self.external = External::None;
        if again && self.is_dirty() {
            return Ok(self.save_job(self.trailing).ok().flatten());
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests;
