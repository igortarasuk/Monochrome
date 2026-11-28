use std::borrow::Cow;

use super::{ParseError, Result};
use crate::limit::TooLarge;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStatus {
    Added,
    Deleted,
    Modified,
    Renamed { similarity: Option<u8> },
    Copied { similarity: Option<u8> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub kind: LineKind,
    pub raw: Vec<u8>,
    pub no_newline: bool,
}

impl Line {
    pub fn text(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.raw)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub section: String,
    pub lines: Vec<Line>,
}

/// What a file shows in place of hunks when it has none to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Text,
    Binary,
    TooLarge(TooLarge),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDiff {
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub status: FileStatus,
    pub content: Content,
    pub header: Vec<Vec<u8>>,
    pub hunks: Vec<Hunk>,
}

impl FileDiff {
    pub fn path(&self) -> &str {
        self.new_path
            .as_deref()
            .or(self.old_path.as_deref())
            .unwrap_or("")
    }

    pub fn is_text(&self) -> bool {
        self.content == Content::Text
    }

    pub fn hunk_patch(&self, ix: usize) -> Option<Vec<u8>> {
        let hunk = self.hunks.get(ix)?;
        let mut out = Vec::new();
        for h in &self.header {
            out.extend_from_slice(h);
            out.push(b'\n');
        }
        out.extend_from_slice(
            format!(
                "@@ -{} +{} @@\n",
                range(hunk.old_start, hunk.old_lines),
                range(hunk.new_start, hunk.new_lines)
            )
            .as_bytes(),
        );
        for line in &hunk.lines {
            out.push(match line.kind {
                LineKind::Context => b' ',
                LineKind::Added => b'+',
                LineKind::Removed => b'-',
            });
            out.extend_from_slice(&line.raw);
            out.push(b'\n');
            if line.no_newline {
                out.extend_from_slice(b"\\ No newline at end of file\n");
            }
        }
        Some(out)
    }
}

fn range(start: u32, lines: u32) -> String {
    if lines == 1 {
        start.to_string()
    } else {
        format!("{start},{lines}")
    }
}

pub fn parse_diff(input: &[u8]) -> Result<Vec<FileDiff>> {
    let mut files: Vec<FileDiff> = Vec::new();
    let mut lines = input.split(|b| *b == b'\n').peekable();
    while let Some(raw) = lines.next() {
        let line = String::from_utf8_lossy(raw);
        let Some(rest) = line.strip_prefix("diff --git ") else {
            if line.starts_with("diff --cc ") || line.starts_with("diff --combined ") {
                return Err(ParseError::Unknown {
                    what: "diff format",
                    value: "combined diff".into(),
                });
            }
            continue;
        };
        let mut file = FileDiff {
            old_path: None,
            new_path: None,
            status: FileStatus::Modified,
            content: Content::Text,
            header: vec![raw.to_vec()],
            hunks: Vec::new(),
        };
        let (guess_old, guess_new) = split_git_line(rest);
        let mut minus: Option<Option<String>> = None;
        let mut plus: Option<Option<String>> = None;
        let mut rename = (None, None);
        while let Some(&hb) = lines.peek() {
            if hb.starts_with(b"@@ ") || hb.starts_with(b"diff --git ") {
                break;
            }
            lines.next();
            if hb.is_empty() && lines.peek().is_none() {
                break;
            }
            file.header.push(hb.to_vec());
            let h = String::from_utf8_lossy(hb);
            let h = h.as_ref();
            if h.starts_with("new file mode ") {
                file.status = FileStatus::Added;
            } else if h.starts_with("deleted file mode ") {
                file.status = FileStatus::Deleted;
            } else if let Some(p) = h.strip_prefix("similarity index ") {
                let pct = p.trim_end_matches('%').parse().ok();
                file.status = FileStatus::Renamed { similarity: pct };
            } else if let Some(p) = h.strip_prefix("rename from ") {
                rename.0 = Some(unquote(p));
            } else if let Some(p) = h.strip_prefix("rename to ") {
                rename.1 = Some(unquote(p));
            } else if let Some(p) = h.strip_prefix("copy from ") {
                if let FileStatus::Renamed { similarity } = file.status {
                    file.status = FileStatus::Copied { similarity };
                }
                rename.0 = Some(unquote(p));
            } else if let Some(p) = h.strip_prefix("copy to ") {
                rename.1 = Some(unquote(p));
            } else if let Some(p) = h.strip_prefix("--- ") {
                minus = Some(side(p, "a/"));
            } else if let Some(p) = h.strip_prefix("+++ ") {
                plus = Some(side(p, "b/"));
            } else if h.starts_with("Binary files ") || h == "GIT binary patch" {
                file.content = Content::Binary;
            }
        }
        if !matches!(
            file.status,
            FileStatus::Renamed { .. } | FileStatus::Copied { .. }
        ) && (rename.0.is_some() || rename.1.is_some())
        {
            file.status = FileStatus::Renamed { similarity: None };
        }
        file.old_path = minus.unwrap_or_else(|| rename.0.or(guess_old));
        file.new_path = plus.unwrap_or_else(|| rename.1.or(guess_new));
        if file.status == FileStatus::Added {
            file.old_path = None;
        }
        if file.status == FileStatus::Deleted {
            file.new_path = None;
        }
        while let Some(&hb) = lines.peek() {
            let Some(spec) = hb.strip_prefix(b"@@ ") else {
                break;
            };
            lines.next();
            let mut hunk = hunk_header(&String::from_utf8_lossy(spec))?;
            let (mut old_left, mut new_left) = (hunk.old_lines, hunk.new_lines);
            while old_left > 0 || new_left > 0 {
                let Some(l) = lines.next() else {
                    return Err(ParseError::Truncated { what: "hunk" });
                };
                let (kind, body): (LineKind, &[u8]) = match l.first() {
                    Some(b' ') => (LineKind::Context, &l[1..]),
                    Some(b'+') => (LineKind::Added, &l[1..]),
                    Some(b'-') => (LineKind::Removed, &l[1..]),
                    Some(b'\\') => {
                        if let Some(last) = hunk.lines.last_mut() {
                            last.no_newline = true;
                        }
                        continue;
                    }
                    None => (LineKind::Context, b""),
                    Some(_) => {
                        return Err(ParseError::Unknown {
                            what: "hunk line",
                            value: String::from_utf8_lossy(l).chars().take(40).collect(),
                        });
                    }
                };
                match kind {
                    LineKind::Context => {
                        old_left = old_left.saturating_sub(1);
                        new_left = new_left.saturating_sub(1);
                    }
                    LineKind::Added => new_left = new_left.saturating_sub(1),
                    LineKind::Removed => old_left = old_left.saturating_sub(1),
                }
                hunk.lines.push(Line {
                    kind,
                    raw: body.to_vec(),
                    no_newline: false,
                });
            }
            if lines.peek().is_some_and(|l| l.starts_with(b"\\")) {
                lines.next();
                if let Some(last) = hunk.lines.last_mut() {
                    last.no_newline = true;
                }
            }
            file.hunks.push(hunk);
        }
        files.push(file);
    }
    Ok(files)
}

fn hunk_header(spec: &str) -> Result<Hunk> {
    let bad = || ParseError::Invalid {
        what: "hunk header",
        value: spec.to_owned(),
    };
    let (ranges, section) = spec.split_once(" @@").ok_or_else(bad)?;
    let (old, new) = ranges.split_once(' ').ok_or_else(bad)?;
    let parse = |r: &str, sign: char| -> Result<(u32, u32)> {
        let r = r.strip_prefix(sign).ok_or_else(bad)?;
        match r.split_once(',') {
            Some((s, n)) => Ok((s.parse().map_err(|_| bad())?, n.parse().map_err(|_| bad())?)),
            None => Ok((r.parse().map_err(|_| bad())?, 1)),
        }
    };
    let (old_start, old_lines) = parse(old, '-')?;
    let (new_start, new_lines) = parse(new, '+')?;
    Ok(Hunk {
        old_start,
        old_lines,
        new_start,
        new_lines,
        section: section.trim().to_owned(),
        lines: Vec::new(),
    })
}

fn side(p: &str, prefix: &str) -> Option<String> {
    let p = p.trim_end_matches('\t');
    if p == "/dev/null" {
        return None;
    }
    let p = unquote(p);
    Some(p.strip_prefix(prefix).map(str::to_owned).unwrap_or(p))
}

fn split_git_line(rest: &str) -> (Option<String>, Option<String>) {
    let strip = |p: String, pre: &str| p.strip_prefix(pre).map(str::to_owned).unwrap_or(p);
    if rest.starts_with('"')
        && let Some(end) = closing_quote(rest)
    {
        let old = unquote(&rest[..=end]);
        let new = unquote(rest[end + 1..].trim_start());
        return (Some(strip(old, "a/")), Some(strip(new, "b/")));
    }
    let n = rest.len();
    if n % 2 == 1 {
        let half = (n - 1) / 2;
        if let (Some(a), Some(b)) = (rest.get(..half), rest.get(half + 1..))
            && a.strip_prefix("a/").is_some()
            && b.strip_prefix("b/") == a.strip_prefix("a/")
        {
            return (Some(a[2..].to_owned()), Some(b[2..].to_owned()));
        }
    }
    match rest.rfind(" b/") {
        Some(i) => (
            Some(strip(rest[..i].to_owned(), "a/")),
            Some(rest[i + 3..].to_owned()),
        ),
        None => (None, None),
    }
}

fn closing_quote(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return Some(i),
            _ => i += 1,
        }
    }
    None
}

pub fn unquote(s: &str) -> String {
    let Some(inner) = s.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return s.to_owned();
    };
    let b = inner.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'\\' || i + 1 == b.len() {
            out.push(b[i]);
            i += 1;
            continue;
        }
        let c = b[i + 1];
        i += 2;
        out.push(match c {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            b'a' => 7,
            b'b' => 8,
            b'f' => 12,
            b'v' => 11,
            b'0'..=b'7' => {
                let mut v = u32::from(c - b'0');
                for _ in 0..2 {
                    if let Some(d) = b.get(i).filter(|d| (b'0'..=b'7').contains(*d)) {
                        v = v * 8 + u32::from(d - b'0');
                        i += 1;
                    }
                }
                v.to_le_bytes()[0]
            }
            other => other,
        });
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::fixture;

    #[test]
    fn a_damaged_hunk_header_is_an_error() {
        for spec in [
            "-1,2 +1,2",
            "-x,2 +1,2 @@",
            "-1,y +1,2 @@",
            "-1 +z @@",
            "1,2 +1,2 @@",
        ] {
            assert!(hunk_header(spec).is_err(), "{spec}");
        }
        assert!(hunk_header("-1 +1 @@ f").is_ok());
    }

    fn by_path<'a>(files: &'a [FileDiff], path: &str) -> &'a FileDiff {
        let found = files.iter().find(|f| f.path() == path);
        let Some(file) = found else {
            let all: Vec<_> = files.iter().map(FileDiff::path).collect();
            panic!("{path} not in {all:?}");
        };
        file
    }

    #[test]
    fn cached_fixture_has_every_case() {
        use LineKind::*;
        let files = parse_diff(&fixture("diff/diff-cached.txt")).unwrap();
        let paths: Vec<&str> = files.iter().map(FileDiff::path).collect();
        assert_eq!(
            paths,
            [
                "added.txt",
                "blob.bin",
                "gone.txt",
                "letters.txt",
                "main.rs",
                "nonl.txt",
                "renamed.txt"
            ]
        );

        let added = by_path(&files, "added.txt");
        assert_eq!(added.status, FileStatus::Added);
        assert_eq!(added.old_path, None);
        assert_eq!(added.hunks.len(), 1);
        assert_eq!(added.hunks[0].lines[0].kind, LineKind::Added);
        assert_eq!(added.hunks[0].lines[0].text(), "new file");
        assert_eq!((added.hunks[0].old_start, added.hunks[0].old_lines), (0, 0));

        let bin = by_path(&files, "blob.bin");
        assert!(bin.content == Content::Binary && bin.hunks.is_empty());
        assert_eq!(bin.old_path.as_deref(), Some("blob.bin"));
        assert_eq!(bin.status, FileStatus::Modified);

        let gone = by_path(&files, "gone.txt");
        assert_eq!(gone.status, FileStatus::Deleted);
        assert_eq!(gone.new_path, None);
        assert_eq!(gone.old_path.as_deref(), Some("gone.txt"));
        assert_eq!(gone.hunks[0].lines[0].kind, LineKind::Removed);

        let letters = by_path(&files, "letters.txt");
        assert_eq!(letters.hunks.len(), 2);
        let h = &letters.hunks[1];
        assert_eq!(
            (h.old_start, h.old_lines, h.new_start, h.new_lines),
            (10, 5, 10, 5)
        );
        assert_eq!(h.section, "i");
        let kinds: Vec<LineKind> = h.lines.iter().map(|l| l.kind).collect();
        assert_eq!(kinds, [Context, Context, Context, Removed, Added, Context]);

        let main = by_path(&files, "main.rs");
        assert!(
            main.hunks[0]
                .lines
                .iter()
                .any(|l| l.text().contains("ðřýŵíť"))
        );

        let nonl = by_path(&files, "nonl.txt");
        let lines = &nonl.hunks[0].lines;
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|l| l.no_newline));
        assert_eq!(lines[1].text(), "no newline changed");

        let ren = by_path(&files, "renamed.txt");
        assert_eq!(
            ren.status,
            FileStatus::Renamed {
                similarity: Some(76)
            }
        );
        assert_eq!(ren.old_path.as_deref(), Some("rename_me.txt"));
        assert_eq!(ren.hunks[0].lines.last().unwrap().text(), "line4");
    }

    #[test]
    fn worktree_fixture() {
        let files = parse_diff(&fixture("diff/diff-worktree.txt")).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].hunks[0].lines.len(), 7);
        assert_eq!(files[0].header.len(), 4);
    }

    #[test]
    fn show_fixture_skips_the_commit_header() {
        let files = parse_diff(&fixture("diff/show.txt")).unwrap();
        assert_eq!(files.len(), 7);
        assert_eq!(files[0].path(), "added.txt");
    }

    #[test]
    fn hunk_patch_reproduces_the_input() {
        let raw = fixture("diff/diff-cached.txt");
        let text = String::from_utf8(raw.clone()).unwrap();
        let files = parse_diff(&raw).unwrap();
        let letters = by_path(&files, "letters.txt");
        let p = String::from_utf8(letters.hunk_patch(1).unwrap()).unwrap();
        assert!(p.starts_with("diff --git a/letters.txt b/letters.txt\nindex "));
        assert!(p.contains("@@ -10,5 +10,5 @@\n j\n k\n l\n-m\n+M\n n\n"));
        assert!(letters.hunk_patch(2).is_none());
        let nonl = by_path(&files, "nonl.txt");
        let start = text.find("diff --git a/nonl.txt").unwrap();
        let end = text.find("diff --git a/rename_me.txt").unwrap();
        assert_eq!(nonl.hunk_patch(0).unwrap(), &text.as_bytes()[start..end]);
    }

    #[test]
    fn truncated_hunk_is_an_error() {
        let raw = fixture("diff/diff-cached.txt");
        let text = String::from_utf8(raw).unwrap();
        let cut = text.find("+B\n").unwrap();
        assert!(matches!(
            parse_diff(&text.as_bytes()[..cut]),
            Err(ParseError::Truncated { .. })
        ));
    }

    #[test]
    fn empty_input() {
        assert!(parse_diff(b"").unwrap().is_empty());
    }

    #[test]
    fn unquote_handles_octal_and_escapes() {
        assert_eq!(unquote("\"a/\\303\\260 \\\"x\\\"\""), "a/ð \"x\"");
        assert_eq!(unquote("plain"), "plain");
        assert_eq!(
            split_git_line("a/x y.txt b/x y.txt"),
            (Some("x y.txt".into()), Some("x y.txt".into()))
        );
        assert_eq!(
            split_git_line("\"a/\\303\\244\" \"b/\\303\\244\""),
            (Some("ä".into()), Some("ä".into()))
        );
    }
}
