mod fuzzy;
mod glob;
mod replace;

use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use regex::{Regex, RegexBuilder};

use crate::run::{Git, GitError};

pub use fuzzy::fuzzy_rank;
pub use replace::{Replaced, replace};

const MAX_FILE_BYTES: u64 = 4 << 20;
const BINARY_PROBE: usize = 8 << 10;
const MAX_LINE_CHARS: usize = 500;
const PATTERN_SIZE_LIMIT: usize = 1 << 20;
const LIST: Duration = Duration::from_secs(60);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Git(#[from] GitError),
    #[error("invalid pattern: {0}")]
    Pattern(String),
    #[error("cannot access {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub pattern: bool,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_hits: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_hits: 10_000 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    pub line: u32,
    pub col: u32,
    pub len: u32,
    pub text: String,
}

pub fn list_files(git: &Git, repo: &Path) -> Result<Vec<PathBuf>> {
    let argv = [
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ];
    let out = git.run(repo, &argv, LIST)?;
    let mut files = split_files(&out.stdout);
    files.retain(|f| !crate::worktree::is_worktree_path(f));
    Ok(files)
}

const WALK_CAP: usize = 100_000;

pub fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![PathBuf::new()];
    while let Some(rel) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(root.join(&rel)) else {
            continue;
        };
        for e in entries.flatten() {
            let path = rel.join(e.file_name());
            if e.file_name() == ".git" || crate::worktree::is_worktree_path(&path) {
                continue;
            }
            match e.file_type() {
                Ok(t) if t.is_dir() => dirs.push(path),
                Ok(t) if t.is_file() => out.push(path),
                _ => {}
            }
            if out.len() >= WALK_CAP {
                dirs.clear();
                break;
            }
        }
    }
    out.sort();
    out
}

fn split_files(raw: &[u8]) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = raw
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| PathBuf::from(std::ffi::OsStr::from_bytes(p)))
        .collect();
    files.sort();
    files.dedup();
    files
}

pub fn search(
    root: &Path,
    files: &[PathBuf],
    query: &Query,
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<Vec<Hit>> {
    let mut hits = Vec::new();
    let Some(matcher) = Matcher::new(query)? else {
        return Ok(hits);
    };
    let root = canonical_root(root)?;
    let filter = glob::PathFilter::new(&query.include, &query.exclude);
    for rel in ordered(files, &filter) {
        if cancel.load(Ordering::Relaxed) || hits.len() >= limits.max_hits {
            break;
        }
        let Some(bytes) = load(&root, rel) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        for (n, piece) in text.split_inclusive('\n').enumerate() {
            let line = split_line(piece).0;
            for (start, end) in matcher.spans(line) {
                if hits.len() >= limits.max_hits {
                    return Ok(hits);
                }
                hits.push(Hit {
                    path: rel.clone(),
                    line: u32::try_from(n + 1).unwrap_or(u32::MAX),
                    col: count(&line[..start]) + 1,
                    len: count(&line[start..end]),
                    text: line.chars().take(MAX_LINE_CHARS).collect(),
                });
            }
        }
    }
    Ok(hits)
}

fn count(s: &str) -> u32 {
    u32::try_from(s.chars().count()).unwrap_or(u32::MAX)
}

fn ordered<'a>(files: &'a [PathBuf], filter: &glob::PathFilter) -> Vec<&'a PathBuf> {
    let mut v: Vec<&PathBuf> = files.iter().filter(|p| filter.allows(p)).collect();
    v.sort();
    v.dedup();
    v
}

fn canonical_root(root: &Path) -> Result<PathBuf> {
    root.canonicalize().map_err(|source| Error::Io {
        path: root.to_owned(),
        source,
    })
}

pub(crate) fn split_line(piece: &str) -> (&str, &str) {
    match piece.strip_suffix('\n') {
        Some(b) => {
            let body = b.strip_suffix('\r').unwrap_or(b);
            (body, &piece[body.len()..])
        }
        None => (piece, ""),
    }
}

fn load(root: &Path, rel: &Path) -> Option<Vec<u8>> {
    let inside = rel
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if !inside || rel.as_os_str().is_empty() {
        return None;
    }
    let path = root.join(rel);
    if !path.parent()?.canonicalize().ok()?.starts_with(root) {
        return None;
    }
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    let file = std::fs::File::open(&path).ok()?;
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).ok()?;
    let probe = bytes.len().min(BINARY_PROBE);
    let binary = bytes[..probe].contains(&0);
    (!binary && bytes.len() as u64 <= MAX_FILE_BYTES).then_some(bytes)
}

pub(crate) struct Matcher {
    re: Regex,
    whole_word: bool,
    pattern: bool,
}

impl Matcher {
    pub(crate) fn new(q: &Query) -> Result<Option<Self>> {
        if q.text.is_empty() {
            return Ok(None);
        }
        let source = if q.pattern {
            q.text.clone()
        } else {
            regex::escape(&q.text)
        };
        let re = RegexBuilder::new(&source)
            .case_insensitive(!q.case_sensitive)
            .size_limit(PATTERN_SIZE_LIMIT)
            .build()
            .map_err(|e| Error::Pattern(e.to_string()))?;
        Ok(Some(Self {
            re,
            whole_word: q.whole_word,
            pattern: q.pattern,
        }))
    }

    fn spans(&self, line: &str) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut at = 0;
        while at <= line.len() {
            let Some(m) = self.re.find_at(line, at) else {
                break;
            };
            if m.is_empty() {
                at = after_char(line, m.end());
            } else if self.accepts(line, m.start(), m.end()) {
                out.push((m.start(), m.end()));
                at = m.end();
            } else {
                at = after_char(line, m.start());
            }
        }
        out
    }

    pub(crate) fn has_match(&self, text: &str) -> bool {
        let line_has = |p: &str| !self.spans(split_line(p).0).is_empty();
        text.split_inclusive('\n').any(line_has)
    }

    pub(crate) fn replace_line(&self, line: &str, with: &str, out: &mut String) -> usize {
        let mut last = 0;
        let spans = self.spans(line);
        for &(start, end) in &spans {
            out.push_str(&line[last..start]);
            match self.re.captures_at(line, start) {
                Some(caps) if self.pattern => caps.expand(with, out),
                _ => out.push_str(with),
            }
            last = end;
        }
        out.push_str(&line[last..]);
        spans.len()
    }

    fn accepts(&self, line: &str, start: usize, end: usize) -> bool {
        start < end && (!self.whole_word || bounded(line, start, end))
    }
}

fn after_char(line: &str, i: usize) -> usize {
    i + line[i..].chars().next().map_or(1, char::len_utf8)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn bounded(line: &str, start: usize, end: usize) -> bool {
    let first = line[start..].chars().next();
    let last = line[..end].chars().next_back();
    let before = line[..start].chars().next_back();
    let after = line[end..].chars().next();
    let open = |edge: Option<char>, side: Option<char>| {
        !(edge.is_some_and(is_word) && side.is_some_and(is_word))
    };
    open(first, before) && open(last, after)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(files: &[(&str, &[u8])]) -> (tempfile::TempDir, Vec<PathBuf>) {
        let dir = tempfile::tempdir().unwrap();
        let mut rels = Vec::new();
        for (name, body) in files {
            let p = dir.path().join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, body).unwrap();
            rels.push(PathBuf::from(name));
        }
        (dir, rels)
    }

    fn q(text: &str) -> Query {
        Query {
            text: text.into(),
            ..Query::default()
        }
    }

    fn find(files: &[(&str, &[u8])], query: &Query) -> Vec<Hit> {
        let (dir, rels) = tree(files);
        let none = AtomicBool::new(false);
        search(dir.path(), &rels, query, &Limits::default(), &none).unwrap()
    }

    fn at(h: &Hit) -> (String, u32, u32, u32) {
        (h.path.display().to_string(), h.line, h.col, h.len)
    }

    #[test]
    fn split_files_sorts_dedups_and_drops_empties() {
        let raw = b"b.rs\0a/x.rs\0b.rs\0\0a.rs\0";
        let v = split_files(raw);
        assert_eq!(v, ["a/x.rs", "a.rs", "b.rs"].map(PathBuf::from));
        assert!(split_files(b"").is_empty());
    }

    #[test]
    fn split_files_keeps_names_that_are_not_utf8() {
        let v = split_files(b"caf\xe9.txt\0");
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].as_os_str().as_bytes(), b"caf\xe9.txt");
    }

    #[test]
    fn literal_text_is_not_a_pattern() {
        let hits = find(&[("a.txt", b"a.c\nabc\n(x)\n")], &q("a.c"));
        assert_eq!(
            hits.iter().map(at).collect::<Vec<_>>(),
            [("a.txt".into(), 1, 1, 3)]
        );
        assert_eq!(find(&[("a.txt", b"f(x)\n")], &q("(x)")).len(), 1);
    }

    #[test]
    fn pattern_text_is_a_regular_expression() {
        let query = Query {
            pattern: true,
            ..q("a.c")
        };
        let hits = find(&[("a.txt", b"a.c\nabc\nxyz\n")], &query);
        assert_eq!(hits.iter().map(|h| h.line).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn case_is_ignored_unless_asked() {
        let files: &[(&str, &[u8])] = &[("a.txt", b"Foo foo FOO\n")];
        assert_eq!(find(files, &q("foo")).len(), 3);
        let sensitive = Query {
            case_sensitive: true,
            ..q("foo")
        };
        assert_eq!(find(files, &sensitive).len(), 1);
    }

    #[test]
    fn whole_word_checks_both_sides() {
        let query = Query {
            whole_word: true,
            ..q("foo")
        };
        let body = b"foobar barfoo foo_x foo (foo) foo.bar\n";
        let cols: Vec<u32> = find(&[("a.txt", body)], &query)
            .iter()
            .map(|h| h.col)
            .collect();
        assert_eq!(cols, [21, 26, 31]);
    }

    #[test]
    fn whole_word_needs_no_gap_beside_a_non_word_edge() {
        let query = Query {
            whole_word: true,
            ..q("foo(")
        };
        assert_eq!(find(&[("a.txt", b"foo(x)\n")], &query).len(), 1);
        assert_eq!(find(&[("a.txt", b"xfoo(x)\n")], &query).len(), 0);
    }

    #[test]
    fn columns_and_lengths_count_characters_not_bytes() {
        let hits = find(&[("a.txt", "héé ķľůč héé\n".as_bytes())], &q("ķľůč"));
        assert_eq!(
            hits.iter().map(at).collect::<Vec<_>>(),
            [("a.txt".into(), 1, 5, 4)]
        );
    }

    #[test]
    fn several_matches_in_a_line_and_crlf_lines() {
        let hits = find(&[("a.txt", b"ab ab\r\nab\r\n")], &q("ab"));
        let got: Vec<_> = hits.iter().map(|h| (h.line, h.col)).collect();
        assert_eq!(got, [(1, 1), (1, 4), (2, 1)]);
        assert_eq!(hits[0].text, "ab ab");
    }

    #[test]
    fn long_lines_are_cut_and_empty_matches_dropped() {
        let long = format!("{}needle\n", "x".repeat(600));
        let hits = find(&[("a.txt", long.as_bytes())], &q("needle"));
        assert_eq!(hits[0].text.chars().count(), 500);
        assert_eq!(hits[0].col, 601);
        let star = Query {
            pattern: true,
            ..q("x*")
        };
        let hits = find(&[("a.txt", b"abc\n")], &star);
        assert!(hits.is_empty());
    }

    #[test]
    fn hits_come_in_path_line_column_order() {
        let files: &[(&str, &[u8])] = &[
            ("b.txt", b"x\nx\n"),
            ("a/z.txt", b"x x\n"),
            ("a.txt", b"x\n"),
        ];
        let (dir, mut rels) = tree(files);
        rels.push("a.txt".into());
        let none = AtomicBool::new(false);
        let hits = search(dir.path(), &rels, &q("x"), &Limits::default(), &none).unwrap();
        let got: Vec<_> = hits.iter().map(at).collect();
        let want = [
            ("a/z.txt", 1, 1),
            ("a/z.txt", 1, 3),
            ("a.txt", 1, 1),
            ("b.txt", 1, 1),
            ("b.txt", 2, 1),
        ];
        assert_eq!(got, want.map(|(p, l, c)| (p.to_owned(), l, c, 1)));
    }

    #[test]
    fn binary_large_missing_and_escaping_paths_are_skipped() {
        let big = vec![b'x'; usize::try_from(MAX_FILE_BYTES + 1).unwrap()];
        let (dir, mut rels) = tree(&[
            ("bin", b"x\0x"),
            ("big", &big),
            ("ok", b"x\n"),
            (
                "late-nul",
                &[vec![b' '; BINARY_PROBE], b"x\0".to_vec()].concat(),
            ),
        ]);
        rels.extend(["gone", "../x", "/etc/passwd", ""].map(PathBuf::from));
        let none = AtomicBool::new(false);
        let hits = search(dir.path(), &rels, &q("x"), &Limits::default(), &none).unwrap();
        let paths: Vec<_> = hits.iter().map(|h| h.path.display().to_string()).collect();
        assert_eq!(paths, ["late-nul", "ok"]);
    }

    #[test]
    fn symlinks_and_directories_are_skipped() {
        let (dir, mut rels) = tree(&[("real", b"x\n"), ("d/f", b"x\n")]);
        std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("link")).unwrap();
        rels.extend(["link", "d"].map(PathBuf::from));
        let none = AtomicBool::new(false);
        let hits = search(dir.path(), &rels, &q("x"), &Limits::default(), &none).unwrap();
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn a_file_that_is_not_utf8_is_still_searched() {
        let hits = find(&[("a.txt", b"caf\xe9 needle\n")], &q("needle"));
        assert_eq!(hits[0].col, 6);
    }

    #[test]
    fn include_and_exclude_filter_paths() {
        let files: &[(&str, &[u8])] = &[
            ("src/a.rs", b"x\n"),
            ("src/b.md", b"x\n"),
            ("tests/c.rs", b"x\n"),
        ];
        let only_rs = Query {
            include: vec!["*.rs".into()],
            exclude: vec!["tests/**".into()],
            ..q("x")
        };
        let hits = find(files, &only_rs);
        assert_eq!(
            hits.iter().map(at).collect::<Vec<_>>(),
            [("src/a.rs".into(), 1, 1, 1)]
        );
    }

    #[test]
    fn the_hit_cap_and_cancel_end_the_search_with_what_was_found() {
        let (dir, rels) = tree(&[("a", b"x x x\n"), ("b", b"x\n")]);
        let none = AtomicBool::new(false);
        let two = Limits { max_hits: 2 };
        assert_eq!(
            search(dir.path(), &rels, &q("x"), &two, &none)
                .unwrap()
                .len(),
            2
        );
        let zero = Limits { max_hits: 0 };
        assert!(
            search(dir.path(), &rels, &q("x"), &zero, &none)
                .unwrap()
                .is_empty()
        );
        let stop = AtomicBool::new(true);
        let all = Limits::default();
        assert!(
            search(dir.path(), &rels, &q("x"), &all, &stop)
                .unwrap()
                .is_empty()
        );
        assert_eq!(Limits::default().max_hits, 10_000);
    }

    #[test]
    fn empty_text_finds_nothing_and_bad_patterns_are_errors() {
        assert!(find(&[("a", b"x\n")], &q("")).is_empty());
        let bad = Query {
            pattern: true,
            ..q("(")
        };
        let (dir, rels) = tree(&[("a", b"x\n")]);
        let none = AtomicBool::new(false);
        let r = search(dir.path(), &rels, &bad, &Limits::default(), &none);
        assert!(matches!(r, Err(Error::Pattern(_))), "{r:?}");
    }

    #[test]
    fn a_pattern_over_the_size_limit_is_refused() {
        let huge = Query {
            pattern: true,
            ..q("(a{1000}){1000}")
        };
        assert!(matches!(Matcher::new(&huge), Err(Error::Pattern(_))));
    }

    #[test]
    fn replace_line_expands_groups_only_in_pattern_mode() {
        let pat = Query {
            pattern: true,
            ..q("(a)(b)")
        };
        let m = Matcher::new(&pat).unwrap().unwrap();
        let mut out = String::new();
        assert_eq!(m.replace_line("ab-ab", "$2$1", &mut out), 2);
        assert_eq!(out, "ba-ba");
        let lit = Matcher::new(&q("a")).unwrap().unwrap();
        let mut out = String::new();
        assert_eq!(lit.replace_line("a-a", "$1", &mut out), 2);
        assert_eq!(out, "$1-$1");
    }

    #[test]
    fn whole_word_search_retries_after_a_rejected_match() {
        let query = Query {
            whole_word: true,
            ..q("a.a")
        };
        let hits = find(&[("a.txt", b"ba.a.a\n")], &query);
        assert_eq!(hits.iter().map(|h| h.col).collect::<Vec<_>>(), [4]);
        let again = Query {
            whole_word: true,
            pattern: true,
            ..q(r"\w+")
        };
        let hits = find(&[("a.txt", "ķľůč x\n".as_bytes())], &again);
        assert_eq!(hits.iter().map(|h| h.col).collect::<Vec<_>>(), [1, 6]);
    }

    #[test]
    fn spans_step_over_empty_matches_by_whole_characters() {
        let star = Query {
            pattern: true,
            ..q("é*")
        };
        let m = Matcher::new(&star).unwrap().unwrap();
        assert_eq!(m.spans("aéé"), [(1, 5)]);
        assert!(m.has_match("x\néa"));
        assert!(!m.has_match("xyz"));
    }

    #[test]
    fn split_line_strips_only_crlf_and_lf() {
        assert_eq!(split_line("a\r\n"), ("a", "\r\n"));
        assert_eq!(split_line("a\n"), ("a", "\n"));
        assert_eq!(split_line("a\r"), ("a\r", ""));
        assert_eq!(split_line("a"), ("a", ""));
        assert_eq!(split_line(""), ("", ""));
    }

    #[test]
    fn a_missing_root_is_an_error() {
        let none = AtomicBool::new(false);
        let gone = PathBuf::from("/no/such/root");
        let r = search(&gone, &[], &q("x"), &Limits::default(), &none);
        assert!(matches!(r, Err(Error::Io { .. })), "{r:?}");
    }

    #[test]
    fn bounded_handles_the_line_edges() {
        assert!(bounded("foo", 0, 3));
        assert!(bounded("a foo", 2, 5));
        assert!(!bounded("afoo", 1, 4));
        assert!(!bounded("foox", 0, 3));
    }
}
