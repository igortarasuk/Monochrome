#[cfg(test)]
mod tests {
    fn hex_literals(source: &str) -> Vec<u32> {
        let bytes = source.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i + 1 < bytes.len() {
            if bytes[i] == b'0' && bytes[i + 1] == b'x' {
                let digits: String = source[i + 2..]
                    .chars()
                    .take_while(|c| c.is_ascii_hexdigit() || *c == '_')
                    .filter(|c| *c != '_')
                    .collect();
                if digits.len() == 6 || digits.len() == 8 {
                    out.push(u32::from_str_radix(&digits, 16).unwrap());
                }
                i += 2;
            } else {
                i += 1;
            }
        }
        out
    }

    fn sources() -> Vec<(String, String)> {
        fn walk(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<(String, String)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, root, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let rel = path.strip_prefix(root).unwrap().display().to_string();
                    out.push((rel, std::fs::read_to_string(&path).unwrap()));
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut out = Vec::new();
        walk(&root, &root, &mut out);
        out
    }

    #[test]
    fn colours_are_defined_only_here() {
        let files = sources();
        assert!(
            files.iter().any(|(p, _)| p == "app.rs"),
            "walked {} files",
            files.len()
        );
        let banned = [
            "Color::from_rgb",
            "Color::new",
            "Color::from_linear",
            "color!(",
        ];
        for (path, source) in files.iter().filter(|(p, _)| p != "theme.rs") {
            for pattern in banned {
                assert!(
                    !source.contains(pattern),
                    "{path} builds a colour with {pattern}"
                );
            }
            if path == "views/session/grid/tests.rs" || path == "views/calendar/tests.rs" {
                continue;
            }
            let hex = hex_literals(source);
            assert!(hex.is_empty(), "{path} has colour literals {hex:x?}");
        }
    }

    const GREYS: [&str; 19] = [
        "BG",
        "BG_SELECTED",
        "BG_SELECTED_BLACK",
        "ACCENT_TEXT",
        "ACCENT_TEXT_BLACK",
        "SURFACE",
        "BG_BLACK",
        "SURFACE_BLACK",
        "BORDER",
        "BORDER_STRONG",
        "BORDER_BLACK",
        "BORDER_STRONG_BLACK",
        "TEXT",
        "TEXT_STRONG",
        "TEXT_MUTED",
        "TEXT_FAINT",
        "SURFACE_HI",
        "SURFACE_HI_BLACK",
        "DIFF_HEADER_BG",
    ];
    const SYNTAX: [&str; 10] = [
        "SYN_KEYWORD",
        "SYN_STRING",
        "SYN_NUMBER",
        "SYN_TYPE",
        "SYN_FUNCTION",
        "SYN_PROPERTY",
        "SYN_COMMENT",
        "SYN_PUNCT",
        "SYN_TAG",
        "SYN_ATTRIBUTE",
    ];
    const SEMANTIC: [&str; 18] = [
        "ACCENT",
        "ADDED",
        "REMOVED",
        "MODIFIED",
        "UNTRACKED",
        "TAG",
        "LANES",
        "EPICS",
        "ERROR",
        "INFO",
        "WAITING",
        "WARNING",
        "QUESTION",
        "COMMIT",
        "WORKING",
        "DONE",
        "FAILED",
        "IDLE",
    ];

    fn colour_consts(source: &str) -> Vec<String> {
        source
            .lines()
            .filter_map(|l| l.trim().strip_prefix("pub const "))
            .filter(|l| l.contains(": u32 =") || l.contains(": [u32;"))
            .filter_map(|l| l.split(':').next())
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn the_theme_holds_exactly_the_greys_and_the_two_palettes() {
        let theme = sources()
            .into_iter()
            .find(|(p, _)| p == "theme.rs")
            .unwrap()
            .1;
        let mut got = colour_consts(&theme);
        let mut want: Vec<String> = GREYS
            .iter()
            .chain(&SEMANTIC)
            .chain(&SYNTAX)
            .map(|s| (*s).to_owned())
            .collect();
        got.sort();
        want.sort();
        assert_eq!(got, want);
    }

    #[test]
    fn views_name_only_theme_tokens() {
        let allowed: Vec<&str> = GREYS
            .iter()
            .chain(&SEMANTIC)
            .chain(&SYNTAX)
            .copied()
            .chain([
                "MAX_PAD",
                "DOC_PAD",
                "DOC_CODE_PAD",
                "UI_FONT",
                "MONO_FONT",
                "FONTS",
                "DIFF_TINT",
                "DIFF_WORD_TINT",
                "DISABLED",
                "CURSOR_ALPHA",
                "ENDED_ALPHA",
                "PLATE_FILL_ALPHA",
                "PLATE_RING_ALPHA",
                "DIM_ALPHA",
                "CONFLICT_TINT",
                "SELECTION_TINT",
                "LANE_DIM",
                "PROJECT_COLOURS",
                "EPICS",
            ])
            .collect();
        for (path, source) in sources().iter().filter(|(p, _)| p != "theme.rs") {
            for (ix, _) in source.match_indices("theme::") {
                let name: String = source[ix + 7..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                let constant = name.chars().all(|c| !c.is_ascii_lowercase());
                if constant && !name.is_empty() {
                    assert!(allowed.contains(&name.as_str()), "{path}: theme::{name}");
                }
            }
        }
    }
}
