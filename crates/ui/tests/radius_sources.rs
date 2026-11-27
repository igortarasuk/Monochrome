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

    fn radius_literals(source: &str) -> Vec<String> {
        let mut out = Vec::new();
        for line in source.lines() {
            let t = line.trim();
            if t.starts_with("//") {
                continue;
            }
            for key in ["radius: ", "border::radius("] {
                for (ix, _) in t.match_indices(key) {
                    let rest = &t[ix + key.len()..];
                    let num: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_digit() || *c == '.')
                        .collect();
                    let zero = num
                        .trim_end_matches('.')
                        .chars()
                        .all(|c| c == '0' || c == '.');
                    if !num.is_empty() && !zero {
                        out.push(t.to_owned());
                    }
                }
            }
        }
        out
    }

    #[test]
    fn the_parser_finds_literals_and_passes_tokens_and_square_corners() {
        let src = "radius: 3.0.into(),\nradius: 0.0.into(),\nradius: l.radius_row().into(),\n\
                   radius: border::radius(2),\n// radius: 9.0\n";
        assert_eq!(
            radius_literals(src),
            ["radius: 3.0.into(),", "radius: border::radius(2),"]
        );
    }

    #[test]
    fn no_view_names_a_radius_literal() {
        let files = sources();
        assert!(
            files.iter().any(|(p, _)| p == "app.rs"),
            "walked {}",
            files.len()
        );
        let mut found = Vec::new();
        for (path, source) in &files {
            if path == "theme.rs" || path.contains("tests") {
                continue;
            }
            for line in radius_literals(source) {
                found.push(format!("{path}: {line}"));
            }
        }
        assert!(found.is_empty(), "radius literals: {found:#?}");
    }
}
