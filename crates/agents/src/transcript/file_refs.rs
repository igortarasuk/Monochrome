use std::path::{Path, PathBuf};

use super::markdown::{Piece, pieces};

const MAX_REFERENCE_CHARS: usize = 240;
const MAX_EXTENSION_CHARS: usize = 12;
const MAX_PROBE_BYTES: usize = 4096;
const NAME_PUNCTUATION: &str = "._-+@~";
const KNOWN_NAMES: [&str; 18] = [
    "Makefile",
    "Dockerfile",
    "Containerfile",
    "Justfile",
    "Vagrantfile",
    "Jenkinsfile",
    "Gemfile",
    "Rakefile",
    "Procfile",
    "Brewfile",
    "README",
    "LICENSE",
    "CHANGELOG",
    "CODEOWNERS",
    ".gitignore",
    ".dockerignore",
    ".gitattributes",
    ".editorconfig",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub start: usize,
    pub end: usize,
    pub path: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub start: usize,
    pub end: usize,
    pub path: PathBuf,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

pub fn candidates(prose: &str) -> Vec<Candidate> {
    pieces(prose)
        .into_iter()
        .filter_map(|piece| {
            let Piece::Inline { start, text } = piece else {
                return None;
            };
            let (path, line, column) = parse_reference(text)?;
            Some(Candidate {
                start,
                end: start + text.len(),
                path,
                line,
                column,
            })
        })
        .collect()
}

pub fn resolve(
    candidates: &[Candidate],
    project_dir: &Path,
    exists: impl Fn(&Path) -> bool,
) -> Vec<Link> {
    candidates
        .iter()
        .filter_map(|c| {
            let path = resolve_path(&c.path, project_dir);
            exists(&path).then_some(Link {
                start: c.start,
                end: c.end,
                path,
                line: c.line,
                column: c.column,
            })
        })
        .collect()
}

pub fn in_project_index<S: AsRef<str>>(
    index: impl IntoIterator<Item = S>,
    project_dir: &Path,
    path: &Path,
) -> bool {
    let Ok(relative) = path.strip_prefix(project_dir) else {
        return false;
    };
    let relative = relative.to_string_lossy();
    let tail = format!("/{relative}");
    index
        .into_iter()
        .any(|f| f.as_ref() == relative || f.as_ref().ends_with(&tail))
}

pub fn is_file(path: &Path) -> bool {
    let long = path.as_os_str().len() > MAX_PROBE_BYTES;
    if path.as_os_str().is_empty() || long || !path.is_absolute() {
        return false;
    }
    std::fs::metadata(path).is_ok_and(|m| m.is_file())
}

fn parse_reference(text: &str) -> Option<(String, Option<u32>, Option<u32>)> {
    let too_long = text.chars().count() > MAX_REFERENCE_CHARS;
    if text.is_empty() || too_long || text.contains(char::is_whitespace) {
        return None;
    }
    if text.contains("://") || text.starts_with("mailto:") {
        return None;
    }
    let (path, line, column) = split_location(text);
    let name = path.rsplit(['/', '\\']).next().unwrap_or("");
    is_file_name(name).then(|| (path.to_string(), line, column))
}

fn split_location(text: &str) -> (&str, Option<u32>, Option<u32>) {
    if let Some((head, tail)) = text.rsplit_once("#L")
        && all_digits(tail)
    {
        return (head, tail.parse().ok(), None);
    }
    let mut path = text;
    let mut numbers: Vec<&str> = Vec::new();
    while numbers.len() < 2 {
        match path.rsplit_once(':') {
            Some((head, tail)) if all_digits(tail) => {
                numbers.push(tail);
                path = head;
            }
            _ => break,
        }
    }
    match numbers.as_slice() {
        [col, line] => (path, line.parse().ok(), col.parse().ok()),
        [line] => (path, line.parse().ok(), None),
        _ => (path, None, None),
    }
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_file_name(name: &str) -> bool {
    let chars_ok = name
        .chars()
        .all(|c| c.is_alphanumeric() || NAME_PUNCTUATION.contains(c));
    if name.is_empty() || !chars_ok {
        return false;
    }
    if KNOWN_NAMES.contains(&name) {
        return true;
    }
    name.rsplit_once('.').is_some_and(|(stem, ext)| {
        let ext_ok = (1..=MAX_EXTENSION_CHARS).contains(&ext.len())
            && ext.bytes().all(|b| b.is_ascii_alphabetic());
        !stem.is_empty() && ext_ok
    })
}

fn is_rooted(path: &str) -> bool {
    let b = path.as_bytes();
    let drive =
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\');
    path.starts_with('/') || path.starts_with("~/") || drive
}

fn resolve_path(path: &str, project_dir: &Path) -> PathBuf {
    if is_rooted(path) {
        PathBuf::from(path)
    } else {
        project_dir.join(path)
    }
}

#[cfg(test)]
mod tests;
