use tree_sitter::{Node, Parser};

use super::{Lang, detect, sources};

const WINDOW: usize = 60;
const PART: usize = 80;
const OVERLAP: usize = 10;
const LONG: usize = 120;
const GAP_MIN: usize = 1;
const SMALL: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub start: usize,
    pub end: usize,
    pub symbol: Option<String>,
    pub text: String,
    pub calls: Vec<String>,
}

struct Kinds {
    defs: &'static [&'static str],
    containers: &'static [&'static str],
    wrappers: &'static [&'static str],
}

const CALLS: &[&str] = &["call_expression", "call", "new_expression", "command"];
const CALLEE_FIELDS: &[&str] = &[
    "function",
    "constructor",
    "name",
    "field",
    "attribute",
    "property",
];
const NAMES: &[&str] = &[
    "identifier",
    "field_identifier",
    "property_identifier",
    "type_identifier",
    "command_name",
    "word",
];
const CALLS_MAX: usize = 60;

const LEADS: &[&str] = &[
    "line_comment",
    "block_comment",
    "comment",
    "attribute_item",
    "inner_attribute_item",
];

fn kinds(lang: Lang) -> Option<Kinds> {
    Some(match lang {
        Lang::Rust => Kinds {
            defs: &[
                "function_item",
                "function_signature_item",
                "impl_item",
                "trait_item",
                "struct_item",
                "enum_item",
                "union_item",
                "mod_item",
                "macro_definition",
                "const_item",
                "static_item",
                "type_item",
            ],
            containers: &["impl_item", "trait_item", "mod_item"],
            wrappers: &[],
        },
        Lang::Go => Kinds {
            defs: &[
                "function_declaration",
                "method_declaration",
                "type_declaration",
                "const_declaration",
                "var_declaration",
            ],
            containers: &[],
            wrappers: &[],
        },
        Lang::Python => Kinds {
            defs: &[
                "function_definition",
                "class_definition",
                "decorated_definition",
            ],
            containers: &["class_definition", "decorated_definition"],
            wrappers: &[],
        },
        Lang::TypeScript | Lang::Tsx => Kinds {
            defs: &[
                "function_declaration",
                "generator_function_declaration",
                "class_declaration",
                "abstract_class_declaration",
                "method_definition",
                "interface_declaration",
                "type_alias_declaration",
                "enum_declaration",
                "lexical_declaration",
            ],
            containers: &["class_declaration", "abstract_class_declaration"],
            wrappers: &["export_statement"],
        },
        Lang::Shell => Kinds {
            defs: &["function_definition"],
            containers: &[],
            wrappers: &[],
        },
        _ => return None,
    })
}

#[must_use]
pub fn chunks(path: &str, text: &str) -> Vec<Chunk> {
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }
    let last = lines.len() - 1;
    let (spans, calls) = detect(path, lines.first().copied())
        .and_then(|lang| defs(lang, text))
        .unwrap_or_default();
    let mut covered = vec![false; lines.len()];
    let mut out = Vec::new();
    for (s, e, symbol) in spans {
        let (s, e) = (s.min(last), e.min(last));
        if s > e || e - s + 1 < SMALL {
            continue;
        }
        covered[s..=e].iter_mut().for_each(|c| *c = true);
        if e - s + 1 > LONG {
            windows(&lines, (s, e), symbol.as_ref(), PART, &mut out);
        } else {
            out.push(make(&lines, s, e, symbol));
        }
    }
    let mut i = 0;
    while i < lines.len() {
        if covered[i] {
            i += 1;
            continue;
        }
        let s = i;
        while i < lines.len() && !covered[i] {
            i += 1;
        }
        let e = i - 1;
        let filled = lines[s..=e].iter().filter(|l| !l.trim().is_empty()).count();
        if filled >= GAP_MIN {
            windows(&lines, (s, e), None, WINDOW, &mut out);
        }
    }
    out.sort_by_key(|c| (c.start, c.end));
    for c in &mut out {
        for (row, name) in &calls {
            let line = row + 1;
            if (c.start..=c.end).contains(&line)
                && !c.calls.contains(name)
                && c.calls.len() < CALLS_MAX
            {
                c.calls.push(name.clone());
            }
        }
    }
    out
}

fn make(lines: &[&str], s: usize, e: usize, symbol: Option<String>) -> Chunk {
    Chunk {
        start: s + 1,
        end: e + 1,
        symbol,
        text: lines[s..=e].join("\n"),
        calls: Vec::new(),
    }
}

fn windows(
    lines: &[&str],
    (s, e): (usize, usize),
    symbol: Option<&String>,
    size: usize,
    out: &mut Vec<Chunk>,
) {
    let mut a = s;
    loop {
        let b = (a + size - 1).min(e);
        out.push(make(lines, a, b, symbol.cloned()));
        if b >= e {
            break;
        }
        a = b + 1 - OVERLAP;
    }
}

type Span = (usize, usize, Option<String>);

type Call = (usize, String);

fn defs(lang: Lang, text: &str) -> Option<(Vec<Span>, Vec<Call>)> {
    let k = kinds(lang)?;
    let mut parser = Parser::new();
    parser.set_language(&sources(lang).0).ok()?;
    let tree = parser.parse(text, None)?;
    let mut out = Vec::new();
    walk(tree.root_node(), text.as_bytes(), &k, None, &mut out);
    let mut calls = Vec::new();
    collect_calls(tree.root_node(), text.as_bytes(), &mut calls);
    if lang == Lang::Rust {
        calls.retain(|(_, n)| !n.starts_with(char::is_uppercase));
    }
    Some((out, calls))
}

fn collect_calls(root: Node, src: &[u8], out: &mut Vec<Call>) {
    let mut cursor = root.walk();
    let mut down = true;
    loop {
        let node = cursor.node();
        if down
            && CALLS.contains(&node.kind())
            && let Some(name) = callee(node, src)
        {
            out.push((node.start_position().row, name));
        }
        if down && cursor.goto_first_child() {
            continue;
        }
        if cursor.goto_next_sibling() {
            down = true;
            continue;
        }
        if !cursor.goto_parent() {
            break;
        }
        down = false;
    }
}

fn callee(call: Node, src: &[u8]) -> Option<String> {
    let mut n = CALLEE_FIELDS
        .iter()
        .find_map(|f| call.child_by_field_name(f))?;
    for _ in 0..6 {
        if NAMES.contains(&n.kind()) {
            let name = one_line(n, src)?;
            let ok = name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '-');
            return ok.then_some(name);
        }
        n = CALLEE_FIELDS
            .iter()
            .find_map(|f| n.child_by_field_name(f))?;
    }
    None
}

fn walk(node: Node, src: &[u8], k: &Kinds, prefix: Option<&str>, out: &mut Vec<Span>) {
    let mut cursor = node.walk();
    let children: Vec<Node> = node.named_children(&mut cursor).collect();
    for (ix, child) in children.iter().enumerate() {
        let kind = child.kind();
        if k.wrappers.contains(&kind) {
            walk(*child, src, k, prefix, out);
            continue;
        }
        if !k.defs.contains(&kind) {
            continue;
        }
        let name = name_of(*child, src);
        let full = match (prefix, name) {
            (Some(p), Some(n)) => Some(format!("{p}::{n}")),
            (None, n) => n,
            (Some(p), None) => Some(p.to_owned()),
        };
        let top = child.start_position().row;
        let start = lead(&children, ix, top);
        let end_at = child.end_position();
        let end = if end_at.column == 0 && end_at.row > top {
            end_at.row - 1
        } else {
            end_at.row
        };
        if k.containers.contains(&kind)
            && end - top + 1 > LONG
            && let Some(body) = body_of(*child)
        {
            let before = out.len();
            walk(body, src, k, full.as_deref(), out);
            if out.len() > before {
                continue;
            }
        }
        out.push((start, end, full));
    }
}

fn lead(children: &[Node], ix: usize, top: usize) -> usize {
    let mut start = top;
    let mut j = ix;
    while j > 0 {
        let prev = children[j - 1];
        if !LEADS.contains(&prev.kind()) || prev.end_position().row + 1 < start {
            break;
        }
        start = prev.start_position().row;
        j -= 1;
    }
    start
}

fn body_of(node: Node) -> Option<Node> {
    if node.kind() == "decorated_definition" {
        return body_of(node.child_by_field_name("definition")?);
    }
    node.child_by_field_name("body")
}

fn one_line(node: Node, src: &[u8]) -> Option<String> {
    let t = node.utf8_text(src).ok()?;
    Some(t.lines().next().unwrap_or("").trim().to_owned()).filter(|s| !s.is_empty())
}

fn name_of(node: Node, src: &[u8]) -> Option<String> {
    match node.kind() {
        "impl_item" => {
            let ty = one_line(node.child_by_field_name("type")?, src)?;
            Some(match node.child_by_field_name("trait") {
                Some(tr) => format!("{} for {ty}", one_line(tr, src)?),
                None => ty,
            })
        }
        "decorated_definition" => name_of(node.child_by_field_name("definition")?, src),
        "type_declaration" | "const_declaration" | "var_declaration" | "lexical_declaration" => {
            let mut cursor = node.walk();
            let found = node
                .named_children(&mut cursor)
                .find_map(|c| c.child_by_field_name("name"));
            found.and_then(|n| one_line(n, src))
        }
        _ => one_line(node.child_by_field_name("name")?, src),
    }
}

#[cfg(test)]
mod tests;
