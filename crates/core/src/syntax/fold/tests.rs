use super::*;
use FoldKind::*;

fn r(start_line: usize, end_line: usize, kind: FoldKind) -> FoldRange {
    FoldRange {
        start_line,
        end_line,
        kind,
    }
}

fn spans(lang: Option<Lang>, src: &str) -> Vec<(usize, usize, FoldKind)> {
    fold_ranges(lang, src)
        .into_iter()
        .map(|f| (f.start_line, f.end_line, f.kind))
        .collect()
}

#[test]
fn every_language_in_the_grammar_table_folds_a_small_source() {
    use Lang::*;
    type Case = (Lang, &'static str, &'static [(usize, usize, FoldKind)]);
    let table: &[Case] = &[
        (
            Rust,
            "use a::{\n    b,\n};\nuse c;\nfn f() {\n    let v = [\n        1,\n    ];\n}\nstruct S {\n    a: u8,\n}\n",
            &[
                (0, 3, Imports),
                (4, 8, Function),
                (5, 7, Array),
                (9, 11, Class),
            ],
        ),
        (
            TypeScript,
            "import {\n  a,\n} from 'x';\nfunction f() {\n  const o = {\n    a: 1,\n  };\n}\nclass C {\n  m() {\n  }\n}\n",
            &[
                (0, 2, Imports),
                (3, 7, Function),
                (4, 6, Object),
                (8, 11, Class),
                (9, 10, Function),
            ],
        ),
        (
            Tsx,
            "function f() {\n  return (\n    <div>\n    </div>\n  );\n}\n",
            &[(0, 5, Function), (2, 3, Block)],
        ),
        (
            Go,
            "package p\nimport (\n\t\"a\"\n)\nfunc f() {\n\tx := []int{\n\t\t1,\n\t}\n}\n",
            &[(1, 3, Imports), (4, 8, Function), (5, 7, Object)],
        ),
        (
            Python,
            "import a\nimport b\ndef f():\n    x = {\n        'a': 1,\n    }\n\nclass C:\n    def m(self):\n        pass\n",
            &[
                (0, 1, Imports),
                (2, 5, Function),
                (3, 5, Object),
                (7, 9, Class),
                (8, 9, Function),
            ],
        ),
        (
            Shell,
            "f() {\n  echo a\n}\nif x; then\n  y\nfi\n",
            &[(0, 2, Function), (3, 5, Block)],
        ),
        (
            Yaml,
            "a:\n  b: 1\n  c:\n    - 1\n    - 2\nd: 3\n",
            &[(0, 4, Object), (2, 4, Object)],
        ),
        (
            Toml,
            "[a]\nb = 1\nc = [\n  1,\n]\n[d]\ne = 2\n",
            &[(0, 4, Block), (2, 4, Array), (5, 6, Block)],
        ),
        (
            Json,
            "{\n  \"a\": [\n    1\n  ],\n  \"b\": {\n    \"c\": 1\n  }\n}\n",
            &[(0, 7, Object), (1, 3, Array), (4, 6, Object)],
        ),
        (
            Markdown,
            "# A\ntext\n## B\nmore\n# C\nx\n",
            &[(0, 3, Block), (2, 3, Block), (4, 5, Block)],
        ),
        (
            Hcl,
            "resource \"a\" \"b\" {\n  x = [\n    1,\n  ]\n}\n",
            &[(0, 4, Block), (1, 3, Array)],
        ),
        (Jinja, "{% if a %}\n  x\n{% endif %}\n", &[(0, 1, Indent)]),
        (
            Sql,
            "SELECT a\nFROM t\nWHERE x IN (\n  1,\n  2\n);\n",
            &[(0, 5, Block), (2, 5, Array)],
        ),
        (
            Dockerfile,
            "FROM a\nRUN a \\\n  b \\\n  c\n",
            &[(1, 3, Block)],
        ),
    ];
    let mut seen = Vec::new();
    for (lang, src, want) in table {
        let got = spans(Some(*lang), src);
        for w in *want {
            assert!(got.contains(w), "{lang:?}: {w:?} missing from {got:?}");
        }
        seen.push(*lang);
    }
    assert_eq!(seen, Lang::ALL, "one case per language, in registry order");
}

#[test]
fn ranges_are_sorted_by_start_then_longest_first_and_unique() {
    let src = "fn f() { match x {\n    1 => {}\n} }\nfn g() {\n}\n";
    let got = fold_ranges(Some(Lang::Rust), src);
    assert_eq!(got, vec![r(0, 2, Function), r(3, 4, Function)]);
    let nested = fold_ranges(
        Some(Lang::Json),
        "{\n \"a\": {\n  \"b\": [\n   1\n  ]\n }\n}\n",
    );
    let keys: Vec<(usize, usize)> = nested.iter().map(|f| (f.start_line, f.end_line)).collect();
    assert_eq!(keys, vec![(0, 6), (1, 5), (2, 4)], "nested ranges are kept");
}

#[test]
fn a_range_spans_more_than_one_line_and_ends_with_its_node() {
    assert!(fold_ranges(Some(Lang::Rust), "fn f() { x; }\nstruct S { a: u8 }\n").is_empty());
    assert_eq!(
        spans(Some(Lang::Markdown), "# A\ntext\n"),
        vec![(0, 1, Block)],
        "a section ends at its last line, not at the next one"
    );
    let rs = spans(Some(Lang::Rust), "fn f() {\n    x;\n}\n\n\nfn g() {}\n");
    assert_eq!(rs, vec![(0, 2, Function)]);
}

#[test]
fn imports_fold_as_one_run_until_a_gap_or_other_code() {
    let src = "use a;\nuse b;\nuse c;\n\nuse d;\nuse e;\nfn f() {}\nuse g;\n";
    assert_eq!(
        spans(Some(Lang::Rust), src),
        vec![(0, 2, Imports), (4, 5, Imports)],
        "a blank line splits a run; a single one-line import does not fold"
    );
    let ts = "import a from 'a';\nimport b from 'b';\nconst x = 1;\n";
    assert_eq!(spans(Some(Lang::TypeScript), ts), vec![(0, 1, Imports)]);
}

#[test]
fn without_a_grammar_lines_fold_by_indentation() {
    let src = "a\n  b\n    c\n\n  d\ne\n\tf\n  \ng\n";
    assert_eq!(
        spans(None, src),
        vec![(0, 4, Indent), (1, 2, Indent), (5, 6, Indent)],
        "blank lines neither close nor end a range; a tab is deeper"
    );
    assert!(spans(None, "a\nb\n\n").is_empty());
    assert!(spans(None, "").is_empty());
    assert_eq!(spans(None, "x:\n  y\n  z"), vec![(0, 2, Indent)]);
    assert_eq!(spans(None, "a\r\n  b\r\n"), vec![(0, 1, Indent)], "CRLF");
}

#[test]
fn hidden_counts_the_lines_under_the_header() {
    assert_eq!(r(3, 7, Block).hidden(), 4);
}

#[test]
fn a_language_whose_tree_is_missing_folds_by_indentation() {
    let rope = Rope::from_str("a\n  b\n");
    assert_eq!(
        ranges_of(Some(Lang::Rust), None, &rope),
        vec![r(0, 1, Indent)]
    );
    assert!(by_tree(Lang::Rust) && !by_tree(Lang::Jinja));
    assert_eq!(kind_of(Lang::Rust, "identifier"), None);
}

#[test]
fn kind_ids_resolve_each_table_once_per_grammar() {
    let language: tree_sitter::Language = tree_sitter_rust::LANGUAGE.into();
    let ids = kind_ids(Lang::Rust, &language);
    let id = language.id_for_node_kind("function_item", true);
    assert_eq!(ids[usize::from(id)], Some(Function));
    let ident = language.id_for_node_kind("identifier", true);
    assert_eq!(ids[usize::from(ident)], None);
    let docker: tree_sitter::Language = tree_sitter_dockerfile_updated::language();
    let run = docker.id_for_node_kind("run_instruction", true);
    assert_eq!(
        kind_ids(Lang::Dockerfile, &docker)[usize::from(run)],
        Some(Block)
    );
    let dup = vec![r(0, 3, Block), r(0, 5, Function), r(1, 2, Array)];
    assert_eq!(
        finish(dup),
        vec![r(0, 5, Function), r(1, 2, Array)],
        "one per start"
    );
}
