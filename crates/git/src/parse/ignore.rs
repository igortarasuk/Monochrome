use super::text;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IgnoreRule {
    pub path: String,
    pub source: String,
    pub line: u32,
    pub pattern: String,
    pub negated: bool,
}

impl IgnoreRule {
    pub fn origin(&self) -> String {
        let place = if self.source.starts_with('/') {
            "global excludes"
        } else {
            self.source.as_str()
        };
        format!("{place}:{}", self.line)
    }

    pub fn describe(&self) -> String {
        format!("{} · {}", self.origin(), self.pattern)
    }
}

fn split_spec(spec: &str) -> Option<(&str, u32, &str)> {
    let bytes = spec.as_bytes();
    let mut at = 0;
    while let Some(off) = spec[at..].find(':') {
        let colon = at + off;
        let digits = bytes[colon + 1..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if digits > 0 && bytes.get(colon + 1 + digits) == Some(&b':') {
            let line = spec[colon + 1..colon + 1 + digits].parse().ok()?;
            return Some((&spec[..colon], line, &spec[colon + 2 + digits..]));
        }
        at = colon + 1;
    }
    None
}

pub fn parse_check_ignore_v(stdout: &[u8]) -> Vec<IgnoreRule> {
    text(stdout)
        .lines()
        .filter_map(|l| {
            let (spec, path) = l.split_once('\t')?;
            let (source, line, pattern) = split_spec(spec)?;
            Some(IgnoreRule {
                path: path.to_owned(),
                source: source.to_owned(),
                line,
                pattern: pattern.to_owned(),
                negated: pattern.starts_with('!'),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_captured_output_of_every_kind_of_source_parses() {
        let rules = parse_check_ignore_v(&crate::parse::fixture("check-ignore-v.txt"));
        let got: Vec<_> = rules
            .iter()
            .map(|r| {
                (
                    r.path.as_str(),
                    r.source.as_str(),
                    r.line,
                    r.pattern.as_str(),
                    r.negated,
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("./build/", ".gitignore", 2, "/build/", false),
                ("./app.log", ".gitignore", 3, "*.log", false),
                ("./keep.log", ".gitignore", 4, "!keep.log", true),
                ("./my dir/", ".gitignore", 5, "my dir/", false),
                (
                    "./local-notes.txt",
                    ".git/info/exclude",
                    7,
                    "local-notes.txt",
                    false
                ),
                (
                    "./editor.swp",
                    "/home/dev/.config/git/ignore",
                    1,
                    "*.swp",
                    false
                ),
            ]
        );
    }

    #[test]
    fn origins_name_the_rule_source() {
        let rules = parse_check_ignore_v(&crate::parse::fixture("check-ignore-v.txt"));
        let origins: Vec<_> = rules.iter().map(IgnoreRule::origin).collect();
        assert_eq!(
            origins,
            [
                ".gitignore:2",
                ".gitignore:3",
                ".gitignore:4",
                ".gitignore:5",
                ".git/info/exclude:7",
                "global excludes:1"
            ]
        );
        assert_eq!(rules[0].describe(), ".gitignore:2 · /build/");
        assert_eq!(rules[3].describe(), ".gitignore:5 · my dir/");
    }

    #[test]
    fn colons_in_paths_and_patterns_and_junk_lines_are_handled() {
        let out = b"/srv/a:b/ignore:3:*.x:y\t./f\nsub/.gitignore:12:a:1:b\t./g\n\nnot a rule\nno-line:x:y\t./h\n";
        let rules = parse_check_ignore_v(out);
        assert_eq!(rules.len(), 2);
        assert_eq!(
            (
                rules[0].source.as_str(),
                rules[0].line,
                rules[0].pattern.as_str()
            ),
            ("/srv/a:b/ignore", 3, "*.x:y")
        );
        assert_eq!(
            (
                rules[1].source.as_str(),
                rules[1].line,
                rules[1].pattern.as_str()
            ),
            ("sub/.gitignore", 12, "a:1:b")
        );
        assert!(parse_check_ignore_v(b"").is_empty());
    }
}
