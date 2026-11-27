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

    fn bare_scrolls(source: &str) -> Vec<String> {
        let mut out = Vec::new();
        for line in source.lines() {
            let t = line.trim();
            if t.starts_with("#[cfg(test)]") {
                break;
            }
            if t.starts_with("//") || t.contains("fn scrollable(") {
                continue;
            }
            let hit = t
                .match_indices("scrollable(")
                .any(|(ix, _)| !t[..ix].ends_with('_') && !t[..ix].ends_with("::Scrollable::"));
            if hit || t.contains("Scrollable::new(") {
                out.push(t.to_owned());
            }
        }
        out
    }

    #[test]
    fn the_parser_finds_bare_scrolls_and_passes_the_kit() {
        let src = "let a = scrollable(x);\nlet b = iced::widget::scrollable(x);\n\
                   let c = crate::kit::scroll::vertical(x);\nfn scrollable(&mut self) {}\n\
                   let d = Scrollable::new(x);\n#[cfg(test)]\nlet e = scrollable(x);\n";
        assert_eq!(
            bare_scrolls(src),
            [
                "let a = scrollable(x);",
                "let b = iced::widget::scrollable(x);",
                "let d = Scrollable::new(x);"
            ]
        );
    }

    #[test]
    fn every_scroll_comes_from_the_kit_and_keeps_room_for_its_bar() {
        let files = sources();
        assert!(
            files.iter().any(|(p, _)| p == "app.rs"),
            "walked {}",
            files.len()
        );
        let mut found = Vec::new();
        for (path, source) in &files {
            if path == "kit/scroll.rs" || path.contains("tests") {
                continue;
            }
            for line in bare_scrolls(source) {
                found.push(format!("{path}: {line}"));
            }
        }
        assert!(found.is_empty(), "bare scrollables: {found:#?}");
    }
}
