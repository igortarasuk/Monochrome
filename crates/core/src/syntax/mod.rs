use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;

use ropey::Rope;
use tree_sitter::{
    Language, Node, Parser, Query, QueryCursor, StreamingIterator, TextProvider, Tree,
};

pub mod chunk;
mod fold;
mod symbols;
pub(crate) use fold::ranges_of;
pub use fold::{FoldKind, FoldRange, fold_ranges};
pub(crate) use symbols::symbol_siblings;
pub use symbols::{Symbol, SymbolKind, symbol_path};

pub const CLASSES: &[&str] = &[
    "keyword",
    "function",
    "type",
    "string",
    "comment",
    "number",
    "constant",
    "attribute",
    "property",
    "operator",
    "punctuation",
    "variable.builtin",
    "label",
    "text.title",
    "text.literal",
    "text.uri",
    "boolean",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub class: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    Rust,
    TypeScript,
    Tsx,
    Go,
    Python,
    Shell,
    Yaml,
    Toml,
    Json,
    Markdown,
    Hcl,
    Jinja,
    Sql,
    Dockerfile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Comment {
    Line(&'static str),
    Block(&'static str, &'static str),
    None,
}

impl Lang {
    pub const ALL: [Lang; 14] = [
        Lang::Rust,
        Lang::TypeScript,
        Lang::Tsx,
        Lang::Go,
        Lang::Python,
        Lang::Shell,
        Lang::Yaml,
        Lang::Toml,
        Lang::Json,
        Lang::Markdown,
        Lang::Hcl,
        Lang::Jinja,
        Lang::Sql,
        Lang::Dockerfile,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Lang::Rust => "Rust",
            Lang::TypeScript => "TypeScript",
            Lang::Tsx => "TSX",
            Lang::Go => "Go",
            Lang::Python => "Python",
            Lang::Shell => "Shell",
            Lang::Yaml => "YAML",
            Lang::Toml => "TOML",
            Lang::Json => "JSON",
            Lang::Markdown => "Markdown",
            Lang::Hcl => "HCL",
            Lang::Jinja => "Jinja",
            Lang::Sql => "SQL",
            Lang::Dockerfile => "Dockerfile",
        }
    }

    pub(crate) fn comment(self) -> Comment {
        match self {
            Lang::Rust | Lang::TypeScript | Lang::Tsx | Lang::Go => Comment::Line("//"),
            Lang::Python | Lang::Shell | Lang::Yaml | Lang::Toml | Lang::Hcl | Lang::Dockerfile => {
                Comment::Line("#")
            }
            Lang::Sql => Comment::Line("--"),
            Lang::Markdown => Comment::Block("<!--", "-->"),
            Lang::Jinja => Comment::Block("{#", "#}"),
            Lang::Json => Comment::None,
        }
    }
}

fn lang_by_name(file: &str) -> Option<Lang> {
    let lower = file.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or("");
    matches!(stem, "dockerfile" | "containerfile").then_some(Lang::Dockerfile)
}

fn lang_by_extension(ext: &str) -> Option<Lang> {
    Some(match ext.to_ascii_lowercase().as_str() {
        "rs" => Lang::Rust,
        "ts" => Lang::TypeScript,
        "tsx" => Lang::Tsx,
        "go" => Lang::Go,
        "py" | "pyi" => Lang::Python,
        "sh" | "bash" | "zsh" => Lang::Shell,
        "yml" | "yaml" => Lang::Yaml,
        "toml" => Lang::Toml,
        "json" => Lang::Json,
        "md" | "markdown" => Lang::Markdown,
        "tf" | "tfvars" | "hcl" => Lang::Hcl,
        "j2" | "jinja" | "jinja2" => Lang::Jinja,
        "sql" => Lang::Sql,
        "dockerfile" => Lang::Dockerfile,
        _ => return None,
    })
}

fn lang_by_shebang(first_line: &str) -> Option<Lang> {
    let mut words = first_line.strip_prefix("#!")?.split_whitespace();
    let base = |w: &str| w.rsplit('/').next().unwrap_or(w).to_owned();
    let mut prog = base(words.next()?);
    if prog == "env" {
        prog = base(words.find(|w| !w.starts_with('-') && !w.contains('='))?);
    }
    match prog.as_str() {
        "sh" | "bash" | "zsh" | "dash" | "ash" | "ksh" => Some(Lang::Shell),
        p if p.starts_with("python") => Some(Lang::Python),
        _ => None,
    }
}

pub fn detect(path: &str, first_line: Option<&str>) -> Option<Lang> {
    let p = std::path::Path::new(path);
    let name = p.file_name().and_then(std::ffi::OsStr::to_str)?;
    if let Some(l) = lang_by_name(name) {
        return Some(l);
    }
    match p.extension().and_then(std::ffi::OsStr::to_str) {
        Some(ext) => lang_by_extension(ext),
        None => lang_by_shebang(first_line?),
    }
}

fn strip_spell(query: &str) -> String {
    const TOKEN: &str = " @spell";
    let mut out = String::with_capacity(query.len());
    let mut rest = query;
    while let Some(at) = rest.find(TOKEN) {
        let after = &rest[at + TOKEN.len()..];
        let whole = after
            .chars()
            .next()
            .is_none_or(|c| c.is_whitespace() || c == ')');
        out.push_str(&rest[..at]);
        if !whole {
            out.push_str(TOKEN);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

fn class_of(capture: &str) -> Option<usize> {
    let parts: Vec<&str> = capture.split('.').collect();
    let mut best: Option<(usize, usize)> = None;
    for (ix, name) in CLASSES.iter().enumerate() {
        let len = name.split('.').count();
        let all = name.split('.').all(|p| parts.contains(&p));
        if all && best.is_none_or(|(_, l)| len > l) {
            best = Some((ix, len));
        }
    }
    best.map(|(ix, _)| ix)
}

struct Grammar {
    language: Language,
    query: Query,
    classes: Vec<Option<usize>>,
    folds: Vec<Option<FoldKind>>,
}

fn sources(lang: Lang) -> (Language, &'static str) {
    match lang {
        Lang::Rust => (
            tree_sitter_rust::LANGUAGE.into(),
            tree_sitter_rust::HIGHLIGHTS_QUERY,
        ),
        Lang::Tsx => (
            tree_sitter_typescript::LANGUAGE_TSX.into(),
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
        ),
        Lang::TypeScript => (
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
        ),
        Lang::Go => (
            tree_sitter_go::LANGUAGE.into(),
            tree_sitter_go::HIGHLIGHTS_QUERY,
        ),
        Lang::Python => (
            tree_sitter_python::LANGUAGE.into(),
            tree_sitter_python::HIGHLIGHTS_QUERY,
        ),
        Lang::Shell => (
            tree_sitter_bash::LANGUAGE.into(),
            tree_sitter_bash::HIGHLIGHT_QUERY,
        ),
        Lang::Yaml => (
            tree_sitter_yaml::LANGUAGE.into(),
            tree_sitter_yaml::HIGHLIGHTS_QUERY,
        ),
        Lang::Toml => (
            tree_sitter_toml_ng::LANGUAGE.into(),
            tree_sitter_toml_ng::HIGHLIGHTS_QUERY,
        ),
        Lang::Json => (
            tree_sitter_json::LANGUAGE.into(),
            tree_sitter_json::HIGHLIGHTS_QUERY,
        ),
        Lang::Markdown => (
            tree_sitter_md::LANGUAGE.into(),
            tree_sitter_md::HIGHLIGHT_QUERY_BLOCK,
        ),
        Lang::Hcl => (
            tree_sitter_hcl::LANGUAGE.into(),
            include_str!("../../queries/hcl-highlights.scm"),
        ),
        Lang::Jinja => (
            tree_sitter_jinja2::LANGUAGE.into(),
            tree_sitter_jinja2::HIGHLIGHTS_QUERY,
        ),
        Lang::Sql => (
            tree_sitter_sequel::LANGUAGE.into(),
            tree_sitter_sequel::HIGHLIGHTS_QUERY,
        ),
        Lang::Dockerfile => (
            tree_sitter_dockerfile_updated::language(),
            include_str!("../../queries/dockerfile-highlights.scm"),
        ),
    }
}

fn compile(lang: Lang) -> Option<Grammar> {
    let (language, highlights) = sources(lang);
    let query = Query::new(&language, &strip_spell(highlights)).ok()?;
    let classes = query.capture_names().iter().map(|n| class_of(n)).collect();
    let folds = fold::kind_ids(lang, &language);
    Some(Grammar {
        language,
        query,
        classes,
        folds,
    })
}

fn grammar(lang: Lang) -> Option<&'static Grammar> {
    static REGISTRY: OnceLock<HashMap<Lang, OnceLock<Option<Grammar>>>> = OnceLock::new();
    let registry =
        REGISTRY.get_or_init(|| Lang::ALL.iter().map(|l| (*l, OnceLock::new())).collect());
    registry.get(&lang)?.get_or_init(|| compile(lang)).as_ref()
}

pub(crate) fn parse(lang: Lang, text: &Rope, old: Option<&Tree>) -> Option<Tree> {
    let g = grammar(lang)?;
    let mut parser = Parser::new();
    parser.set_language(&g.language).ok()?;
    let mut read = |byte: usize, _: tree_sitter::Point| -> &[u8] {
        match text.get_chunk_at_byte(byte) {
            Some((chunk, start, _, _)) => &chunk.as_bytes()[byte - start..],
            None => &[],
        }
    };
    parser.parse_with_options(&mut read, old, None)
}

struct RopeText<'a>(&'a Rope);

impl<'a> TextProvider<&'a [u8]> for RopeText<'a> {
    type I = Box<dyn Iterator<Item = &'a [u8]> + 'a>;

    fn text(&mut self, node: Node) -> Self::I {
        let len = self.0.len_bytes();
        let range = node.start_byte().min(len)..node.end_byte().min(len);
        Box::new(self.0.byte_slice(range).chunks().map(str::as_bytes))
    }
}

fn classed(
    lang: Lang,
    tree: &Tree,
    text: &Rope,
    bytes: Range<usize>,
) -> Vec<(Range<usize>, usize)> {
    let Some(g) = grammar(lang) else {
        return Vec::new();
    };
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(bytes.clone());
    let mut captures = cursor.captures(&g.query, tree.root_node(), RopeText(text));
    let mut nodes: Vec<(Range<usize>, Option<usize>)> = Vec::new();
    while let Some((m, ix)) = captures.next() {
        let c = m.captures()[*ix];
        let range = c.node.start_byte()..c.node.end_byte();
        let class = g.classes.get(c.index as usize).copied().flatten();
        match nodes.last_mut() {
            Some((last, cls)) if *last == range => *cls = class,
            _ => nodes.push((range, class)),
        }
    }
    let mut out: Vec<(Range<usize>, usize)> = Vec::new();
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut pos = bytes.start;
    let mut emit = |from: usize, to: usize, class: usize| {
        let (from, to) = (from.max(bytes.start), to.min(bytes.end));
        if from < to {
            out.push((from..to, class));
        }
    };
    for (range, class) in nodes {
        let Some(class) = class else { continue };
        while let Some(&(end, cls)) = stack.last() {
            if end > range.start {
                break;
            }
            emit(pos, end, cls);
            pos = pos.max(end);
            stack.pop();
        }
        if let Some(&(_, cls)) = stack.last() {
            emit(pos, range.start, cls);
        }
        pos = pos.max(range.start);
        stack.push((range.end, class));
    }
    while let Some((end, cls)) = stack.pop() {
        emit(pos, end, cls);
        pos = pos.max(end);
    }
    out
}

pub(crate) fn highlight_lines(
    lang: Lang,
    tree: &Tree,
    text: &Rope,
    lines: Range<usize>,
) -> Vec<Vec<Span>> {
    let n = text.len_lines();
    let lines = lines.start.min(n)..lines.end.min(n);
    if lines.is_empty() {
        return Vec::new();
    }
    let start = text.line_to_byte(lines.start);
    let end = text.line_to_byte(lines.end);
    let mut out: Vec<Vec<Span>> = vec![Vec::new(); lines.len()];
    for (range, class) in classed(lang, tree, text, start..end) {
        let mut pos = range.start;
        while pos < range.end {
            let line = text.byte_to_line(pos);
            let line_start = text.line_to_byte(line);
            let line_end = text.line_to_byte(line + 1);
            let content_end = if line + 1 < n { line_end - 1 } else { line_end };
            let to = range.end.min(content_end);
            if to > pos
                && let Some(spans) = out.get_mut(line - lines.start)
            {
                spans.push(Span {
                    range: pos - line_start..to - line_start,
                    class,
                });
            }
            pos = line_end.max(pos + 1);
        }
    }
    out
}

pub fn highlight(lang: Lang, source: &str) -> Vec<Vec<Span>> {
    let rope = Rope::from_str(source);
    let lines = rope.len_lines();
    match parse(lang, &rope, None) {
        Some(tree) => highlight_lines(lang, &tree, &rope, 0..lines),
        None => vec![Vec::new(); lines],
    }
}

#[cfg(test)]
pub(crate) mod tests;
