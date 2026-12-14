use mono_core::syntax::{self, Lang};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::highlight;
use crate::theme::Look;

pub(crate) const MAX_BLOCKS: usize = 2000;
pub(crate) const MAX_DEPTH: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Run {
    pub text: String,
    pub strong: bool,
    pub emph: bool,
    pub code: bool,
    pub strike: bool,
    pub link: Option<String>,
}

impl Run {
    fn same_style(&self, other: &Run) -> bool {
        (self.strong, self.emph, self.code, self.strike, &self.link)
            == (
                other.strong,
                other.emph,
                other.code,
                other.strike,
                &other.link,
            )
    }
}

pub(crate) type Inline = Vec<Run>;

pub(crate) type CodeLine = Vec<(String, u32)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
    pub task: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Block {
    Heading(u8, Inline),
    Para(Inline),
    Code {
        lang: Option<String>,
        lines: Vec<CodeLine>,
    },
    List {
        start: Option<u64>,
        items: Vec<Item>,
    },
    Quote(Vec<Block>),
    Rule,
    Table {
        align: Vec<Align>,
        head: Vec<Inline>,
        rows: Vec<Vec<Inline>>,
    },
}

#[cfg(test)]
impl Block {
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Block::Heading(..) => "heading",
            Block::Para(_) => "paragraph",
            Block::Code { .. } => "code",
            Block::List { start: None, .. } => "bullets",
            Block::List { .. } => "numbered",
            Block::Quote(_) => "quote",
            Block::Rule => "rule",
            Block::Table { .. } => "table",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MdDoc {
    pub blocks: Vec<Block>,
    pub truncated: bool,
}

enum Frame {
    Root,
    Quote(Vec<Block>),
    List(Option<u64>, Vec<Item>),
    Item(Item),
    Table {
        align: Vec<Align>,
        head: Vec<Inline>,
        rows: Vec<Vec<Inline>>,
        row: Vec<Inline>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sink {
    Para,
    Heading(u8),
    Cell,
}

#[derive(Default)]
struct Builder {
    root: Vec<Block>,
    truncated: bool,
    frames: Vec<Frame>,
    inline: Option<(Sink, Inline)>,
    code: Option<(Option<String>, String)>,
    strong: u32,
    emph: u32,
    strike: u32,
    links: Vec<String>,
    images: Vec<usize>,
    metadata: bool,
    spent: usize,
    opened: Vec<bool>,
    breaks: bool,
}

impl Builder {
    fn spend(&mut self, n: usize) -> bool {
        if self.spent + n > MAX_BLOCKS {
            self.truncated = true;
            return false;
        }
        self.spent += n;
        true
    }

    fn push_block(&mut self, b: Block) {
        if self.spend(1) {
            self.place(b);
        }
    }

    fn place(&mut self, b: Block) {
        let target = self.frames.iter_mut().rev().find_map(|f| match f {
            Frame::Quote(v) => Some(v),
            Frame::Item(i) => Some(&mut i.blocks),
            Frame::Root | Frame::List(..) | Frame::Table { .. } => None,
        });
        match target {
            Some(v) => v.push(b),
            None => self.root.push(b),
        }
    }

    fn open(&mut self, frame: Frame) {
        self.flush();
        let room = self.frames.len() <= MAX_DEPTH;
        if room {
            self.frames.push(frame);
        }
        self.opened.push(room);
    }

    fn close(&mut self) -> bool {
        self.flush();
        self.opened.pop().unwrap_or(false)
    }

    fn unwind(&mut self) {
        match self.frames.pop() {
            Some(Frame::Quote(v)) => self.place(Block::Quote(v)),
            Some(Frame::List(start, items)) => self.place(Block::List { start, items }),
            Some(Frame::Item(item)) => {
                if let Some(Frame::List(_, items)) = self.frames.last_mut() {
                    items.push(item);
                }
            }
            Some(Frame::Table {
                align, head, rows, ..
            }) => self.place(Block::Table { align, head, rows }),
            Some(Frame::Root) | None => {}
        }
    }

    fn flush(&mut self) {
        let Some((into, runs)) = self.inline.take() else {
            return;
        };
        match into {
            Sink::Para if runs.iter().all(|r| r.text.trim().is_empty()) => {}
            Sink::Para => self.push_block(Block::Para(runs)),
            Sink::Heading(n) => self.push_block(Block::Heading(n, runs)),
            Sink::Cell => {
                if let Some(Frame::Table { row, .. }) = self.frames.last_mut() {
                    row.push(runs);
                }
            }
        }
    }

    fn text(&mut self, text: &str, code: bool) {
        if self.metadata {
            return;
        }
        if let Some((_, buf)) = &mut self.code {
            buf.push_str(text);
            return;
        }
        let run = Run {
            text: text.to_owned(),
            strong: self.strong > 0,
            emph: self.emph > 0,
            code,
            strike: self.strike > 0,
            link: self.links.last().cloned(),
        };
        let (_, runs) = self.inline.get_or_insert_with(|| (Sink::Para, Vec::new()));
        match runs.last_mut() {
            Some(last) if !code && !last.code && last.same_style(&run) => {
                last.text.push_str(&run.text);
            }
            _ => runs.push(run),
        }
    }

    fn runs(&self) -> usize {
        self.inline.as_ref().map_or(0, |(_, r)| r.len())
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph => {
                self.flush();
                self.inline = Some((Sink::Para, Vec::new()));
            }
            Tag::Heading { level, .. } => {
                self.flush();
                self.inline = Some((Sink::Heading(level as u8), Vec::new()));
            }
            Tag::BlockQuote(_) | Tag::FootnoteDefinition(_) => {
                self.open(Frame::Quote(Vec::new()));
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => fence_word(&info),
                    CodeBlockKind::Indented => None,
                };
                self.code = Some((lang, String::new()));
            }
            Tag::HtmlBlock => {
                self.flush();
                self.code = Some((None, String::new()));
            }
            Tag::List(start) => self.open(Frame::List(start, Vec::new())),
            Tag::Item => self.open(Frame::Item(Item {
                task: None,
                blocks: Vec::new(),
            })),
            Tag::Table(align) => {
                self.flush();
                self.frames.push(Frame::Table {
                    align: align.into_iter().map(align_of).collect(),
                    head: Vec::new(),
                    rows: Vec::new(),
                    row: Vec::new(),
                });
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(Frame::Table { row, .. }) = self.frames.last_mut() {
                    row.clear();
                }
            }
            Tag::TableCell => self.inline = Some((Sink::Cell, Vec::new())),
            Tag::Emphasis => self.emph += 1,
            Tag::Strong => self.strong += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Link { dest_url, .. } => self.links.push(dest_url.into_string()),
            Tag::Image { dest_url, .. } => {
                self.images.push(self.runs());
                self.links.push(dest_url.into_string());
            }
            Tag::MetadataBlock(_) => self.metadata = true,
            Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::Superscript
            | Tag::Subscript => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::TableCell => self.flush(),
            TagEnd::BlockQuote(_) | TagEnd::FootnoteDefinition => {
                if self.close()
                    && let Some(Frame::Quote(v)) = self.frames.pop()
                {
                    self.push_block(Block::Quote(v));
                }
            }
            TagEnd::CodeBlock | TagEnd::HtmlBlock => {
                if let Some((lang, code)) = self.code.take() {
                    let room = MAX_BLOCKS.saturating_sub(self.spent);
                    let block = code_block(lang, &code, room);
                    let n = match &block {
                        Block::Code { lines, .. } => lines.len(),
                        _ => 1,
                    };
                    if n == 0 || code.lines().count() > n {
                        self.truncated = true;
                    }
                    if n > 0 && self.spend(n) {
                        self.place(block);
                    }
                }
            }
            TagEnd::Item => {
                if self.close()
                    && let Some(Frame::Item(item)) = self.frames.pop()
                    && self.spend(1)
                    && let Some(Frame::List(_, items)) = self.frames.last_mut()
                {
                    items.push(item);
                }
            }
            TagEnd::List(_) => {
                if self.close()
                    && let Some(Frame::List(start, items)) = self.frames.pop()
                {
                    self.push_block(Block::List { start, items });
                }
            }
            TagEnd::TableHead => {
                if let Some(Frame::Table { head, row, .. }) = self.frames.last_mut() {
                    *head = std::mem::take(row);
                }
            }
            TagEnd::TableRow => {
                if self.spend(1)
                    && let Some(Frame::Table { rows, row, .. }) = self.frames.last_mut()
                {
                    rows.push(std::mem::take(row));
                }
            }
            TagEnd::Table => {
                if let Some(Frame::Table {
                    align, head, rows, ..
                }) = self.frames.pop()
                {
                    self.push_block(Block::Table { align, head, rows });
                }
            }
            TagEnd::Emphasis => self.emph = self.emph.saturating_sub(1),
            TagEnd::Strong => self.strong = self.strong.saturating_sub(1),
            TagEnd::Strikethrough => self.strike = self.strike.saturating_sub(1),
            TagEnd::Link => {
                self.links.pop();
            }
            TagEnd::Image => {
                let before = self.images.pop().unwrap_or(0);
                if self.runs() == before
                    && let Some(url) = self.links.last().cloned()
                {
                    self.text(&url, false);
                }
                self.links.pop();
            }
            TagEnd::MetadataBlock(_) => self.metadata = false,
            TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::Superscript
            | TagEnd::Subscript => {}
        }
    }

    fn event(&mut self, e: Event<'_>) {
        match e {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) | Event::InlineMath(t) | Event::DisplayMath(t) | Event::Html(t) => {
                self.text(&t, false);
            }
            Event::InlineHtml(t) if is_br(&t) => self.text("\n", false),
            Event::InlineHtml(_) => {}
            Event::Code(t) => self.text(&t, true),
            Event::SoftBreak => self.text(if self.breaks { "\n" } else { " " }, false),
            Event::HardBreak => self.text("\n", false),
            Event::FootnoteReference(l) => self.text(&format!("[{l}]"), false),
            Event::Rule => {
                self.flush();
                self.push_block(Block::Rule);
            }
            Event::TaskListMarker(done) => {
                if let Some(Frame::Item(i)) = self.frames.last_mut() {
                    i.task = Some(done);
                }
            }
        }
    }
}

fn is_br(tag: &str) -> bool {
    let inner: String = tag.chars().filter(|c| !c.is_whitespace()).collect();
    matches!(inner.to_ascii_lowercase().as_str(), "<br>" | "<br/>")
}

fn align_of(a: Alignment) -> Align {
    match a {
        Alignment::Center => Align::Center,
        Alignment::Right => Align::Right,
        Alignment::None | Alignment::Left => Align::Left,
    }
}

fn fence_word(info: &str) -> Option<String> {
    let word = info
        .trim_start()
        .trim_start_matches(['{', '.'])
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '{' | '}'))
        .next()?
        .trim();
    (!word.is_empty()).then(|| word.to_ascii_lowercase())
}

pub(crate) fn fence_lang(word: &str) -> Option<Lang> {
    let word = word.to_ascii_lowercase();
    Lang::ALL
        .into_iter()
        .find(|l| l.name().eq_ignore_ascii_case(&word))
        .or_else(|| syntax::detect(&format!("fence.{word}"), None))
}

fn untab(s: &str) -> String {
    s.replace('\t', "    ")
}

fn code_block(lang: Option<String>, code: &str, room: usize) -> Block {
    let code = code.strip_suffix('\n').unwrap_or(code);
    let end = code
        .match_indices('\n')
        .nth(room.saturating_sub(1))
        .map_or(code.len(), |(at, _)| at);
    let code = if room == 0 { "" } else { &code[..end] };
    let grammar = lang.as_deref().and_then(fence_lang);
    let spans = grammar.map(|g| syntax::highlight(g, code));
    let lines = code
        .split('\n')
        .enumerate()
        .map(|(ix, line)| match spans.as_ref().and_then(|s| s.get(ix)) {
            Some(spans) => highlight::segments(Look::DEFAULT, line.len(), spans)
                .into_iter()
                .filter_map(|(r, c)| Some((untab(line.get(r)?), c)))
                .collect(),
            None => vec![(untab(line), highlight::TEXT)],
        })
        .take(room)
        .collect();
    Block::Code { lang, lines }
}

pub(crate) fn parse(text: &str) -> MdDoc {
    parse_with(text, false)
}

pub(crate) fn parse_chat(text: &str) -> MdDoc {
    parse_with(text, true)
}

fn parse_with(text: &str, breaks: bool) -> MdDoc {
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut b = Builder {
        frames: vec![Frame::Root],
        breaks,
        ..Builder::default()
    };
    for e in Parser::new_ext(text, opts) {
        b.event(e);
        if b.truncated {
            break;
        }
    }
    b.flush();
    while b.frames.len() > 1 {
        b.unwind();
    }
    MdDoc {
        blocks: b.root,
        truncated: b.truncated,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LinkTo {
    Web(String),
    File(String),
    Nowhere(String),
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(v)) => {
                out.push(v);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn has_scheme(url: &str) -> bool {
    url.split_once(':').is_some_and(|(s, _)| {
        s.len() > 1
            && s.starts_with(|c: char| c.is_ascii_alphabetic())
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

pub(crate) fn route(from: &str, url: &str) -> LinkTo {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return LinkTo::Web(url.to_owned());
    }
    if has_scheme(url) {
        return LinkTo::Nowhere(format!("cannot open {url}: not a web address"));
    }
    let path = url.split(['#', '?']).next().unwrap_or("");
    if path.is_empty() {
        return LinkTo::Nowhere("links within the document are not followed".into());
    }
    let path = percent_decode(path);
    let mut parts: Vec<&str> = Vec::new();
    if !path.starts_with('/') {
        parts.extend(from.split('/').filter(|s| !s.is_empty()));
        parts.pop();
    }
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." if parts.pop().is_some() => {}
            ".." => return LinkTo::Nowhere(format!("{url} leaves the repository")),
            s => parts.push(s),
        }
    }
    if parts.is_empty() {
        return LinkTo::Nowhere(format!("{url} is the repository itself"));
    }
    LinkTo::File(parts.join("/"))
}

#[cfg(test)]
mod tests;
