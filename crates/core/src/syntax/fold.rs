use ropey::{Rope, RopeSlice};
use tree_sitter::{Language, Node, Tree};

use super::{Lang, grammar, parse};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FoldKind {
    Block,
    Function,
    Class,
    Object,
    Array,
    Imports,
    Indent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FoldRange {
    pub start_line: usize,
    pub end_line: usize,
    pub kind: FoldKind,
}

impl FoldRange {
    pub fn hidden(&self) -> usize {
        self.end_line - self.start_line
    }
}

use FoldKind::{Array, Block, Class, Function, Imports, Object};

type Table = &'static [(&'static str, FoldKind)];

const RUST: Table = &[
    ("function_item", Function),
    ("closure_expression", Function),
    ("struct_item", Class),
    ("enum_item", Class),
    ("impl_item", Class),
    ("trait_item", Class),
    ("mod_item", Class),
    ("union_item", Class),
    ("block", Block),
    ("declaration_list", Block),
    ("field_declaration_list", Block),
    ("enum_variant_list", Block),
    ("match_block", Block),
    ("token_tree", Block),
    ("array_expression", Array),
    ("field_initializer_list", Object),
    ("use_declaration", Imports),
];

const TYPESCRIPT: Table = &[
    ("function_declaration", Function),
    ("function_expression", Function),
    ("generator_function_declaration", Function),
    ("method_definition", Function),
    ("arrow_function", Function),
    ("class_declaration", Class),
    ("class", Class),
    ("interface_declaration", Class),
    ("enum_declaration", Class),
    ("statement_block", Block),
    ("class_body", Block),
    ("interface_body", Block),
    ("enum_body", Block),
    ("switch_body", Block),
    ("object_type", Block),
    ("jsx_element", Block),
    ("object", Object),
    ("object_pattern", Object),
    ("array", Array),
    ("array_pattern", Array),
    ("import_statement", Imports),
];

const GO: Table = &[
    ("function_declaration", Function),
    ("method_declaration", Function),
    ("func_literal", Function),
    ("type_declaration", Class),
    ("block", Block),
    ("field_declaration_list", Block),
    ("const_declaration", Block),
    ("var_declaration", Block),
    ("literal_value", Object),
    ("import_declaration", Imports),
];

const PYTHON: Table = &[
    ("function_definition", Function),
    ("class_definition", Class),
    ("if_statement", Block),
    ("for_statement", Block),
    ("while_statement", Block),
    ("with_statement", Block),
    ("try_statement", Block),
    ("dictionary", Object),
    ("dictionary_comprehension", Object),
    ("list", Array),
    ("list_comprehension", Array),
    ("tuple", Array),
    ("import_statement", Imports),
    ("import_from_statement", Imports),
];

const SHELL: Table = &[
    ("function_definition", Function),
    ("compound_statement", Block),
    ("if_statement", Block),
    ("for_statement", Block),
    ("while_statement", Block),
    ("case_statement", Block),
];

const YAML: Table = &[
    ("block_mapping_pair", Object),
    ("block_sequence_item", Object),
    ("flow_mapping", Object),
    ("flow_sequence", Array),
];

const TOML: Table = &[
    ("table", Block),
    ("table_array_element", Block),
    ("inline_table", Object),
    ("array", Array),
];

const JSON: Table = &[("object", Object), ("array", Array)];

const HCL: Table = &[("block", Block), ("object", Object), ("tuple", Array)];

const MARKDOWN: Table = &[
    ("section", Block),
    ("fenced_code_block", Block),
    ("list", Array),
];

const SQL: Table = &[("statement", Block), ("subquery", Block), ("list", Array)];

fn table(lang: Lang) -> Table {
    match lang {
        Lang::Rust => RUST,
        Lang::TypeScript | Lang::Tsx => TYPESCRIPT,
        Lang::Go => GO,
        Lang::Python => PYTHON,
        Lang::Shell => SHELL,
        Lang::Yaml => YAML,
        Lang::Toml => TOML,
        Lang::Json => JSON,
        Lang::Hcl => HCL,
        Lang::Markdown => MARKDOWN,
        Lang::Sql => SQL,
        Lang::Jinja | Lang::Dockerfile => &[],
    }
}

fn kind_of(lang: Lang, kind: &str) -> Option<FoldKind> {
    if lang == Lang::Dockerfile && kind.ends_with("_instruction") {
        return Some(Block);
    }
    table(lang)
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, f)| *f)
}

pub(super) fn kind_ids(lang: Lang, language: &Language) -> Vec<Option<FoldKind>> {
    (0..language.node_kind_count())
        .map(|id| {
            let id = u16::try_from(id).ok()?;
            let named = language.node_kind_is_named(id);
            named.then(|| kind_of(lang, language.node_kind_for_id(id)?))?
        })
        .collect()
}

fn by_tree(lang: Lang) -> bool {
    lang != Lang::Jinja
}

fn lines_of(node: Node<'_>) -> (usize, usize) {
    let (s, e) = (node.start_position(), node.end_position());
    let end = if e.column == 0 && e.row > s.row {
        e.row - 1
    } else {
        e.row
    };
    (s.row, end)
}

fn push(out: &mut Vec<FoldRange>, (s, e): (usize, usize), kind: FoldKind) {
    if e > s {
        out.push(FoldRange {
            start_line: s,
            end_line: e,
            kind,
        });
    }
}

fn tree_ranges(lang: Lang, tree: &Tree) -> Vec<FoldRange> {
    let Some(kinds) = grammar(lang).map(|g| g.folds.as_slice()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut stack = vec![tree.root_node()];
    let mut cursor = tree.walk();
    while let Some(node) = stack.pop() {
        let mut run: Option<(usize, usize)> = None;
        for child in node.named_children(&mut cursor) {
            let (s, e) = lines_of(child);
            let kind = kinds.get(usize::from(child.kind_id())).copied().flatten();
            if kind == Some(FoldKind::Imports) {
                run = match run {
                    Some((rs, re)) if s <= re + 1 => Some((rs, re.max(e))),
                    other => {
                        if let Some(r) = other {
                            push(&mut out, r, FoldKind::Imports);
                        }
                        Some((s, e))
                    }
                };
            } else if let Some(r) = run.take() {
                push(&mut out, r, FoldKind::Imports);
            }
            if e > s {
                if let Some(k) = kind.filter(|k| *k != FoldKind::Imports) {
                    push(&mut out, (s, e), k);
                }
                stack.push(child);
            }
        }
        if let Some(r) = run {
            push(&mut out, r, FoldKind::Imports);
        }
    }
    out
}

fn indent_of(line: RopeSlice<'_>) -> Option<usize> {
    let mut cols = 0;
    for c in line.chars() {
        match c {
            ' ' => cols += 1,
            '\t' => cols += 4,
            '\n' | '\r' => return None,
            _ => return Some(cols),
        }
    }
    None
}

fn indent_ranges(text: &Rope) -> Vec<FoldRange> {
    let mut out = Vec::new();
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut last = 0;
    for (i, line) in text.lines().enumerate() {
        let Some(ind) = indent_of(line) else { continue };
        while let Some(&(start, depth)) = open.last() {
            if depth < ind {
                break;
            }
            open.pop();
            push(&mut out, (start, last), FoldKind::Indent);
        }
        open.push((i, ind));
        last = i;
    }
    while let Some((start, _)) = open.pop() {
        push(&mut out, (start, last), FoldKind::Indent);
    }
    out
}

fn finish(mut ranges: Vec<FoldRange>) -> Vec<FoldRange> {
    ranges.sort_by_key(|r| (r.start_line, std::cmp::Reverse(r.end_line)));
    ranges.dedup_by_key(|r| r.start_line);
    ranges
}

pub(crate) fn ranges_of(lang: Option<Lang>, tree: Option<&Tree>, text: &Rope) -> Vec<FoldRange> {
    finish(match (lang, tree) {
        (Some(l), Some(t)) if by_tree(l) => tree_ranges(l, t),
        _ => indent_ranges(text),
    })
}

pub fn fold_ranges(lang: Option<Lang>, source: &str) -> Vec<FoldRange> {
    let rope = Rope::from_str(source);
    let tree = lang.and_then(|l| parse(l, &rope, None));
    ranges_of(lang, tree.as_ref(), &rope)
}

#[cfg(test)]
mod tests;
