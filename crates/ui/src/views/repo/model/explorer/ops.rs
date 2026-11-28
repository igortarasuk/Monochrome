use std::fmt::{self, Write as _};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClipMode {
    Cut,
    Copy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IgnoreFile {
    GitIgnore,
    Exclude,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FsOp {
    NewFile {
        dir: String,
        name: String,
    },
    NewFolder {
        dir: String,
        name: String,
    },
    Rename {
        from: String,
        name: String,
    },
    Duplicate {
        path: String,
    },
    Paste {
        paths: Vec<String>,
        into: String,
        mode: ClipMode,
    },
    Trash {
        path: String,
    },
    Delete {
        path: String,
    },
    Ignore {
        path: String,
        dir: bool,
        file: IgnoreFile,
    },
}

impl FsOp {
    /// Where each path of a cut-paste lands, in the order it is moved.
    pub(crate) fn cut_targets(&self) -> Vec<(String, String)> {
        let FsOp::Paste {
            paths,
            into,
            mode: ClipMode::Cut,
        } = self
        else {
            return Vec::new();
        };
        paths
            .iter()
            .map(|p| (p.clone(), join(into, p.rsplit('/').next().unwrap_or(p))))
            .collect()
    }

    pub(crate) fn dirs(&self) -> Vec<String> {
        let mut out = match self {
            FsOp::NewFile { dir, .. } | FsOp::NewFolder { dir, .. } => vec![dir.clone()],
            FsOp::Rename { from: p, .. }
            | FsOp::Duplicate { path: p }
            | FsOp::Trash { path: p }
            | FsOp::Delete { path: p } => vec![parent(p).to_owned()],
            FsOp::Paste { paths, into, mode } => {
                let mut v = vec![into.clone()];
                if *mode == ClipMode::Cut {
                    v.extend(paths.iter().map(|p| parent(p).to_owned()));
                }
                v
            }
            FsOp::Ignore { path, .. } => vec![String::new(), parent(path).to_owned()],
        };
        out.sort();
        out.dedup();
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FsError {
    EmptyName,
    BadName(String),
    Exists(String),
    Missing(String),
    Outside(String),
    IntoItself(String),
    NoTrash(String),
    NoIgnoreFile(String),
    Died,
    Io(String),
    /// A cut-paste that moved its first `moved` paths, then stopped on `cause`.
    Partway {
        moved: usize,
        cause: Box<FsError>,
    },
}

impl fmt::Display for FsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FsError::EmptyName => f.write_str("the name is empty"),
            FsError::BadName(n) => write!(f, "{n:?} cannot be a file name"),
            FsError::Exists(p) => write!(f, "{p} already exists"),
            FsError::Missing(p) => write!(f, "{p} is gone"),
            FsError::Outside(p) => write!(f, "{p} is outside the work tree"),
            FsError::IntoItself(p) => write!(f, "{p} cannot go inside itself"),
            FsError::NoTrash(why) => write!(f, "cannot move to the trash: {why}"),
            FsError::NoIgnoreFile(why) => write!(f, "no ignore file: {why}"),
            FsError::Died => f.write_str("the file job stopped"),
            FsError::Io(e) => f.write_str(e),
            FsError::Partway { cause, .. } => cause.fmt(f),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FsDone {
    pub made: Option<String>,
    pub open: bool,
}

pub(crate) fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

pub(crate) fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

pub(crate) fn check_name(name: &str) -> Result<&str, FsError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(FsError::EmptyName);
    }
    if name == "." || name == ".." || name.contains('/') || name.contains('\0') {
        return Err(FsError::BadName(name.to_owned()));
    }
    Ok(name)
}

pub(crate) fn within(path: &str, dir: &str) -> bool {
    path == dir || path.starts_with(&format!("{dir}/"))
}

pub(crate) fn moved(path: &str, from: &str, to: &str) -> Option<String> {
    if path == from {
        return Some(to.to_owned());
    }
    let rest = path.strip_prefix(from)?.strip_prefix('/')?;
    Some(format!("{to}/{rest}"))
}

pub(crate) fn copy_name(name: &str, n: u32, dir: bool) -> String {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !dir && !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    if n <= 1 {
        format!("{stem} copy{ext}")
    } else {
        format!("{stem} copy {n}{ext}")
    }
}

pub(crate) fn ignore_line(path: &str, dir: bool) -> String {
    let mut out = String::from("/");
    for c in path.chars() {
        if matches!(c, '\\' | '*' | '?' | '[') {
            out.push('\\');
        }
        out.push(c);
    }
    if out.ends_with(' ') {
        out.pop();
        out.push_str("\\ ");
    }
    if dir {
        out.push('/');
    }
    out
}

pub(crate) fn with_line(text: &str, line: &str) -> Option<String> {
    if text.lines().any(|l| l.trim_end() == line) {
        return None;
    }
    let mut out = text.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(line);
    out.push('\n');
    Some(out)
}

pub(crate) fn percent_encode(path: &[u8]) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path {
        let keep = b.is_ascii_alphanumeric() || b"-_.!~*'()/".contains(b);
        if keep {
            out.push(char::from(*b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

pub(crate) fn trash_info(path: &[u8], date: &str) -> String {
    format!(
        "[Trash Info]\nPath={}\nDeletionDate={date}\n",
        percent_encode(path)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_one_component() {
        assert_eq!(check_name("  a.rs "), Ok("a.rs"));
        assert_eq!(check_name("   "), Err(FsError::EmptyName));
        for bad in [".", "..", "a/b", "a\0"] {
            assert!(
                matches!(check_name(bad), Err(FsError::BadName(_))),
                "{bad:?}"
            );
        }
        assert_eq!((parent("a/b/c"), parent("c")), ("a/b", ""));
        assert_eq!((join("", "a"), join("d", "a")), ("a".into(), "d/a".into()));
        assert!(within("a/b", "a") && within("a", "a") && !within("ab", "a"));
    }

    #[test]
    fn a_rename_moves_the_path_and_everything_below() {
        assert_eq!(moved("a.rs", "a.rs", "b.rs").as_deref(), Some("b.rs"));
        assert_eq!(
            moved("src/x/y.rs", "src", "lib").as_deref(),
            Some("lib/x/y.rs")
        );
        assert_eq!(moved("srcx/y.rs", "src", "lib"), None, "a longer name");
        assert_eq!(moved("other", "src", "lib"), None);
    }

    #[test]
    fn copies_are_named_before_the_extension() {
        assert_eq!(copy_name("main.rs", 1, false), "main copy.rs");
        assert_eq!(copy_name("main.rs", 3, false), "main copy 3.rs");
        assert_eq!(copy_name(".env", 1, false), ".env copy");
        assert_eq!(copy_name("Makefile", 2, false), "Makefile copy 2");
        assert_eq!(copy_name("v1.2", 1, true), "v1.2 copy", "a folder");
    }

    #[test]
    fn the_ignore_line_is_added_once_with_its_newline() {
        for (path, dir, want) in [
            ("target", true, "/target/"),
            ("a/b.log", false, "/a/b.log"),
            ("[draft].md", false, "/\\[draft].md"),
            ("a*b?.txt", false, "/a\\*b\\?.txt"),
            ("back\\slash", false, "/back\\\\slash"),
            ("trail ", false, "/trail\\ "),
            ("dir ", true, "/dir\\ /"),
            ("in side", false, "/in side"),
            ("!x#", false, "/!x#"),
        ] {
            assert_eq!(ignore_line(path, dir), want, "{path:?}");
        }
        assert_eq!(with_line("", "/x"), Some("/x\n".into()));
        assert_eq!(with_line("a\n", "/x"), Some("a\n/x\n".into()));
        assert_eq!(
            with_line("a", "/x"),
            Some("a\n/x\n".into()),
            "newline added"
        );
        assert_eq!(with_line("a\n/x\nb\n", "/x"), None, "no duplicate");
        assert_eq!(with_line("/x  \n", "/x"), None, "trailing blanks");
        assert_eq!(with_line("/xy\n", "/x"), Some("/xy\n/x\n".into()));
    }

    #[test]
    fn trash_info_follows_the_freedesktop_spec() {
        assert_eq!(percent_encode(b"/home/a b/%x.rs"), "/home/a%20b/%25x.rs");
        assert_eq!(percent_encode("/é".as_bytes()), "/%C3%A9");
        assert_eq!(
            trash_info(b"/src/a b", "2026-10-16T12:30:00"),
            "[Trash Info]\nPath=/src/a%20b\nDeletionDate=2026-10-16T12:30:00\n"
        );
    }

    #[test]
    fn each_op_lists_the_directories_it_changed() {
        let s = |v: &[&str]| v.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
        let new = FsOp::NewFile {
            dir: "src".into(),
            name: "a".into(),
        };
        assert_eq!(new.dirs(), s(&["src"]));
        let ren = FsOp::Rename {
            from: "src/a".into(),
            name: "b".into(),
        };
        assert_eq!(ren.dirs(), s(&["src"]));
        let cut = FsOp::Paste {
            paths: vec!["a/x".into(), "b".into()],
            into: "c".into(),
            mode: ClipMode::Cut,
        };
        assert_eq!(cut.dirs(), s(&["", "a", "c"]));
        let copy = FsOp::Paste {
            paths: vec!["a/x".into()],
            into: "c".into(),
            mode: ClipMode::Copy,
        };
        assert_eq!(copy.dirs(), s(&["c"]));
        let ign = FsOp::Ignore {
            path: "d/e".into(),
            dir: false,
            file: IgnoreFile::GitIgnore,
        };
        assert_eq!(ign.dirs(), s(&["", "d"]));
        let del = FsOp::Delete { path: "top".into() };
        assert_eq!(del.dirs(), s(&[""]));
    }

    #[test]
    fn refusals_say_what_and_where() {
        assert_eq!(FsError::Exists("a".into()).to_string(), "a already exists");
        assert_eq!(FsError::EmptyName.to_string(), "the name is empty");
        assert!(FsError::NoTrash("x".into()).to_string().contains("trash"));
        for e in [
            FsError::BadName("..".into()),
            FsError::Missing("m".into()),
            FsError::Outside("o".into()),
            FsError::IntoItself("i".into()),
            FsError::NoIgnoreFile("n".into()),
            FsError::Died,
            FsError::Io("io".into()),
        ] {
            assert!(!e.to_string().is_empty());
        }
    }
}
