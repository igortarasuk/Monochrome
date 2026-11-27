use super::*;
use crate::theme;

const README: &str = include_str!("../../../../../../../tests/fixtures/md/README.md");

fn kinds(doc: &MdDoc) -> Vec<&'static str> {
    doc.blocks.iter().map(Block::kind).collect()
}

fn text(runs: &Inline) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

#[test]
fn the_captured_readme_has_its_heading_paragraphs_and_code() {
    let doc = parse(README);
    assert!(!doc.truncated);
    let k = kinds(&doc);
    assert_eq!(k.first(), Some(&"heading"));
    assert!(k.contains(&"paragraph"), "{k:?}");
    assert!(k.contains(&"code"), "{k:?}");
    let Block::Heading(1, title) = &doc.blocks[0] else {
        panic!("{:?}", doc.blocks[0]);
    };
    assert_eq!(text(title), "Monochrome");
    let code = doc.blocks.iter().find_map(|b| match b {
        Block::Code { lang, lines } => Some((lang, lines)),
        _ => None,
    });
    let (lang, lines) = code.unwrap();
    assert_eq!(*lang, None);
    assert_eq!(
        lines[0],
        vec![("scripts/check.sh quick".to_owned(), highlight::TEXT)]
    );
    let Block::Para(p) = &doc.blocks[1] else {
        panic!()
    };
    assert!(text(p).starts_with("A workbench for a software engineer who works"));
    assert!(!text(p).contains('\n'));
}

#[test]
fn every_block_kind_is_found() {
    let src = "\
# One
## Two

Plain *it* **bold** `code` ~~gone~~ [link](https://example.com).

- a
  - nested
- b

3. three
4. four

> quoted

```rust
fn main() {}
```

---

| Name | Age |
|:-----|----:|
| ann  | 3   |

- [x] done
";
    let doc = parse(src);
    assert_eq!(
        kinds(&doc),
        [
            "heading",
            "heading",
            "paragraph",
            "bullets",
            "numbered",
            "quote",
            "code",
            "rule",
            "table",
            "bullets"
        ]
    );
    let Block::Para(p) = &doc.blocks[2] else {
        panic!()
    };
    let styled = |t: &str| p.iter().find(|r| r.text == t).cloned().unwrap();
    assert!(styled("it").emph);
    assert!(styled("bold").strong);
    assert!(styled("code").code);
    assert!(styled("gone").strike);
    assert_eq!(styled("link").link.as_deref(), Some("https://example.com"));
    let Block::List { start: None, items } = &doc.blocks[3] else {
        panic!()
    };
    assert_eq!(items.len(), 2);
    let inner: Vec<_> = items[0].blocks.iter().map(Block::kind).collect();
    assert_eq!(inner, ["paragraph", "bullets"]);
    let Block::List { start, items } = &doc.blocks[4] else {
        panic!()
    };
    assert_eq!((*start, items.len()), (Some(3), 2));
    let Block::Code { lang, lines } = &doc.blocks[6] else {
        panic!()
    };
    assert_eq!(lang.as_deref(), Some("rust"));
    assert!(
        lines[0].contains(&("fn".to_owned(), theme::SYN_KEYWORD)),
        "{lines:?}"
    );
    let Block::Table { align, head, rows } = &doc.blocks[8] else {
        panic!()
    };
    assert_eq!(*align, [Align::Left, Align::Right]);
    assert_eq!(head.iter().map(text).collect::<Vec<_>>(), ["Name", "Age"]);
    assert_eq!(rows.len(), 1);
    assert_eq!(text(&rows[0][1]), "3");
    let Block::List { items, .. } = &doc.blocks[9] else {
        panic!()
    };
    assert_eq!(items[0].task, Some(true));
}

#[test]
fn an_image_is_its_alt_text_linked_to_its_path() {
    let doc = parse("![the logo](docs/logo.png) and ![](x.png)");
    let Block::Para(p) = &doc.blocks[0] else {
        panic!()
    };
    assert_eq!(p[0].text, "the logo");
    assert_eq!(p[0].link.as_deref(), Some("docs/logo.png"));
    let last = p.last().unwrap();
    assert_eq!(
        (last.text.as_str(), last.link.as_deref()),
        ("x.png", Some("x.png"))
    );
}

#[test]
fn front_matter_and_html_blocks() {
    let doc = parse("---\ntitle: x\n---\n\n<div>\nraw\n</div>\n");
    assert_eq!(kinds(&doc), ["code"], "metadata dropped, HTML shown raw");
    let Block::Code { lines, .. } = &doc.blocks[0] else {
        panic!()
    };
    assert_eq!(lines[0][0].0, "<div>");
}

#[test]
fn blocks_past_the_cap_are_cut_and_said() {
    let src = "p\n\n".repeat(MAX_BLOCKS + 5);
    let doc = parse(&src);
    assert_eq!(doc.blocks.len(), MAX_BLOCKS);
    assert!(doc.truncated);
    let small = parse("a\n\nb\n");
    assert!(!small.truncated);
    assert_eq!(small.blocks.len(), 2);
}

#[test]
fn fence_words_name_grammars_by_name_or_extension() {
    assert_eq!(fence_lang("rust"), Some(Lang::Rust));
    assert_eq!(fence_lang("RS"), Some(Lang::Rust));
    assert_eq!(fence_lang("bash"), Some(Lang::Shell));
    assert_eq!(fence_lang("yml"), Some(Lang::Yaml));
    assert_eq!(fence_lang("dockerfile"), Some(Lang::Dockerfile));
    assert_eq!(fence_lang("text"), None);
    assert_eq!(fence_word("rust,ignore"), Some("rust".into()));
    assert_eq!(fence_word("Python {.x}"), Some("python".into()));
    assert_eq!(fence_word("  "), None);
    let Block::Code { lines, .. } = code_block(None, "\tx\n", 10) else {
        panic!()
    };
    assert_eq!(lines, [vec![("    x".to_owned(), highlight::TEXT)]]);
}

#[test]
fn links_route_to_the_web_a_file_or_nowhere() {
    let from = "docs/guide/intro.md";
    assert_eq!(
        route(from, "https://example.com/a"),
        LinkTo::Web("https://example.com/a".into())
    );
    assert_eq!(
        route(from, "HTTP://example.com"),
        LinkTo::Web("HTTP://example.com".into())
    );
    assert_eq!(
        route(from, "setup.md"),
        LinkTo::File("docs/guide/setup.md".into())
    );
    assert_eq!(
        route(from, "./a/../b.md#part"),
        LinkTo::File("docs/guide/b.md".into())
    );
    assert_eq!(
        route(from, "../../README.md"),
        LinkTo::File("README.md".into())
    );
    assert_eq!(
        route(from, "/crates/x.rs?plain=1"),
        LinkTo::File("crates/x.rs".into())
    );
    assert_eq!(
        route("README.md", "my%20file.md"),
        LinkTo::File("my file.md".into())
    );
    assert_eq!(
        route("README.md", "bad%zz.md"),
        LinkTo::File("bad%zz.md".into())
    );
    for (url, why) in [
        ("#usage", "within the document"),
        ("mailto:ann@example.com", "not a web address"),
        ("../../../etc/passwd", "leaves the repository"),
        ("../../..", "leaves the repository"),
        ("/", "the repository itself"),
    ] {
        match route(from, url) {
            LinkTo::Nowhere(n) => assert!(n.contains(why), "{url}: {n}"),
            other => panic!("{url}: {other:?}"),
        }
    }
    assert_eq!(
        route(from, ".."),
        LinkTo::File("docs".into()),
        "a folder, checked later"
    );
    assert!(has_scheme("ftp://x") && !has_scheme("c:") && !has_scheme("a.md"));
}

#[test]
fn runs_merge_only_when_styled_alike() {
    let a = Run {
        text: "a".into(),
        ..Run::default()
    };
    let mut b = a.clone();
    assert!(a.same_style(&b));
    b.strong = true;
    assert!(!a.same_style(&b));
    let doc = parse("one\ntwo `x` `y`");
    let Block::Para(p) = &doc.blocks[0] else {
        panic!()
    };
    assert_eq!(p.len(), 4);
    assert_eq!(p[0].text, "one two ");
    assert_eq!((p[1].text.as_str(), p[3].text.as_str()), ("x", "y"));
}

#[test]
fn inline_html_is_dropped_and_br_breaks_the_line() {
    let doc = parse("a <kbd>Ctrl</kbd> b<br>c<br/>d<br />e <!-- note -->f\n");
    let Block::Para(p) = &doc.blocks[0] else {
        panic!()
    };
    assert_eq!(text(p), "a Ctrl b\nc\nd\ne f");
    let doc = parse("one  \ntwo\\\nthree \\*not em\\* \\<tag>\n");
    let Block::Para(p) = &doc.blocks[0] else {
        panic!()
    };
    assert_eq!(text(p), "one\ntwo\nthree *not em* <tag>");
    assert!(p.iter().all(|r| !r.emph));
}

fn depth(blocks: &[Block]) -> usize {
    blocks
        .iter()
        .map(|b| match b {
            Block::Quote(v) => 1 + depth(v),
            Block::List { items, .. } => {
                1 + items.iter().map(|i| depth(&i.blocks)).max().unwrap_or(0)
            }
            _ => 0,
        })
        .max()
        .unwrap_or(0)
}

#[test]
fn nesting_stops_at_the_depth_cap_and_keeps_the_text() {
    let src = format!("{} deep\n", ">".repeat(50_000));
    let doc = parse(&src);
    assert!(depth(&doc.blocks) <= MAX_DEPTH, "{}", depth(&doc.blocks));
    let mut inner = &doc.blocks;
    while let [Block::Quote(v)] = inner.as_slice() {
        inner = v;
    }
    let [Block::Para(p)] = inner.as_slice() else {
        panic!("{inner:?}")
    };
    assert_eq!(text(p), "deep");
    let mut list = String::new();
    for i in 0..40 {
        list.push_str(&"  ".repeat(i));
        list.push_str("- l");
        list.push_str(&i.to_string());
        list.push('\n');
    }
    let doc = parse(&list);
    assert!(depth(&doc.blocks) <= MAX_DEPTH);
    assert!(format!("{doc:?}").contains("l39"));
}

#[test]
fn one_budget_counts_items_rows_and_code_lines() {
    let items = "- i\n".repeat(MAX_BLOCKS + 10);
    let doc = parse(&items);
    assert!(doc.truncated);
    let [Block::List { items, .. }] = doc.blocks.as_slice() else {
        panic!()
    };
    assert!(items.len() < MAX_BLOCKS, "{}", items.len());
    let code = format!("intro\n\n```\n{}```\n", "x\n".repeat(MAX_BLOCKS * 2));
    let doc = parse(&code);
    assert!(doc.truncated);
    let Block::Code { lines, .. } = &doc.blocks[1] else {
        panic!()
    };
    assert_eq!(lines.len(), MAX_BLOCKS - 1);
    let rows = format!("| a |\n|---|\n{}", "| r |\n".repeat(MAX_BLOCKS + 1));
    let doc = parse(&rows);
    assert!(doc.truncated);
    let Block::Table { rows, .. } = &doc.blocks[0] else {
        panic!()
    };
    assert!(rows.len() <= MAX_BLOCKS);
    assert!(!parse("- a\n- b\n\n```\nx\n```\n").truncated);
}

#[test]
fn a_braced_fence_word_names_its_language() {
    assert_eq!(fence_word("{.python}"), Some("python".into()));
    assert_eq!(fence_word("{.rust .numberLines}"), Some("rust".into()));
    let doc = parse("```{.rust}\nfn a() {}\n```\n");
    let Block::Code { lines, .. } = &doc.blocks[0] else {
        panic!()
    };
    assert!(lines[0].contains(&("fn".to_owned(), theme::SYN_KEYWORD)));
}

#[test]
fn chat_text_keeps_its_line_ends() {
    let runs = |d: MdDoc| match &d.blocks[0] {
        Block::Para(r) => r.iter().map(|r| r.text.clone()).collect::<String>(),
        other => panic!("{other:?}"),
    };
    assert_eq!(runs(parse_chat("a\nb")), "a\nb");
    assert_eq!(runs(parse("a\nb")), "a b");
}
