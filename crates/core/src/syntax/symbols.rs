use ropey::Rope;
use tree_sitter::{Node, Tree};

use super::Lang;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SymbolKind {
    Function,
    Type,
    Module,
    Object,
    Array,
    Value,
    Heading,
    Table,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    pub start: usize,
}

const NAME_MAX: usize = 60;
const SIBLINGS_MAX: usize = 500;
const VISIT_MAX: usize = 50_000;

fn node_text(node: Node, text: &Rope) -> String {
    let len = text.len_bytes();
    let range = node.start_byte().min(len)..node.end_byte().min(len);
    let raw = text.byte_slice(range).to_string();
    let line = raw.trim().lines().next().unwrap_or("").trim().to_owned();
    if line.chars().count() > NAME_MAX {
        let cut: String = line.chars().take(NAME_MAX - 1).collect();
        format!("{cut}…")
    } else {
        line
    }
}

fn unquoted(node: Node, text: &Rope) -> String {
    let t = node_text(node, text);
    let q = |c: char| c == '"' || c == '\'';
    t.trim_start_matches(q).trim_end_matches(q).to_owned()
}

fn field_text(node: Node, field: &str, text: &Rope) -> Option<String> {
    Some(node_text(node.child_by_field_name(field)?, text))
}

fn value_kind(node: Option<Node>) -> SymbolKind {
    let mut node = node;
    while let Some(n) = node {
        match n.kind() {
            "block_mapping" | "flow_mapping" | "object" => return SymbolKind::Object,
            "block_sequence" | "flow_sequence" | "array" => return SymbolKind::Array,
            "block_node" | "flow_node" => node = n.named_child(0),
            _ => return SymbolKind::Value,
        }
    }
    SymbolKind::Value
}

fn index_in_parent(node: Node, like: impl Fn(Node) -> bool) -> usize {
    let Some(parent) = node.parent() else {
        return 0;
    };
    let mut cursor = parent.walk();
    parent
        .named_children(&mut cursor)
        .filter(|c| like(*c))
        .take_while(|c| c.id() != node.id())
        .count()
}

fn rust(node: Node, text: &Rope) -> Option<(String, SymbolKind)> {
    let named = |kind| Some((field_text(node, "name", text)?, kind));
    match node.kind() {
        "function_item" => named(SymbolKind::Function),
        "struct_item" | "enum_item" | "trait_item" | "union_item" => named(SymbolKind::Type),
        "mod_item" => named(SymbolKind::Module),
        "impl_item" => {
            let ty = field_text(node, "type", text)?;
            let name = match field_text(node, "trait", text) {
                Some(tr) => format!("impl {tr} for {ty}"),
                None => format!("impl {ty}"),
            };
            Some((name, SymbolKind::Type))
        }
        _ => None,
    }
}

fn typescript(node: Node, text: &Rope) -> Option<(String, SymbolKind)> {
    let named = |kind| Some((field_text(node, "name", text)?, kind));
    match node.kind() {
        "function_declaration" | "generator_function_declaration" | "method_definition" => {
            named(SymbolKind::Function)
        }
        "class_declaration" | "abstract_class_declaration" | "interface_declaration" => {
            named(SymbolKind::Type)
        }
        "variable_declarator" => {
            let value = node.child_by_field_name("value")?;
            let function = matches!(value.kind(), "arrow_function" | "function_expression");
            function.then(|| named(SymbolKind::Function)).flatten()
        }
        _ => None,
    }
}

fn yaml(node: Node, text: &Rope) -> Option<(String, SymbolKind)> {
    match node.kind() {
        "block_mapping_pair" | "flow_pair" => {
            let key = unquoted(node.child_by_field_name("key")?, text);
            Some((key, value_kind(node.child_by_field_name("value"))))
        }
        "block_sequence_item" => {
            let index = index_in_parent(node, |c| c.kind() == "block_sequence_item");
            Some((index.to_string(), value_kind(node.named_child(0))))
        }
        "flow_node" if node.parent()?.kind() == "flow_sequence" => {
            let index = index_in_parent(node, |c| c.kind() == "flow_node");
            Some((index.to_string(), value_kind(Some(node))))
        }
        _ => None,
    }
}

fn json(node: Node, text: &Rope) -> Option<(String, SymbolKind)> {
    if node.kind() == "pair" {
        let key = unquoted(node.child_by_field_name("key")?, text);
        return Some((key, value_kind(node.child_by_field_name("value"))));
    }
    let in_array = node.parent()?.kind() == "array" && node.kind() != "comment";
    in_array.then(|| {
        let index = index_in_parent(node, |c| c.kind() != "comment");
        (index.to_string(), value_kind(Some(node)))
    })
}

fn symbol_of(lang: Lang, node: Node, text: &Rope) -> Option<(String, SymbolKind)> {
    let named = |kind| Some((field_text(node, "name", text)?, kind));
    match (lang, node.kind()) {
        (Lang::Rust, _) => rust(node, text),
        (Lang::TypeScript | Lang::Tsx, _) => typescript(node, text),
        (Lang::Go, "function_declaration" | "method_declaration")
        | (Lang::Python, "function_definition") => named(SymbolKind::Function),
        (Lang::Go, "type_spec") | (Lang::Python, "class_definition") => named(SymbolKind::Type),
        (Lang::Yaml, _) => yaml(node, text),
        (Lang::Json, _) => json(node, text),
        (Lang::Markdown, "section") => {
            let heading = node.named_child(0)?;
            let content = heading.child_by_field_name("heading_content")?;
            Some((node_text(content, text), SymbolKind::Heading))
        }
        (Lang::Toml, "table" | "table_array_element") => {
            let key = node.named_child(0)?;
            Some((node_text(key, text), SymbolKind::Table))
        }
        _ => None,
    }
}

fn jump_char(node: Node, text: &Rope) -> usize {
    let at = node
        .child_by_field_name("name")
        .or_else(|| node.child_by_field_name("key"))
        .unwrap_or(node);
    text.byte_to_char(at.start_byte().min(text.len_bytes()))
}

fn symbol(lang: Lang, node: Node, text: &Rope) -> Option<Symbol> {
    let (name, kind) = symbol_of(lang, node, text)?;
    Some(Symbol {
        name,
        kind,
        start: jump_char(node, text),
    })
}

fn path_nodes<'t>(lang: Lang, tree: &'t Tree, text: &Rope, offset: usize) -> Vec<Node<'t>> {
    let byte = text.char_to_byte(offset.min(text.len_chars()));
    let Some(mut node) = tree.root_node().descendant_for_byte_range(byte, byte) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    loop {
        if symbol_of(lang, node, text).is_some() {
            out.push(node);
        }
        match node.parent() {
            Some(p) => node = p,
            None => break,
        }
    }
    out.reverse();
    out
}

pub fn symbol_path(lang: Lang, tree: &Tree, text: &Rope, offset: usize) -> Vec<Symbol> {
    path_nodes(lang, tree, text, offset)
        .into_iter()
        .filter_map(|n| symbol(lang, n, text))
        .collect()
}

fn children(lang: Lang, parent: Node, text: &Rope) -> Vec<Symbol> {
    let mut out = Vec::new();
    let mut stack = vec![parent];
    let mut visited = 0;
    while let Some(node) = stack.pop() {
        visited += 1;
        if visited > VISIT_MAX || out.len() >= SIBLINGS_MAX {
            break;
        }
        if node.id() != parent.id()
            && let Some(s) = symbol(lang, node, text)
        {
            out.push(s);
            continue;
        }
        let mut cursor = node.walk();
        let at = stack.len();
        stack.extend(node.named_children(&mut cursor));
        stack[at..].reverse();
    }
    out
}

pub(crate) fn symbol_siblings(
    lang: Lang,
    tree: &Tree,
    text: &Rope,
    offset: usize,
) -> Vec<Vec<Symbol>> {
    let nodes = path_nodes(lang, tree, text, offset);
    std::iter::once(tree.root_node())
        .chain(nodes.iter().copied())
        .take(nodes.len())
        .map(|parent| children(lang, parent, text))
        .collect()
}

#[cfg(test)]
mod tests;
