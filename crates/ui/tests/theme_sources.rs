#[cfg(test)]
mod tests {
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

    const GREYS: [&str; 18] = [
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
    const SEMANTIC: [&str; 17] = [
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
    ];

    const TABLES: [&str; 2] = ["CHROME", "SYNTAX"];

    fn colour_consts(source: &str) -> Vec<String> {
        source
            .lines()
            .filter_map(|l| l.trim().strip_prefix("pub(crate) const "))
            .filter(|l| l.contains(": u32 =") || l.contains(": [u32;"))
            .filter_map(|l| l.split(':').next())
            .filter(|name| !TABLES.contains(name))
            .map(str::to_owned)
            .collect()
    }

    fn typed_consts(source: &str, ty: &str) -> Vec<String> {
        let tail = format!(": {ty} =");
        source
            .lines()
            .filter_map(|l| l.trim().strip_prefix("pub(crate) const "))
            .filter(|l| l.contains(&tail))
            .filter_map(|l| l.split(':').next())
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn the_theme_holds_four_window_palettes_and_two_code_sets() {
        let theme = sources()
            .into_iter()
            .find(|(p, _)| p == "theme.rs")
            .unwrap()
            .1;
        assert_eq!(
            typed_consts(&theme, "Chrome"),
            ["STONE", "BLACK", "GRAPHITE", "SOFT_BLACK"]
        );
        assert_eq!(typed_consts(&theme, "Code"), ["VIVID", "MUTED"]);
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
