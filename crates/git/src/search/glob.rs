use std::path::Path;

#[derive(Debug)]
struct Glob {
    segments: Vec<String>,
    anchored: bool,
}

impl Glob {
    fn new(pattern: &str) -> Option<Self> {
        let p = pattern.trim();
        let p = p.strip_prefix("./").unwrap_or(p);
        let p = p.trim_end_matches('/');
        let segments: Vec<String> = p
            .split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        if segments.is_empty() {
            return None;
        }
        let anchored = p.contains('/');
        Some(Self { segments, anchored })
    }

    fn matches(&self, path: &[&str]) -> bool {
        if self.anchored {
            let pat: Vec<&str> = self.segments.iter().map(String::as_str).collect();
            return match_segments(&pat, path);
        }
        path.iter().any(|s| match_segment(&self.segments[0], s))
    }
}

#[derive(Debug)]
pub(crate) struct PathFilter {
    include: Vec<Glob>,
    exclude: Vec<Glob>,
}

impl PathFilter {
    pub(crate) fn new(include: &[String], exclude: &[String]) -> Self {
        let compile = |v: &[String]| v.iter().filter_map(|p| Glob::new(p)).collect();
        Self {
            include: compile(include),
            exclude: compile(exclude),
        }
    }

    pub(crate) fn allows(&self, path: &Path) -> bool {
        let text = path.to_string_lossy();
        let parts: Vec<&str> = text.split('/').filter(|s| !s.is_empty()).collect();
        let hit = |globs: &[Glob]| globs.iter().any(|g| g.matches(&parts));
        (self.include.is_empty() || hit(&self.include)) && !hit(&self.exclude)
    }
}

fn match_segments(pat: &[&str], path: &[&str]) -> bool {
    match pat.split_first() {
        None => true,
        Some((&"**", rest)) => (0..=path.len()).any(|k| match_segments(rest, &path[k..])),
        Some((first, rest)) => match path.split_first() {
            Some((seg, tail)) => match_segment(first, seg) && match_segments(rest, tail),
            None => false,
        },
    }
}

fn match_segment(pat: &str, text: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut i, mut j) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while j < t.len() {
        if i < p.len() && (p[i] == '?' || p[i] == t[j]) && p[i] != '*' {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if let Some((si, sj)) = star {
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allows(include: &[&str], exclude: &[&str], path: &str) -> bool {
        let own = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
        PathFilter::new(&own(include), &own(exclude)).allows(Path::new(path))
    }

    #[test]
    fn segments_match_stars_and_question_marks() {
        let cases = [
            ("*.rs", "main.rs", true),
            ("*.rs", "main.rsx", false),
            ("*", "", true),
            ("a*c", "abbbc", true),
            ("a*c", "ac", true),
            ("a*c", "abd", false),
            ("a?c", "abc", true),
            ("a?c", "ac", false),
            ("**", "anything", true),
            ("a*b*c", "aXbYbZc", true),
            ("é?", "éa", true),
            ("Main", "main", false),
        ];
        for (pat, text, want) in cases {
            assert_eq!(match_segment(pat, text), want, "{pat} vs {text}");
        }
    }

    #[test]
    fn a_slashless_pattern_matches_any_component() {
        assert!(allows(&["*.rs"], &[], "a/b/c.rs"));
        assert!(allows(&["*.rs"], &[], "c.rs"));
        assert!(!allows(&["*.rs"], &[], "a/c.md"));
        assert!(allows(&[], &["target"], "src/x.rs"));
        assert!(!allows(&[], &["target"], "target/x.rs"));
        assert!(!allows(&[], &["target"], "crates/a/target/x.rs"));
    }

    #[test]
    fn a_pattern_with_a_slash_is_anchored_at_the_root() {
        assert!(allows(&["a/**/z.rs"], &[], "a/b/c/z.rs"));
        assert!(!allows(&["a/**/z.rs"], &[], "a/b/c/y.rs"));
        assert!(allows(&["**/test_*.rs"], &[], "x/y/test_a.rs"));
    }

    #[test]
    fn a_matched_directory_takes_what_is_below_it() {
        assert!(allows(&["src/ui"], &[], "src/ui/a.rs"));
        assert!(allows(&["src/ui/"], &[], "src/ui/a/b.rs"));
        assert!(!allows(&["src/ui"], &[], "src/uix/a.rs"));
    }

    #[test]
    fn include_needs_one_match_and_exclude_wins() {
        assert!(allows(&["*.rs", "*.md"], &[], "a.md"));
        assert!(!allows(&["*.rs", "*.md"], &[], "a.txt"));
        assert!(!allows(&["*.rs"], &["gen/**"], "gen/a.rs"));
        assert!(allows(&["*.rs"], &["gen/**"], "src/a.rs"));
    }

    #[test]
    fn blank_patterns_are_ignored() {
        assert!(allows(&["", "  ", "/"], &["", "./"], "a/b.rs"));
        assert!(Glob::new("  ").is_none());
    }
}
