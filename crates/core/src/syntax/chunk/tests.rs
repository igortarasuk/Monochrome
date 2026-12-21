use super::*;

fn spans(found: &[Chunk]) -> Vec<(usize, usize, Option<&str>)> {
    found
        .iter()
        .map(|c| (c.start, c.end, c.symbol.as_deref()))
        .collect()
}

fn calls_of<'a>(found: &'a [Chunk], symbol: &str) -> Vec<&'a str> {
    found
        .iter()
        .find(|c| c.symbol.as_deref() == Some(symbol))
        .map(|c| c.calls.iter().map(String::as_str).collect())
        .unwrap_or_default()
}

const RUST: &str = "use std::fmt;

/// Adds two numbers.
#[inline]
pub fn add(a: i32, b: i32) -> i32 {
    let sum = a + b;
    checked(sum)
}

fn checked(v: i32) -> i32 {
    let out = Some(v).unwrap_or(0);
    out
}

fn tiny() {}
";

#[test]
fn rust_functions_are_blocks_with_their_doc_and_attributes() {
    let found = chunks("src/math.rs", RUST);
    assert_eq!(
        spans(&found),
        [
            (1, 2, None),
            (3, 8, Some("add")),
            (10, 13, Some("checked")),
            (14, 15, None),
        ]
    );
    assert!(
        found[1]
            .text
            .starts_with("/// Adds two numbers.\n#[inline]\npub fn add")
    );
    assert_eq!(
        found[3].text, "\nfn tiny() {}",
        "a short definition rides in its gap"
    );
}

#[test]
fn rust_calls_keep_functions_and_methods_not_constructors() {
    let found = chunks("src/math.rs", RUST);
    assert_eq!(calls_of(&found, "add"), ["checked"]);
    assert_eq!(calls_of(&found, "checked"), ["unwrap_or"]);
}

fn method(name: &str) -> String {
    format!(
        "    pub fn {name}(&self) -> usize {{\n{}        self.len()\n    }}\n\n",
        "        let _ = 1;\n".repeat(7)
    )
}

fn long_impl(head: &str, names: &[&str]) -> String {
    let body: String = names.iter().map(|n| method(n)).collect();
    format!("{head} {{\n{body}}}\n")
}

#[test]
fn a_long_impl_is_split_into_its_methods_named_by_type() {
    let names: Vec<String> = (0..13).map(|n| format!("m{n}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let own = long_impl("impl Store", &names);
    assert!(own.lines().count() > 120, "long enough to split");
    let found = chunks("src/store.rs", &own);
    let symbols: Vec<&str> = found.iter().filter_map(|c| c.symbol.as_deref()).collect();
    assert_eq!(symbols.len(), 13);
    assert_eq!(symbols[0], "Store::m0");
    assert_eq!(symbols[12], "Store::m12");
    let traited = long_impl("impl fmt::Display for Store", &names);
    let found = chunks("src/store.rs", &traited);
    assert_eq!(found[0].symbol, None, "the impl line itself");
    assert_eq!(
        found[1].symbol.as_deref(),
        Some("fmt::Display for Store::m0")
    );
    let short = long_impl("impl Store", &names[..2]);
    assert_eq!(
        spans(&chunks("src/store.rs", &short)),
        [(1, 24, Some("Store"))]
    );
}

#[test]
fn a_long_function_is_cut_into_overlapping_parts_of_one_name() {
    let body = "    let _ = 1;\n".repeat(198);
    let text = format!("fn big() {{\n{body}}}\n");
    assert_eq!(text.lines().count(), 200);
    assert_eq!(
        spans(&chunks("src/big.rs", &text)),
        [
            (1, 80, Some("big")),
            (71, 150, Some("big")),
            (141, 200, Some("big")),
        ]
    );
}

#[test]
fn text_without_definitions_is_cut_into_overlapping_windows() {
    let text = (1..=130)
        .map(|n| format!("line {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        spans(&chunks("docs/notes.md", &text)),
        [(1, 60, None), (51, 110, None), (101, 130, None)]
    );
    assert!(chunks("docs/empty.md", "").is_empty());
    assert!(
        chunks("docs/blank.md", "\n\n\n").is_empty(),
        "nothing to find"
    );
}

#[test]
fn go_types_and_methods_are_blocks_with_their_comments() {
    let text = "package store

// Store keeps items.
type Store struct {
\titems []string
\tlimit int
}

// Add appends an item.
func (s *Store) Add(item string) {
\ts.items = append(s.items, item)
\ts.trim()
}
";
    let found = chunks("store/store.go", text);
    assert_eq!(
        spans(&found),
        [(1, 2, None), (3, 7, Some("Store")), (9, 13, Some("Add"))]
    );
    assert_eq!(calls_of(&found, "Add"), ["append", "trim"]);
}

#[test]
fn a_decorated_python_function_starts_at_its_decorator() {
    let text = "import os

@cached
def load(path):
    data = os.path.join(path, \"x\")
    return read(data)
";
    let found = chunks("app/load.py", text);
    assert_eq!(spans(&found), [(1, 2, None), (3, 6, Some("load"))]);
    assert_eq!(calls_of(&found, "load"), ["join", "read"]);
}

#[test]
fn an_exported_typescript_function_is_found_inside_its_export() {
    let text = "export function greet(name: string): string {
  const text = format(name);
  return text.trim();
}
";
    let found = chunks("web/greet.ts", text);
    assert_eq!(spans(&found), [(1, 4, Some("greet"))]);
    assert_eq!(calls_of(&found, "greet"), ["format", "trim"]);
}

#[test]
fn a_script_without_extension_is_read_by_its_shebang() {
    let text = "#!/bin/sh

build() {
  make all
  echo done
}
";
    let found = chunks("deploy", text);
    assert_eq!(spans(&found), [(1, 2, None), (3, 6, Some("build"))]);
    assert_eq!(calls_of(&found, "build"), ["make", "echo"]);
}

#[test]
fn every_written_line_of_a_real_file_is_in_a_block_and_blocks_are_exact() {
    for (path, text) in [
        (
            "crates/core/src/syntax/chunk.rs",
            include_str!("../chunk.rs"),
        ),
        ("crates/core/src/syntax/mod.rs", include_str!("../mod.rs")),
    ] {
        let lines: Vec<&str> = text.lines().collect();
        let found = chunks(path, text);
        assert!(found.windows(2).all(|w| w[0].start <= w[1].start), "{path}");
        for c in &found {
            assert!(1 <= c.start && c.start <= c.end && c.end <= lines.len());
            assert_eq!(c.text, lines[c.start - 1..c.end].join("\n"), "{path}");
        }
        for (n, _) in lines
            .iter()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty())
        {
            let at = n + 1;
            assert!(
                found.iter().any(|c| (c.start..=c.end).contains(&at)),
                "{path}:{at} is in no block"
            );
        }
        assert!(
            found.iter().any(|c| c.symbol.as_deref() == Some("chunks")) || path.ends_with("mod.rs")
        );
    }
}
