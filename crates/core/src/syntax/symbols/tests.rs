use ropey::Rope;

use super::super::{Lang, parse};
use super::*;

fn path_at(lang: Lang, src: &str, marker: &str) -> Vec<(String, SymbolKind)> {
    let rope = Rope::from_str(src);
    let tree = parse(lang, &rope, None).unwrap();
    let at = rope.byte_to_char(src.find(marker).unwrap());
    symbol_path(lang, &tree, &rope, at)
        .into_iter()
        .map(|s| (s.name, s.kind))
        .collect()
}

fn names(path: &[(String, SymbolKind)]) -> Vec<&str> {
    path.iter().map(|(n, _)| n.as_str()).collect()
}

#[test]
fn rust_names_modules_impls_and_functions() {
    let src = "mod m {\n    impl<T> Tr for S<T> {\n        fn run(&self) {\n            let here = 1;\n        }\n    }\n}\nstruct Top { x: u8 }\nenum E { A }\nimpl S {}\n";
    let p = path_at(Lang::Rust, src, "here");
    assert_eq!(names(&p), ["m", "impl Tr for S<T>", "run"]);
    let kinds: Vec<SymbolKind> = p.iter().map(|(_, k)| *k).collect();
    assert_eq!(
        kinds,
        [SymbolKind::Module, SymbolKind::Type, SymbolKind::Function]
    );
    assert_eq!(names(&path_at(Lang::Rust, src, "x: u8")), ["Top"]);
    assert_eq!(names(&path_at(Lang::Rust, src, "A }")), ["E"]);
    assert_eq!(names(&path_at(Lang::Rust, src, "S {}")), ["impl S"]);
}

#[test]
fn a_cursor_outside_every_symbol_has_an_empty_path() {
    let src = "use std::io;\n\nfn f() {}\n";
    assert!(path_at(Lang::Rust, src, "std").is_empty());
    let rope = Rope::from_str(src);
    let tree = parse(Lang::Rust, &rope, None).unwrap();
    assert!(
        symbol_path(Lang::Rust, &tree, &rope, 10_000).is_empty(),
        "past the end"
    );
}

#[test]
fn go_names_functions_methods_and_types() {
    let src =
        "package p\n\ntype T struct{ a int }\n\nfunc (r *T) M() {\n\tx := 1\n}\n\nfunc F() {}\n";
    assert_eq!(names(&path_at(Lang::Go, src, "x :=")), ["M"]);
    assert_eq!(names(&path_at(Lang::Go, src, "a int")), ["T"]);
    assert_eq!(names(&path_at(Lang::Go, src, "{}")), ["F"]);
}

#[test]
fn python_names_classes_and_defs() {
    let src = "class A:\n    def f(self):\n        pass\n";
    let p = path_at(Lang::Python, src, "pass");
    assert_eq!(names(&p), ["A", "f"]);
    assert_eq!(p[1].1, SymbolKind::Function);
}

#[test]
fn typescript_names_classes_methods_and_bound_arrows() {
    let src = "class A {\n  m() { return 1; }\n}\nfunction f() { return 2; }\nconst g = () => 3;\nconst n = 4;\n";
    for lang in [Lang::TypeScript, Lang::Tsx] {
        assert_eq!(names(&path_at(lang, src, "return 1")), ["A", "m"]);
        assert_eq!(names(&path_at(lang, src, "return 2")), ["f"]);
        assert_eq!(names(&path_at(lang, src, "3;")), ["g"]);
        assert!(path_at(lang, src, "4;").is_empty(), "not a function");
    }
}

#[test]
fn yaml_gives_keys_and_indices_with_their_value_kinds() {
    let src = "- name: a\n  block:\n    - name: b\n      tags: [x, y]\n";
    let p = path_at(Lang::Yaml, src, "b\n");
    assert_eq!(names(&p), ["0", "block", "0", "name"]);
    let kinds: Vec<SymbolKind> = p.iter().map(|(_, k)| *k).collect();
    assert_eq!(
        kinds,
        [
            SymbolKind::Object,
            SymbolKind::Array,
            SymbolKind::Object,
            SymbolKind::Value
        ]
    );
    let flow = path_at(Lang::Yaml, src, "y]");
    assert_eq!(names(&flow), ["0", "block", "0", "tags", "1"]);
    assert_eq!(flow[3].1, SymbolKind::Array);
}

#[test]
fn yaml_names_the_pipeline_fixture() {
    let src = include_str!("../../../../../tests/fixtures/ui/pipeline.yml");
    let p = path_at(Lang::Yaml, src, "stage: build");
    assert!(!p.is_empty(), "a key path");
    assert_eq!(p.last().map(|(n, _)| n.as_str()), Some("stage"));
}

#[test]
fn json_gives_keys_and_indices() {
    let src = "{\"a\": [1, {\"b\": 2}], \"c\": {}}";
    let p = path_at(Lang::Json, src, "2}");
    assert_eq!(names(&p), ["a", "1", "b"]);
    let kinds: Vec<SymbolKind> = p.iter().map(|(_, k)| *k).collect();
    assert_eq!(
        kinds,
        [SymbolKind::Array, SymbolKind::Object, SymbolKind::Value]
    );
}

#[test]
fn markdown_nests_headings() {
    let src = "# Top\n\ntext\n\n## Sub\n\nmore here\n";
    let p = path_at(Lang::Markdown, src, "more");
    assert_eq!(names(&p), ["Top", "Sub"]);
    assert!(p.iter().all(|(_, k)| *k == SymbolKind::Heading));
}

#[test]
fn toml_names_tables() {
    let src = "[pkg]\nname = 1\n\n[[bin]]\nx = 2\n";
    assert_eq!(names(&path_at(Lang::Toml, src, "name")), ["pkg"]);
    assert_eq!(names(&path_at(Lang::Toml, src, "x =")), ["bin"]);
}

#[test]
fn other_languages_give_an_empty_path() {
    for (lang, src, at) in [
        (Lang::Shell, "f() {\n  echo hi\n}\n", "echo"),
        (Lang::Sql, "select 1;\n", "1"),
        (Lang::Hcl, "a {\n  b = 1\n}\n", "b ="),
    ] {
        assert!(path_at(lang, src, at).is_empty(), "{lang:?}");
    }
}

#[test]
fn a_long_name_is_cut_and_a_jump_lands_on_the_name() {
    let long = "x".repeat(80);
    let src = format!("fn {long}() {{ let y = 1; }}\n");
    let rope = Rope::from_str(&src);
    let tree = parse(Lang::Rust, &rope, None).unwrap();
    let at = src.find("y =").unwrap();
    let path = symbol_path(Lang::Rust, &tree, &rope, at);
    assert_eq!(path[0].name.chars().count(), NAME_MAX);
    assert!(path[0].name.ends_with('…'));
    assert_eq!(path[0].start, 3, "the name, after `fn `");
}

#[test]
fn siblings_list_each_parts_neighbours_in_order() {
    let src =
        "mod m {\n    fn a() {}\n    fn b() { let here = 1; }\n    fn c() {}\n}\nfn top() {}\n";
    let rope = Rope::from_str(src);
    let tree = parse(Lang::Rust, &rope, None).unwrap();
    let at = src.find("here").unwrap();
    let sib = symbol_siblings(Lang::Rust, &tree, &rope, at);
    let names: Vec<Vec<&str>> = sib
        .iter()
        .map(|l| l.iter().map(|s| s.name.as_str()).collect())
        .collect();
    assert_eq!(names, [vec!["m", "top"], vec!["a", "b", "c"]]);
    let c = &sib[1][2];
    assert_eq!(&src[c.start..=c.start], "c", "a jump lands on the name");
    assert!(
        symbol_siblings(Lang::Rust, &tree, &rope, 0).len() == 1,
        "one list per part"
    );
}

#[test]
fn json_siblings_skip_nested_symbols() {
    let src = "{\"a\": {\"x\": 1}, \"b\": [1, 2]}";
    let rope = Rope::from_str(src);
    let tree = parse(Lang::Json, &rope, None).unwrap();
    let at = src.find("2]").unwrap();
    let sib = symbol_siblings(Lang::Json, &tree, &rope, at);
    let names: Vec<Vec<&str>> = sib
        .iter()
        .map(|l| l.iter().map(|s| s.name.as_str()).collect())
        .collect();
    assert_eq!(names, [vec!["a", "b"], vec!["0", "1"]]);
}
