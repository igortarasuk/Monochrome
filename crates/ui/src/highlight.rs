use std::ops::Range;

use crate::theme;

use mono_core::syntax::CLASSES;
pub(crate) use mono_core::syntax::Span;

pub(crate) const TEXT: u32 = theme::TEXT;

pub(crate) fn name_color(name: &str) -> u32 {
    match name {
        "text.title" => return theme::SYN_TYPE,
        "text.literal" => return theme::SYN_STRING,
        "variable.member" => return theme::SYN_PROPERTY,
        _ => {}
    }
    match name.split('.').next() {
        Some("keyword") => theme::SYN_KEYWORD,
        Some("string") => theme::SYN_STRING,
        Some("number" | "constant" | "boolean") => theme::SYN_NUMBER,
        Some("type") => theme::SYN_TYPE,
        Some("function" | "method") => theme::SYN_FUNCTION,
        Some("property" | "field") => theme::SYN_PROPERTY,
        Some("comment") => theme::SYN_COMMENT,
        Some("punctuation" | "operator") => theme::SYN_PUNCT,
        Some("tag") => theme::SYN_TAG,
        Some("attribute") => theme::SYN_ATTRIBUTE,
        _ => TEXT,
    }
}

pub(crate) fn class_color(class: usize) -> u32 {
    CLASSES.get(class).copied().map_or(TEXT, name_color)
}

pub(crate) fn segments(len: usize, spans: &[Span]) -> Vec<(Range<usize>, u32)> {
    let mut out = Vec::with_capacity(spans.len() * 2 + 1);
    let mut pos = 0;
    for span in spans {
        if span.range.start > pos {
            out.push((pos..span.range.start, TEXT));
        }
        out.push((span.range.clone(), class_color(span.class)));
        pos = span.range.end;
    }
    if len > pos {
        out.push((pos..len, TEXT));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use mono_core::syntax::{Lang, highlight};

    fn class(name: &str) -> usize {
        CLASSES.iter().position(|c| *c == name).unwrap()
    }

    #[test]
    fn segments_cover_whole_line() {
        let text = "let x = 1;";
        let segs = segments(
            text.len(),
            &[
                Span {
                    range: 0..3,
                    class: 0,
                },
                Span {
                    range: 8..9,
                    class: 5,
                },
            ],
        );
        assert_eq!(
            segs,
            vec![
                (0..3, theme::SYN_KEYWORD),
                (3..8, TEXT),
                (8..9, theme::SYN_NUMBER),
                (9..10, TEXT)
            ]
        );
    }

    #[test]
    fn capture_names_map_to_the_syntax_palette() {
        let table = [
            ("keyword", theme::SYN_KEYWORD),
            ("keyword.control", theme::SYN_KEYWORD),
            ("string", theme::SYN_STRING),
            ("string.special", theme::SYN_STRING),
            ("number", theme::SYN_NUMBER),
            ("constant", theme::SYN_NUMBER),
            ("constant.builtin", theme::SYN_NUMBER),
            ("boolean", theme::SYN_NUMBER),
            ("type", theme::SYN_TYPE),
            ("type.builtin", theme::SYN_TYPE),
            ("function", theme::SYN_FUNCTION),
            ("function.method", theme::SYN_FUNCTION),
            ("method", theme::SYN_FUNCTION),
            ("property", theme::SYN_PROPERTY),
            ("field", theme::SYN_PROPERTY),
            ("variable.member", theme::SYN_PROPERTY),
            ("comment", theme::SYN_COMMENT),
            ("comment.doc", theme::SYN_COMMENT),
            ("punctuation", theme::SYN_PUNCT),
            ("punctuation.bracket", theme::SYN_PUNCT),
            ("operator", theme::SYN_PUNCT),
            ("tag", theme::SYN_TAG),
            ("attribute", theme::SYN_ATTRIBUTE),
            ("text.title", theme::SYN_TYPE),
            ("text.literal", theme::SYN_STRING),
            ("variable", TEXT),
            ("variable.builtin", TEXT),
            ("label", TEXT),
            ("", TEXT),
        ];
        for (name, want) in table {
            assert_eq!(name_color(name), want, "{name}");
        }
        for name in CLASSES {
            assert_eq!(class_color(class(name)), name_color(name), "{name}");
        }
        assert_eq!(class_color(999), TEXT);
    }

    #[test]
    fn yaml_keys_are_properties_and_values_strings_or_numbers() {
        let source = "name: \"acme\"\nport: 8080\nmode: fast\n";
        let lines = highlight(Lang::Yaml, source);
        let colour_of = |line: usize, word: &str| {
            let text = source.lines().nth(line).unwrap();
            let at = text.find(word).unwrap();
            segments(text.len(), &lines[line])
                .into_iter()
                .find(|(r, _)| r.contains(&at))
                .map(|(_, c)| c)
        };
        assert_eq!(colour_of(0, "name"), Some(theme::SYN_PROPERTY));
        assert_eq!(colour_of(0, "acme"), Some(theme::SYN_STRING));
        assert_eq!(colour_of(1, "port"), Some(theme::SYN_PROPERTY));
        assert_eq!(colour_of(1, "8080"), Some(theme::SYN_NUMBER));
        assert_eq!(colour_of(2, "fast"), Some(theme::SYN_STRING));
    }
}
