use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use mono_git::run::Git;

use super::super::file::inside;
use super::super::model::explorer_ops::{
    ClipMode, FsDone, FsError, FsOp, IgnoreFile, check_name, copy_name, ignore_line, join, parent,
    trash_info, with_line, within,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashPlace {
    pub dir: Option<PathBuf>,
    pub date: String,
}

pub fn trash_place(
    xdg_data_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
    now: time::OffsetDateTime,
) -> TrashPlace {
    let base = xdg_data_home
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|h| Path::new(h).join(".local/share")));
    let date = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    );
    TrashPlace {
        dir: base.map(|d| d.join("Trash")),
        date,
    }
}

fn io(path: &str, e: &std::io::Error) -> FsError {
    match e.kind() {
        ErrorKind::NotFound => FsError::Missing(path.to_owned()),
        ErrorKind::AlreadyExists => FsError::Exists(path.to_owned()),
        _ => FsError::Io(format!("{path}: {e}")),
    }
}

fn abs(root: &Path, rel: &str) -> Result<PathBuf, FsError> {
    if rel.is_empty() {
        return Ok(root.to_owned());
    }
    if !inside(rel) {
        return Err(FsError::Outside(rel.to_owned()));
    }
    Ok(root.join(rel))
}

fn exists(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    let meta = src.symlink_metadata()?;
    if meta.file_type().is_symlink() {
        std::os::unix::fs::symlink(fs::read_link(src)?, dst)
    } else if meta.is_dir() {
        fs::create_dir(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_tree(&entry.path(), &dst.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(src, dst).map(drop)
    }
}

fn free_copy(root: &Path, dir: &str, rel: &str, is_dir: bool) -> Result<String, FsError> {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    for n in 1..1000 {
        let to = join(dir, &copy_name(name, n, is_dir));
        if !exists(&abs(root, &to)?) {
            return Ok(to);
        }
    }
    Err(FsError::Exists(join(dir, &copy_name(name, 1, is_dir))))
}

pub fn run(root: &Path, git: &Git, op: &FsOp, trash: &TrashPlace) -> Result<FsDone, FsError> {
    match op {
        FsOp::NewFile { dir, name } | FsOp::NewFolder { dir, name } => {
            let file = matches!(op, FsOp::NewFile { .. });
            let rel = join(dir, check_name(name)?);
            let path = abs(root, &rel)?;
            if !abs(root, dir)?.is_dir() {
                return Err(FsError::Missing(dir.clone()));
            }
            let made = if file {
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .map(drop)
            } else {
                fs::create_dir(&path)
            };
            made.map_err(|e| io(&rel, &e))?;
            Ok(FsDone {
                made: Some(rel),
                open: file,
            })
        }
        FsOp::Rename { from, name } => {
            let to = join(parent(from), check_name(name)?);
            let (src, dst) = (abs(root, from)?, abs(root, &to)?);
            if !exists(&src) {
                return Err(FsError::Missing(from.clone()));
            }
            if to != *from {
                if exists(&dst) {
                    return Err(FsError::Exists(to));
                }
                fs::rename(&src, &dst).map_err(|e| io(from, &e))?;
            }
            Ok(FsDone {
                made: Some(to),
                open: false,
            })
        }
        FsOp::Duplicate { path } => {
            let src = abs(root, path)?;
            let meta = src.symlink_metadata().map_err(|e| io(path, &e))?;
            let to = free_copy(root, parent(path), path, meta.is_dir())?;
            copy_tree(&src, &abs(root, &to)?).map_err(|e| io(&to, &e))?;
            Ok(FsDone {
                made: Some(to),
                open: false,
            })
        }
        FsOp::Paste { paths, into, mode } => paste(root, paths, into, *mode),
        FsOp::Trash { path } => to_trash(root, path, trash),
        FsOp::Delete { path } => {
            let p = abs(root, path)?;
            let meta = p.symlink_metadata().map_err(|e| io(path, &e))?;
            if meta.is_dir() {
                fs::remove_dir_all(&p)
            } else {
                fs::remove_file(&p)
            }
            .map_err(|e| io(path, &e))?;
            Ok(FsDone::default())
        }
        FsOp::Ignore { path, dir, file } => {
            abs(root, path)?;
            let target = match file {
                IgnoreFile::GitIgnore => root.join(".gitignore"),
                IgnoreFile::Exclude => {
                    let file = exclude_file(git, root)?;
                    if let Some(info) = file.parent() {
                        fs::create_dir_all(info).map_err(|e| io(".git/info", &e))?;
                    }
                    file
                }
            };
            append_line(&target, &ignore_line(path, *dir))?;
            Ok(FsDone::default())
        }
    }
}

fn exclude_file(git: &Git, root: &Path) -> Result<PathBuf, FsError> {
    let argv = ["rev-parse", "--git-path", "info/exclude"];
    let out = git
        .run(root, &argv, Duration::from_secs(10))
        .map_err(|e| FsError::NoIgnoreFile(e.to_string()))?;
    let text = String::from_utf8(out.stdout)
        .map_err(|_| FsError::NoIgnoreFile("its path is not UTF-8".into()))?;
    let path = text.trim_end_matches(['\n', '\r']);
    if path.is_empty() {
        return Err(FsError::NoIgnoreFile("git named no path".into()));
    }
    Ok(root.join(path))
}

fn append_line(target: &Path, line: &str) -> Result<(), FsError> {
    let shown = target.display().to_string();
    let mut text = String::new();
    match fs::File::open(target) {
        Ok(mut f) => {
            f.read_to_string(&mut text).map_err(|e| io(&shown, &e))?;
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(io(&shown, &e)),
    }
    let Some(new) = with_line(&text, line) else {
        return Ok(());
    };
    fs::File::create(target)
        .and_then(|mut f| f.write_all(new.as_bytes()))
        .map_err(|e| io(&shown, &e))
}

fn paste(root: &Path, paths: &[String], into: &str, mode: ClipMode) -> Result<FsDone, FsError> {
    let dir = abs(root, into)?;
    if !dir.is_dir() {
        return Err(FsError::Missing(into.to_owned()));
    }
    let mut last = None;
    for (n, path) in paths.iter().enumerate() {
        match paste_one(root, path, into, mode) {
            Ok(to) => last = Some(to),
            // Paths already moved stay moved; say how many so the editor can follow.
            Err(e) if mode == ClipMode::Cut && n > 0 => {
                return Err(FsError::Partway {
                    moved: n,
                    cause: Box::new(e),
                });
            }
            Err(e) => return Err(e),
        }
    }
    Ok(FsDone {
        made: last,
        open: false,
    })
}

fn paste_one(root: &Path, path: &str, into: &str, mode: ClipMode) -> Result<String, FsError> {
    let src = abs(root, path)?;
    let meta = src.symlink_metadata().map_err(|e| io(path, &e))?;
    let name = path.rsplit('/').next().unwrap_or(path);
    if meta.is_dir() && within(into, path) {
        return Err(FsError::IntoItself(path.to_owned()));
    }
    let mut to = join(into, name);
    match mode {
        ClipMode::Cut if to == *path => {}
        ClipMode::Cut => {
            if exists(&abs(root, &to)?) {
                return Err(FsError::Exists(to));
            }
            fs::rename(&src, abs(root, &to)?).map_err(|e| io(path, &e))?;
        }
        ClipMode::Copy => {
            if exists(&abs(root, &to)?) {
                to = free_copy(root, into, path, meta.is_dir())?;
            }
            copy_tree(&src, &abs(root, &to)?).map_err(|e| io(&to, &e))?;
        }
    }
    Ok(to)
}

fn to_trash(root: &Path, rel: &str, place: &TrashPlace) -> Result<FsDone, FsError> {
    let src = abs(root, rel)?;
    if !exists(&src) {
        return Err(FsError::Missing(rel.to_owned()));
    }
    let Some(trash) = &place.dir else {
        return Err(FsError::NoTrash("no home directory".into()));
    };
    let (files, info) = (trash.join("files"), trash.join("info"));
    for d in [&files, &info] {
        fs::create_dir_all(d).map_err(|e| FsError::NoTrash(format!("{}: {e}", d.display())))?;
    }
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let absolute = std::path::absolute(&src).unwrap_or(src.clone());
    let text = trash_info(absolute.as_os_str().as_bytes(), &place.date);
    for n in 1..1000 {
        let stored = if n == 1 {
            name.to_owned()
        } else {
            format!("{name}.{n}")
        };
        let info_path = info.join(format!("{stored}.trashinfo"));
        let reserved = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&info_path);
        let mut f = match reserved {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(FsError::NoTrash(format!("{}: {e}", info_path.display()))),
        };
        let dst = files.join(&stored);
        let moved = if exists(&dst) {
            Err(std::io::Error::from(ErrorKind::AlreadyExists))
        } else {
            f.write_all(text.as_bytes())
                .and_then(|()| fs::rename(&src, &dst))
        };
        match moved {
            Ok(()) => return Ok(FsDone::default()),
            Err(e) => {
                drop(fs::remove_file(&info_path));
                if e.kind() == ErrorKind::AlreadyExists {
                    continue;
                }
                return Err(if e.kind() == ErrorKind::CrossesDevices {
                    FsError::NoTrash("it is on another file system than the trash".into())
                } else {
                    io(rel, &e)
                });
            }
        }
    }
    Err(FsError::NoTrash(
        "too many files of that name in the trash".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("src/inner")).unwrap();
        for (p, text) in [("src/a.rs", "a"), ("src/inner/b.rs", "b"), ("top.txt", "t")] {
            fs::File::create(d.path().join(p))
                .and_then(|mut f| f.write_all(text.as_bytes()))
                .unwrap();
        }
        d
    }

    fn text(p: &Path) -> String {
        let mut s = String::new();
        fs::File::open(p).unwrap().read_to_string(&mut s).unwrap();
        s
    }

    fn git() -> Git {
        crate::testing::isolated_git(std::path::Path::new("/nonexistent"))
    }

    fn nowhere() -> TrashPlace {
        TrashPlace {
            dir: None,
            date: "2026-10-16T12:00:00".into(),
        }
    }

    fn s(v: &str) -> String {
        v.to_owned()
    }

    #[test]
    fn new_file_and_folder_are_made_once() {
        let d = tree();
        let root = d.path();
        let op = FsOp::NewFile {
            dir: s("src"),
            name: s(" c.rs "),
        };
        let done = run(root, &git(), &op, &nowhere()).unwrap();
        assert_eq!((done.made.as_deref(), done.open), (Some("src/c.rs"), true));
        assert!(root.join("src/c.rs").is_file());
        assert_eq!(
            run(root, &git(), &op, &nowhere()),
            Err(FsError::Exists(s("src/c.rs")))
        );
        let folder = FsOp::NewFolder {
            dir: s(""),
            name: s("docs"),
        };
        assert_eq!(
            run(root, &git(), &folder, &nowhere())
                .unwrap()
                .made
                .as_deref(),
            Some("docs")
        );
        assert!(root.join("docs").is_dir());
        let bad = FsOp::NewFile {
            dir: s(""),
            name: s("a/b"),
        };
        assert!(matches!(
            run(root, &git(), &bad, &nowhere()),
            Err(FsError::BadName(_))
        ));
        let gone = FsOp::NewFile {
            dir: s("nope"),
            name: s("x"),
        };
        assert_eq!(
            run(root, &git(), &gone, &nowhere()),
            Err(FsError::Missing(s("nope")))
        );
        let out = FsOp::NewFile {
            dir: s("../x"),
            name: s("y"),
        };
        assert!(matches!(
            run(root, &git(), &out, &nowhere()),
            Err(FsError::Outside(_))
        ));
    }

    #[test]
    fn rename_refuses_to_overwrite() {
        let d = tree();
        let root = d.path();
        let op = |from: &str, name: &str| FsOp::Rename {
            from: s(from),
            name: s(name),
        };
        let done = run(root, &git(), &op("src/a.rs", "z.rs"), &nowhere()).unwrap();
        assert_eq!(done.made.as_deref(), Some("src/z.rs"));
        assert_eq!(text(&root.join("src/z.rs")), "a");
        assert!(!root.join("src/a.rs").exists());
        assert_eq!(
            run(root, &git(), &op("src/z.rs", "inner"), &nowhere()),
            Err(FsError::Exists(s("src/inner")))
        );
        assert_eq!(
            run(root, &git(), &op("src/gone", "x"), &nowhere()),
            Err(FsError::Missing(s("src/gone")))
        );
        assert!(
            run(root, &git(), &op("src/z.rs", "z.rs"), &nowhere()).is_ok(),
            "same name"
        );
    }

    #[test]
    fn duplicate_copies_beside_with_a_free_name() {
        let d = tree();
        let root = d.path();
        let dup = |p: &str| FsOp::Duplicate { path: s(p) };
        assert_eq!(
            run(root, &git(), &dup("src/a.rs"), &nowhere())
                .unwrap()
                .made
                .as_deref(),
            Some("src/a copy.rs")
        );
        assert_eq!(
            run(root, &git(), &dup("src/a.rs"), &nowhere())
                .unwrap()
                .made
                .as_deref(),
            Some("src/a copy 2.rs")
        );
        assert_eq!(text(&root.join("src/a copy 2.rs")), "a");
        let done = run(root, &git(), &dup("src/inner"), &nowhere()).unwrap();
        assert_eq!(done.made.as_deref(), Some("src/inner copy"));
        assert_eq!(
            text(&root.join("src/inner copy/b.rs")),
            "b",
            "a whole folder"
        );
        std::os::unix::fs::symlink("a.rs", root.join("src/link")).unwrap();
        run(root, &git(), &dup("src/link"), &nowhere()).unwrap();
        assert_eq!(
            fs::read_link(root.join("src/link copy")).unwrap(),
            Path::new("a.rs")
        );
    }

    #[test]
    fn a_cut_that_fails_after_moving_some_paths_says_how_many_moved() {
        let d = tree();
        let root = d.path();
        let cut = |paths: &[&str]| FsOp::Paste {
            paths: paths.iter().map(|p| s(p)).collect(),
            into: s("src"),
            mode: ClipMode::Cut,
        };
        // top.txt moves into src, then src/a.rs exists there already.
        fs::write(root.join("src/dup.txt"), "x").unwrap();
        fs::write(root.join("dup.txt"), "y").unwrap();
        let r = run(root, &git(), &cut(&["top.txt", "dup.txt"]), &nowhere());
        assert_eq!(
            r,
            Err(FsError::Partway {
                moved: 1,
                cause: Box::new(FsError::Exists(s("src/dup.txt"))),
            })
        );
        assert!(root.join("src/top.txt").exists() && !root.join("top.txt").exists());
        assert_eq!(r.unwrap_err().to_string(), "src/dup.txt already exists");
    }

    #[test]
    fn paste_moves_after_cut_and_copies_after_copy() {
        let d = tree();
        let root = d.path();
        let paste = |paths: &[&str], into: &str, mode| FsOp::Paste {
            paths: paths.iter().map(|p| s(p)).collect(),
            into: s(into),
            mode,
        };
        run(
            root,
            &git(),
            &paste(&["top.txt"], "src", ClipMode::Copy),
            &nowhere(),
        )
        .unwrap();
        assert_eq!(text(&root.join("src/top.txt")), "t");
        assert!(root.join("top.txt").exists());
        let again = run(
            root,
            &git(),
            &paste(&["top.txt"], "", ClipMode::Copy),
            &nowhere(),
        )
        .unwrap();
        assert_eq!(again.made.as_deref(), Some("top copy.txt"));
        let moved = run(
            root,
            &git(),
            &paste(&["src/a.rs"], "", ClipMode::Cut),
            &nowhere(),
        )
        .unwrap();
        assert_eq!(moved.made.as_deref(), Some("a.rs"));
        assert!(root.join("a.rs").exists() && !root.join("src/a.rs").exists());
        assert_eq!(
            run(
                root,
                &git(),
                &paste(&["top.txt"], "src", ClipMode::Cut),
                &nowhere()
            ),
            Err(FsError::Exists(s("src/top.txt")))
        );
        for mode in [ClipMode::Cut, ClipMode::Copy] {
            assert_eq!(
                run(
                    root,
                    &git(),
                    &paste(&["src"], "src/inner", mode),
                    &nowhere()
                ),
                Err(FsError::IntoItself(s("src")))
            );
        }
        assert!(
            run(
                root,
                &git(),
                &paste(&["src"], "", ClipMode::Cut),
                &nowhere()
            )
            .is_ok()
        );
        assert!(root.join("src/inner/b.rs").exists());
        assert_eq!(
            run(
                root,
                &git(),
                &paste(&["x"], "nope", ClipMode::Copy),
                &nowhere()
            ),
            Err(FsError::Missing(s("nope")))
        );
    }

    #[test]
    fn trash_moves_the_file_and_writes_its_trashinfo() {
        let d = tree();
        let home = tempfile::tempdir().unwrap();
        let root = d.path();
        let place = TrashPlace {
            dir: Some(home.path().join("Trash")),
            date: s("2026-10-16T12:30:00"),
        };
        let op = FsOp::Trash { path: s("top.txt") };
        run(root, &git(), &op, &place).unwrap();
        let trash = home.path().join("Trash");
        assert!(!root.join("top.txt").exists());
        assert_eq!(text(&trash.join("files/top.txt")), "t");
        let info = text(&trash.join("info/top.txt.trashinfo"));
        let want = std::path::absolute(root.join("top.txt")).unwrap();
        assert_eq!(
            info,
            format!(
                "[Trash Info]\nPath={}\nDeletionDate=2026-10-16T12:30:00\n",
                want.display()
            )
        );
        fs::File::create(root.join("top.txt")).unwrap();
        run(root, &git(), &op, &place).unwrap();
        assert!(trash.join("files/top.txt.2").exists());
        assert!(trash.join("info/top.txt.2.trashinfo").exists());
        assert_eq!(
            run(root, &git(), &op, &place),
            Err(FsError::Missing(s("top.txt")))
        );
        fs::File::create(root.join("top.txt")).unwrap();
        assert!(matches!(
            run(root, &git(), &op, &nowhere()),
            Err(FsError::NoTrash(_))
        ));
    }

    #[test]
    fn delete_removes_files_and_folders() {
        let d = tree();
        let root = d.path();
        run(root, &git(), &FsOp::Delete { path: s("src") }, &nowhere()).unwrap();
        assert!(!root.join("src").exists());
        run(
            root,
            &git(),
            &FsOp::Delete { path: s("top.txt") },
            &nowhere(),
        )
        .unwrap();
        assert!(!root.join("top.txt").exists());
        assert_eq!(
            run(
                root,
                &git(),
                &FsOp::Delete { path: s("top.txt") },
                &nowhere()
            ),
            Err(FsError::Missing(s("top.txt")))
        );
    }

    #[test]
    fn ignore_appends_one_line_and_creates_the_file() {
        let d = tree();
        let root = d.path();
        let op = |path: &str, dir, file| FsOp::Ignore {
            path: s(path),
            dir,
            file,
        };
        fs::File::create(root.join(".gitignore"))
            .and_then(|mut f| f.write_all(b"target"))
            .unwrap();
        let ign = op("src/inner", true, IgnoreFile::GitIgnore);
        run(root, &git(), &ign, &nowhere()).unwrap();
        run(root, &git(), &ign, &nowhere()).unwrap();
        assert_eq!(text(&root.join(".gitignore")), "target\n/src/inner/\n");
        let ex = op("top.txt", false, IgnoreFile::Exclude);
        assert!(matches!(
            run(root, &git(), &ex, &nowhere()),
            Err(FsError::NoIgnoreFile(_))
        ));
    }

    #[test]
    fn exclude_goes_where_git_reads_it_in_a_linked_worktree_too() {
        let d = crate::testing::temp_repo();
        let repo = d.path().join("repo");
        let home = d.path().join("home");
        let git = crate::testing::isolated_git(&home);
        let ex = |path: &str| FsOp::Ignore {
            path: s(path),
            dir: false,
            file: IgnoreFile::Exclude,
        };
        run(&repo, &git, &ex("new.txt"), &nowhere()).unwrap();
        let exclude = repo.join(".git/info/exclude");
        assert!(text(&exclude).ends_with("/new.txt\n"), "{}", text(&exclude));
        let wt = d.path().join("wt");
        let wt_arg = wt.display().to_string();
        let argv = ["worktree", "add", "-q", wt_arg.as_str(), "feat"];
        git.run(&repo, &argv, Duration::from_secs(30)).unwrap();
        assert!(wt.join(".git").is_file());
        run(&wt, &git, &ex("other.txt"), &nowhere()).unwrap();
        assert!(text(&exclude).ends_with("/new.txt\n/other.txt\n"));
        let seen = git
            .run(&wt, &["check-ignore", "other.txt"], Duration::from_secs(10))
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&seen.stdout).trim(), "other.txt");
    }

    #[test]
    fn the_trash_is_under_the_xdg_data_home_and_stamped_locally() {
        use std::ffi::OsStr;
        let now = time::macros::datetime!(2026-10-16 09:05:07 +03:00);
        let p = trash_place(Some(OsStr::new("/d")), Some(OsStr::new("/h")), now);
        assert_eq!(p.dir, Some(PathBuf::from("/d/Trash")));
        assert_eq!(p.date, "2026-10-16T09:05:07");
        let p = trash_place(Some(OsStr::new("")), Some(OsStr::new("/h")), now);
        assert_eq!(p.dir, Some(PathBuf::from("/h/.local/share/Trash")));
        assert_eq!(trash_place(None, None, now).dir, None);
    }

    fn mode(p: &Path, bits: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p, fs::Permissions::from_mode(bits)).unwrap();
    }

    fn fails(root: &Path, op: &FsOp, place: &TrashPlace) -> FsError {
        run(root, &git(), op, place).unwrap_err()
    }

    #[test]
    fn a_failing_file_system_is_a_refusal_for_every_operation() {
        let d = tree();
        let root = d.path();
        let missing = |p: &str| FsOp::Duplicate { path: s(p) };
        assert_eq!(
            fails(root, &missing("ghost"), &nowhere()),
            FsError::Missing(s("ghost"))
        );
        let del = FsOp::Delete { path: s("ghost") };
        assert_eq!(fails(root, &del, &nowhere()), FsError::Missing(s("ghost")));
        let paste = |path: &str, into: &str, mode| FsOp::Paste {
            paths: vec![s(path)],
            into: s(into),
            mode,
        };
        let ghost = paste("ghost", "src", ClipMode::Copy);
        assert_eq!(
            fails(root, &ghost, &nowhere()),
            FsError::Missing(s("ghost"))
        );
        mode(&root.join("top.txt"), 0o000);
        assert!(matches!(
            fails(root, &missing("top.txt"), &nowhere()),
            FsError::Io(_)
        ));
        let copy = paste("top.txt", "src", ClipMode::Copy);
        assert!(matches!(fails(root, &copy, &nowhere()), FsError::Io(_)));
        mode(&root.join("top.txt"), 0o644);
        mode(&root.join("src"), 0o555);
        let rename = FsOp::Rename {
            from: s("src/a.rs"),
            name: s("z.rs"),
        };
        assert!(matches!(fails(root, &rename, &nowhere()), FsError::Io(_)));
        let cut = paste("top.txt", "src", ClipMode::Cut);
        assert!(matches!(fails(root, &cut, &nowhere()), FsError::Io(_)));
        mode(&root.join("src"), 0o755);
    }

    #[test]
    fn an_ignore_file_that_cannot_be_read_or_written_is_a_refusal() {
        let d = tree();
        let root = d.path();
        let ign = FsOp::Ignore {
            path: s("top.txt"),
            dir: false,
            file: IgnoreFile::GitIgnore,
        };
        fs::create_dir(root.join(".gitignore")).unwrap();
        assert!(matches!(fails(root, &ign, &nowhere()), FsError::Io(_)));
        fs::remove_dir(root.join(".gitignore")).unwrap();
        fs::write(root.join(".gitignore"), "target\n").unwrap();
        mode(&root.join(".gitignore"), 0o444);
        assert!(matches!(fails(root, &ign, &nowhere()), FsError::Io(_)));
        mode(&root.join(".gitignore"), 0o644);
    }

    #[test]
    fn an_exclude_dir_blocked_by_a_file_is_a_refusal() {
        let d = crate::testing::temp_repo();
        let repo = d.path().join("repo");
        let git = crate::testing::isolated_git(&d.path().join("home"));
        let info = repo.join(".git/info");
        fs::remove_dir_all(&info).unwrap();
        fs::write(&info, "in the way").unwrap();
        let op = FsOp::Ignore {
            path: s("new.txt"),
            dir: false,
            file: IgnoreFile::Exclude,
        };
        let err = run(&repo, &git, &op, &nowhere()).unwrap_err();
        assert_eq!(err, FsError::Exists(s(".git/info")));
    }

    #[test]
    fn a_delete_the_folder_forbids_and_an_exclude_path_that_is_not_text_are_refused() {
        let d = tree();
        let root = d.path();
        mode(&root.join("src"), 0o555);
        let del = FsOp::Delete {
            path: s("src/a.rs"),
        };
        assert!(matches!(fails(root, &del, &nowhere()), FsError::Io(_)));
        mode(&root.join("src"), 0o755);
        let script = root.join("fake-git");
        fs::write(&script, "#!/bin/sh\nprintf '\\377'\n").unwrap();
        mode(&script, 0o755);
        let bad = Git::new(script);
        let ign = FsOp::Ignore {
            path: s("top.txt"),
            dir: false,
            file: IgnoreFile::Exclude,
        };
        let err = run(root, &bad, &ign, &nowhere()).unwrap_err();
        assert_eq!(err, FsError::NoIgnoreFile("its path is not UTF-8".into()));
    }

    #[test]
    fn a_trash_that_cannot_be_made_is_a_refusal() {
        let d = tree();
        let root = d.path();
        fs::write(root.join("blocker"), "x").unwrap();
        let place = TrashPlace {
            dir: Some(root.join("blocker/Trash")),
            date: s("2026-10-16T12:00:00"),
        };
        let op = FsOp::Trash { path: s("top.txt") };
        assert!(matches!(fails(root, &op, &place), FsError::NoTrash(_)));
    }
}
