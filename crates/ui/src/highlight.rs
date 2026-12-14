use std::ops::Range;

use crate::theme::{self, Look};

use mono_core::syntax::CLASSES;
pub(crate) use mono_core::syntax::Span;

pub(crate) const TEXT: u32 = theme::TEXT;

pub(crate) fn name_color(l: Look, name: &str) -> u32 {
    let c = l.code();
    match name {
        "text.title" => return c.ty,
        "text.literal" => return c.string,
        "variable.member" => return c.property,
        _ => {}
    }
    match name.split('.').next() {
        Some("keyword") => c.keyword,
        Some("string") => c.string,
        Some("number" | "constant" | "boolean") => c.number,
        Some("type") => c.ty,
        Some("function" | "method") => c.function,
        Some("property" | "field") => c.property,
        Some("comment") => c.comment,
        Some("punctuation" | "operator") => c.punct,
        Some("tag") => c.tag,
        Some("attribute") => c.attribute,
        _ => l.ink(),
    }
}

pub(crate) fn class_color(l: Look, class: usize) -> u32 {
    CLASSES
        .get(class)
        .copied()
        .map_or(l.ink(), |name| name_color(l, name))
}

pub(crate) fn segments(l: Look, len: usize, spans: &[Span]) -> Vec<(Range<usize>, u32)> {
    let mut out = Vec::with_capacity(spans.len() * 2 + 1);
    let mut pos = 0;
    for span in spans {
        if span.range.start > pos {
            out.push((pos..span.range.start, l.ink()));
        }
        out.push((span.range.clone(), class_color(l, span.class)));
        pos = span.range.end;
    }
    if len > pos {
        out.push((pos..len, l.ink()));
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
            Look::DEFAULT,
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
                (0..3, Look::DEFAULT.code().keyword),
                (3..8, TEXT),
                (8..9, Look::DEFAULT.code().number),
                (9..10, TEXT)
            ]
        );
    }

    #[test]
    fn capture_names_map_to_the_syntax_palette() {
        let table = [
            ("keyword", Look::DEFAULT.code().keyword),
            ("keyword.control", Look::DEFAULT.code().keyword),
            ("string", Look::DEFAULT.code().string),
            ("string.special", Look::DEFAULT.code().string),
            ("number", Look::DEFAULT.code().number),
            ("constant", Look::DEFAULT.code().number),
            ("constant.builtin", Look::DEFAULT.code().number),
            ("boolean", Look::DEFAULT.code().number),
            ("type", Look::DEFAULT.code().ty),
            ("type.builtin", Look::DEFAULT.code().ty),
            ("function", Look::DEFAULT.code().function),
            ("function.method", Look::DEFAULT.code().function),
            ("method", Look::DEFAULT.code().function),
            ("property", Look::DEFAULT.code().property),
            ("field", Look::DEFAULT.code().property),
            ("variable.member", Look::DEFAULT.code().property),
            ("comment", Look::DEFAULT.code().comment),
            ("comment.doc", Look::DEFAULT.code().comment),
            ("punctuation", Look::DEFAULT.code().punct),
            ("punctuation.bracket", Look::DEFAULT.code().punct),
            ("operator", Look::DEFAULT.code().punct),
            ("tag", Look::DEFAULT.code().tag),
            ("attribute", Look::DEFAULT.code().attribute),
            ("text.title", Look::DEFAULT.code().ty),
            ("text.literal", Look::DEFAULT.code().string),
            ("variable", TEXT),
            ("variable.builtin", TEXT),
            ("label", TEXT),
            ("", TEXT),
        ];
        for (name, want) in table {
            assert_eq!(name_color(Look::DEFAULT, name), want, "{name}");
        }
        for name in CLASSES {
            assert_eq!(
                class_color(Look::DEFAULT, class(name)),
                name_color(Look::DEFAULT, name),
                "{name}"
            );
        }
        assert_eq!(class_color(Look::DEFAULT, 999), TEXT);
    }

    #[test]
    fn yaml_keys_are_properties_and_values_strings_or_numbers() {
        let source = "name: \"acme\"\nport: 8080\nmode: fast\n";
        let lines = highlight(Lang::Yaml, source);
        let colour_of = |line: usize, word: &str| {
            let text = source.lines().nth(line).unwrap();
            let at = text.find(word).unwrap();
            segments(Look::DEFAULT, text.len(), &lines[line])
                .into_iter()
                .find(|(r, _)| r.contains(&at))
                .map(|(_, c)| c)
        };
        assert_eq!(colour_of(0, "name"), Some(Look::DEFAULT.code().property));
        assert_eq!(colour_of(0, "acme"), Some(Look::DEFAULT.code().string));
        assert_eq!(colour_of(1, "port"), Some(Look::DEFAULT.code().property));
        assert_eq!(colour_of(1, "8080"), Some(Look::DEFAULT.code().number));
        assert_eq!(colour_of(2, "fast"), Some(Look::DEFAULT.code().string));
    }
}
