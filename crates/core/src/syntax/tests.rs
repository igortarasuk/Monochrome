use super::*;

fn class(name: &str) -> usize {
    CLASSES.iter().position(|c| *c == name).unwrap()
}

#[test]
fn highlights_rust_keywords_and_comments() {
    let src = "// note\nfn main() {\n    let x = \"řäďóķ\";\n}\n";
    let lines = highlight(Lang::Rust, src);
    assert_eq!(
        lines[0],
        vec![Span {
            range: 0..7,
            class: class("comment")
        }]
    );
    assert!(lines[1].contains(&Span {
        range: 0..2,
        class: class("keyword")
    }));
    let string = lines[2]
        .iter()
        .find(|s| s.class == class("string"))
        .unwrap();
    assert_eq!(
        &src.lines().nth(2).unwrap()[string.range.clone()],
        "\"řäďóķ\""
    );
    assert_eq!(lines.len(), 5, "one entry per line, the last one empty");
}

#[test]
fn language_detection_follows_name_then_extension_then_shebang() {
    use Lang::*;
    let table: &[(&str, Option<&str>, Option<Lang>)] = &[
        ("a.rs", None, Some(Rust)),
        ("A.RS", None, Some(Rust)),
        ("src/a.ts", None, Some(TypeScript)),
        ("a.tsx", None, Some(Tsx)),
        ("main.go", None, Some(Go)),
        ("a.py", None, Some(Python)),
        ("a.pyi", None, Some(Python)),
        ("run.sh", None, Some(Shell)),
        ("run.bash", None, Some(Shell)),
        ("a.yml", None, Some(Yaml)),
        ("a.yaml", None, Some(Yaml)),
        ("Cargo.toml", None, Some(Toml)),
        ("a.json", None, Some(Json)),
        ("README.md", None, Some(Markdown)),
        ("main.tf", None, Some(Hcl)),
        ("vars.tfvars", None, Some(Hcl)),
        ("a.hcl", None, Some(Hcl)),
        ("site.yml.j2", None, Some(Jinja)),
        ("a.jinja2", None, Some(Jinja)),
        ("q.sql", None, Some(Sql)),
        ("Dockerfile", None, Some(Dockerfile)),
        ("deploy/Dockerfile.prod", None, Some(Dockerfile)),
        ("dockerfile", None, Some(Dockerfile)),
        ("Containerfile", None, Some(Dockerfile)),
        ("app.dockerfile", None, Some(Dockerfile)),
        ("Makefile", None, None),
        ("notes.txt", None, None),
        ("noext", None, None),
        ("noext", Some("plain text"), None),
        ("tool", Some("#!/usr/bin/env bash"), Some(Shell)),
        ("tool", Some("#!/bin/sh"), Some(Shell)),
        ("tool", Some("#!/bin/bash -e"), Some(Shell)),
        ("tool", Some("#!/usr/bin/env -S python3 -u"), Some(Python)),
        ("tool", Some("#!/usr/bin/python3.11"), Some(Python)),
        ("tool", Some("#!/usr/bin/env python"), Some(Python)),
        ("tool", Some("#!/usr/bin/env FOO=1 zsh"), Some(Shell)),
        ("tool", Some("#!/usr/bin/env node"), None),
        ("tool", Some("#!/usr/bin/env"), None),
        ("tool", Some("#!"), None),
        ("a.txt", Some("#!/bin/sh"), None),
        ("a.rs", Some("#!/bin/sh"), Some(Rust)),
        ("", None, None),
    ];
    for (path, first, want) in table {
        assert_eq!(detect(path, *first), *want, "{path} {first:?}");
    }
}

fn first_of(lang: Lang, source: &str, class_name: &str) -> Option<String> {
    let lines = highlight(lang, source);
    let want = class(class_name);
    for (text, spans) in source.split('\n').zip(&lines) {
        if let Some(s) = spans.iter().find(|s| s.class == want) {
            return Some(text[s.range.clone()].to_owned());
        }
    }
    None
}

#[test]
fn every_language_compiles_its_query() {
    for lang in Lang::ALL {
        assert!(grammar(lang).is_some(), "{lang:?}");
    }
}

#[test]
fn every_language_highlights_a_small_sample() {
    use Lang::*;
    let samples: &[(Lang, &str, &str, &str)] = &[
        (Rust, "// note\nfn main() {}\n", "keyword", "fn"),
        (
            TypeScript,
            "interface A { x: number }\n",
            "keyword",
            "interface",
        ),
        (Tsx, "enum E { A }\n", "keyword", "enum"),
        (Go, "package main\n\nfunc main() {}\n", "keyword", "package"),
        (Python, "def f():\n    return 1\n", "keyword", "def"),
        (Shell, "if true; then echo hi; fi\n", "keyword", "if"),
        (Yaml, "name: \"acme\"\n", "string", "\"acme\""),
        (Toml, "[package]\nname = \"acme\"\n", "string", "\"acme\""),
        (Json, "[\"example.com\"]\n", "string", "\"example.com\""),
        (
            Markdown,
            "# Title\n\n```sh\nls\n```\n",
            "text.title",
            "Title",
        ),
        (
            Hcl,
            "resource \"aws_vpc\" \"main\" {\n  cidr = \"10.0.0.0/16\"\n}\n",
            "keyword",
            "resource",
        ),
        (
            Jinja,
            "{# note #}\n{% if x %}y{% endif %}\n",
            "keyword",
            "if",
        ),
        (
            Sql,
            "SELECT id FROM users WHERE name = 'acme';\n",
            "keyword",
            "SELECT",
        ),
        (
            Dockerfile,
            "FROM alpine:3.20\nRUN echo hi\n",
            "keyword",
            "FROM",
        ),
    ];
    for (lang, source, class_name, text) in samples {
        assert_eq!(
            first_of(*lang, source, class_name).as_deref(),
            Some(*text),
            "{lang:?}"
        );
    }
}

#[test]
fn every_language_highlights_a_comment_where_it_has_comments() {
    use Lang::*;
    let samples: &[(Lang, &str)] = &[
        (Rust, "// note\n"),
        (Go, "// note\n"),
        (Python, "# note\n"),
        (Shell, "# note\n"),
        (Yaml, "# note\n"),
        (Toml, "# note\n"),
        (Hcl, "# note\n"),
        (Jinja, "{# note #}\n"),
        (Sql, "-- note\nSELECT 1;\n"),
        (Dockerfile, "# note\nFROM alpine\n"),
    ];
    for (lang, source) in samples {
        assert!(first_of(*lang, source, "comment").is_some(), "{lang:?}");
    }
}

#[test]
fn each_comment_token_is_a_comment_to_its_own_grammar() {
    let mut names = std::collections::HashSet::new();
    for lang in Lang::ALL {
        assert!(names.insert(lang.name()), "{lang:?} has a name of its own");
        let source = match lang.comment() {
            Comment::Line(t) => format!("{t} note\n"),
            Comment::Block(open, close) => format!("{open} note {close}\n"),
            Comment::None => {
                assert_eq!(lang, Lang::Json, "only JSON has no comments");
                continue;
            }
        };
        let source = match lang {
            Lang::Sql => format!("{source}SELECT 1;\n"),
            Lang::Dockerfile => format!("{source}FROM alpine\n"),
            _ => source,
        };
        let tree = parse(lang, &Rope::from_str(&source), None).unwrap();
        let mut node = tree.root_node().descendant_for_byte_range(1, 2);
        let want = if lang == Lang::Markdown {
            "html_block"
        } else {
            "comment"
        };
        let mut kinds = Vec::new();
        while let Some(n) = node {
            kinds.push(n.kind());
            node = n.parent();
        }
        assert!(
            kinds.iter().any(|k| k.contains(want)),
            "{lang:?}: {kinds:?}"
        );
    }
}

#[test]
fn strings_are_highlighted_in_the_languages_that_have_them() {
    use Lang::*;
    let samples: &[(Lang, &str)] = &[
        (Go, "var s = \"acme\"\n"),
        (Python, "s = 'acme'\n"),
        (Shell, "echo \"acme\"\n"),
        (Hcl, "a = \"acme\"\n"),
        (Sql, "SELECT 'acme';\n"),
        (Dockerfile, "FROM alpine\nLABEL a=\"acme\"\n"),
        (Jinja, "{{ \"acme\" }}\n"),
    ];
    for (lang, source) in samples {
        assert!(first_of(*lang, source, "string").is_some(), "{lang:?}");
    }
}

#[test]
fn spell_is_stripped_only_as_a_whole_capture() {
    let cases = [
        ("(comment) @comment @spell\n", "(comment) @comment\n"),
        ("(a) @x @spell", "(a) @x"),
        ("((a) @x @spell)", "((a) @x)"),
        ("(a) @x @spelling\n", "(a) @x @spelling\n"),
        ("(a) @x @spell_check\n", "(a) @x @spell_check\n"),
        ("(a) @spell @x @spell\n", "(a) @x\n"),
        ("no capture", "no capture"),
    ];
    for (from, want) in cases {
        assert_eq!(strip_spell(from), want, "{from:?}");
    }
}

#[test]
fn booleans_have_a_class_in_yaml_and_toml() {
    assert_eq!(
        first_of(Lang::Yaml, "a: true\n", "boolean").as_deref(),
        Some("true")
    );
    assert_eq!(
        first_of(Lang::Toml, "a = false\n", "boolean").as_deref(),
        Some("false")
    );
}

#[test]
fn capture_names_resolve_to_the_longest_matching_class() {
    let cases = [
        ("keyword", Some("keyword")),
        ("function.method", Some("function")),
        ("variable.builtin", Some("variable.builtin")),
        ("variable", None),
        ("text.title", Some("text.title")),
        ("punctuation.bracket", Some("punctuation")),
        ("spell", None),
        ("boolean", Some("boolean")),
    ];
    for (name, want) in cases {
        assert_eq!(class_of(name), want.map(class), "{name}");
    }
}

fn reference(lang: Lang, source: &str) -> Vec<Vec<Span>> {
    use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent, Highlighter};
    let (language, query) = sources(lang);
    let mut config =
        HighlightConfiguration::new(language, "x", &strip_spell(query), "", "").unwrap();
    config.configure(CLASSES);
    let mut h = Highlighter::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut ranges = Vec::new();
    for e in h
        .highlight(&config, source.as_bytes(), None, None, |_| None)
        .unwrap()
    {
        match e.unwrap() {
            HighlightEvent::Source { start, end } => {
                if let Some(c) = stack.last() {
                    ranges.push((start..end, *c));
                }
            }
            HighlightEvent::HighlightStart(c) => stack.push(c.0),
            HighlightEvent::HighlightEnd => {
                stack.pop();
            }
        }
    }
    let rope = Rope::from_str(source);
    let mut out = vec![Vec::new(); rope.len_lines()];
    for (r, class) in ranges {
        let mut pos = r.start;
        while pos < r.end {
            let line = rope.byte_to_line(pos);
            let ls = rope.line_to_byte(line);
            let le = rope.line_to_byte(line + 1);
            let ce = if source.as_bytes().get(le.wrapping_sub(1)) == Some(&b'\n') {
                le - 1
            } else {
                le
            };
            let to = r.end.min(ce);
            if to > pos {
                out[line].push(Span {
                    range: pos - ls..to - ls,
                    class,
                });
            }
            pos = le.max(pos + 1);
        }
    }
    out.into_iter().map(merge).collect()
}

fn merge(spans: Vec<Span>) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    for s in spans {
        match out.last_mut() {
            Some(l) if l.range.end == s.range.start && l.class == s.class => {
                l.range.end = s.range.end;
            }
            _ => out.push(s),
        }
    }
    out
}

#[test]
fn spans_equal_tree_sitter_highlight_on_real_sources() {
    let samples: &[(Lang, &str)] = &[
        (Lang::Rust, include_str!("../events.rs")),
        (Lang::Rust, include_str!("mod.rs")),
        (Lang::Toml, include_str!("../../Cargo.toml")),
        (
            Lang::Python,
            "import os\n\nclass A(object):\n    \"\"\"doc\"\"\"\n    def f(self, x=1):\n        return os.path.join('a', f\"{x}\")  # note\n",
        ),
        (
            Lang::Go,
            "package main\n\nimport \"fmt\"\n\n// T is a type.\ntype T struct{ A int }\n\nfunc main() {\n\tfmt.Println(T{A: 1}, 0x1f, true, nil)\n}\n",
        ),
        (
            Lang::Shell,
            "#!/bin/sh\nset -eu\nfor f in \"$@\"; do\n  echo \"${f}\" | tr a b # x\ndone\n",
        ),
        (Lang::Yaml, "a: 1\nb:\n  - \"x\"\n  - y # c\n"),
    ];
    for (lang, source) in samples {
        let ours: Vec<Vec<Span>> = highlight(*lang, source).into_iter().map(merge).collect();
        let theirs = reference(*lang, source);
        for (ix, (a, b)) in ours.iter().zip(&theirs).enumerate() {
            assert_eq!(a, b, "{lang:?} line {ix}: {:?}", source.lines().nth(ix));
        }
        assert_eq!(ours.len(), theirs.len());
    }
}

#[test]
fn a_line_range_highlights_the_same_as_the_whole_file() {
    let source = include_str!("../events.rs");
    let rope = Rope::from_str(source);
    let tree = parse(Lang::Rust, &rope, None).unwrap();
    let all = highlight_lines(Lang::Rust, &tree, &rope, 0..rope.len_lines());
    for range in [0..5, 3..17, 20..21, 40..1000] {
        let part = highlight_lines(Lang::Rust, &tree, &rope, range.clone());
        let end = range.end.min(all.len());
        assert_eq!(part, all[range.start..end], "{range:?}");
    }
    assert!(highlight_lines(Lang::Rust, &tree, &rope, 5000..5010).is_empty());
}

#[test]
fn a_comment_that_starts_above_the_range_is_still_coloured() {
    let source = "/* one\ntwo\nthree */\nfn x() {}\n";
    let rope = Rope::from_str(source);
    let tree = parse(Lang::Rust, &rope, None).unwrap();
    let lines = highlight_lines(Lang::Rust, &tree, &rope, 1..2);
    assert_eq!(
        lines,
        vec![vec![Span {
            range: 0..3,
            class: class("comment")
        }]]
    );
}

pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub(crate) fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % (n.max(1) as u64)).unwrap()
    }
}

fn valid_edit(rope: &Rope, rng: &mut Rng) -> Option<(usize, usize, &'static str)> {
    const KEYWORDS: &[&str] = &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
        "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
        "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait",
        "true", "type", "unsafe", "use", "where", "while",
    ];
    let len = rope.len_chars();
    let at = rng.below(len);
    let word = crate::editor::layout::word_at(rope, at);
    let text = rope.slice(word.clone()).to_string();
    let ident = word.start < at
        && at < word.end
        && text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !KEYWORDS.contains(&text.as_str());
    let line_start = at == 0 || rope.char(at - 1) == '\n';
    match rng.below(5) {
        0 if ident => Some((at, at, "q")),
        1 if ident
            && word.len() > 3
            && !KEYWORDS.iter().any(|k| {
                let mut t = text.clone();
                t.remove(at - word.start);
                t == *k
            }) =>
        {
            Some((at, at + 1, ""))
        }
        2 if line_start => Some((at, at, "// note\n")),
        3 if line_start => Some((at, at, "\n")),
        4 if at > 0 && rope.char(at - 1) == ' ' => Some((at, at, " ")),
        _ => None,
    }
}

#[test]
fn incremental_parse_equals_a_full_parse_after_random_edits() {
    let mut rope = Rope::from_str(include_str!("../events.rs"));
    let mut tree = parse(Lang::Rust, &rope, None).unwrap();
    assert!(!tree.root_node().has_error());
    let mut rng = Rng(0x5eed_1234_abcd);
    let mut applied = 0;
    while applied < 300 {
        let Some((from, to, insert)) = valid_edit(&rope, &mut rng) else {
            continue;
        };
        let edit = crate::editor::document::input_edit(&rope, from, to, insert);
        rope.remove(from..to);
        rope.insert(from, insert);
        tree.edit(&edit);
        tree = parse(Lang::Rust, &rope, Some(&tree)).unwrap();
        let full = parse(Lang::Rust, &rope, None).unwrap();
        assert!(
            !full.root_node().has_error(),
            "edit {applied} broke the source"
        );
        assert_eq!(
            tree.root_node().to_sexp(),
            full.root_node().to_sexp(),
            "edit {applied}"
        );
        applied += 1;
    }
}

#[test]
fn a_language_without_text_parses_to_an_empty_tree() {
    let rope = Rope::new();
    let tree = parse(Lang::Json, &rope, None).unwrap();
    assert_eq!(tree.root_node().end_byte(), 0);
    assert_eq!(highlight(Lang::Json, ""), vec![Vec::<Span>::new()]);
}
