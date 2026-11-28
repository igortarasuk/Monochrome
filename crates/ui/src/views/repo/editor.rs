use std::ffi::OsStr;
use std::path::{Path, PathBuf};

const TERMINAL: [&str; 6] = ["vi", "vim", "nvim", "nano", "hx", "micro"];

fn is_terminal(program: &str, args: &[&str]) -> bool {
    let name = Path::new(program)
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or(program);
    TERMINAL.contains(&name)
        || (name.starts_with("emacs") && args.iter().any(|a| matches!(*a, "-nw" | "-t" | "--tty")))
}

pub(crate) const OPENER: &str = if cfg!(target_os = "macos") {
    "open"
} else {
    "xdg-open"
};

pub(crate) fn find_program(
    name: &str,
    path_var: Option<&OsStr>,
    is_exec: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if name.contains('/') {
        let p = PathBuf::from(name);
        return (p.is_absolute() && is_exec(&p)).then_some(p);
    }
    std::env::split_paths(path_var?)
        .map(|d| d.join(name))
        .find(|p| p.is_absolute() && is_exec(p))
}

pub(crate) fn dir_argv(
    command: &str,
    dir: &Path,
    path_var: Option<&OsStr>,
    is_exec: &dyn Fn(&Path) -> bool,
) -> Result<(PathBuf, Vec<String>), String> {
    let words =
        mono_core::settings::split_argv(command).map_err(|e| format!("editor {command:?}: {e}"))?;
    let Some((program, rest)) = words.split_first() else {
        return Err(format!("editor {command:?}: no program"));
    };
    let args: Vec<&str> = rest.iter().map(String::as_str).collect();
    if is_terminal(program, &args) {
        return Err(format!("terminal editor not supported yet: {command}"));
    }
    let binary = find_program(program, path_var, is_exec)
        .ok_or_else(|| format!("editor {command:?}: {program} not found"))?;
    let mut full = rest.to_vec();
    full.push(dir.display().to_string());
    Ok((binary, full))
}

pub(crate) fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub(crate) fn start_dir(
    command: &str,
    dir: &Path,
    path_var: Option<&OsStr>,
) -> Result<
    (
        String,
        std::thread::JoinHandle<Option<std::process::ExitStatus>>,
    ),
    String,
> {
    let (binary, args) = dir_argv(command, dir, path_var, &is_executable)?;
    let shown = format!("{} {}", binary.display(), args.join(" "));
    let reaper =
        mono_core::process::spawn_detached(&binary, &args).map_err(|e| format!("{shown}: {e}"))?;
    Ok((shown, reaper))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only<'a>(names: &'a [&'a str]) -> impl Fn(&Path) -> bool + 'a {
        move |p| {
            p.file_name()
                .and_then(OsStr::to_str)
                .is_some_and(|n| names.contains(&n))
        }
    }

    #[test]
    fn a_directory_opens_in_the_named_editor_by_argv() {
        let exec = only(&["code", "zed", "vim"]);
        let path = Some(OsStr::new("/opt/bin:/usr/bin"));
        let dir = Path::new("/src/acme corp");
        let (bin, args) = dir_argv("code -n", dir, path, &exec).unwrap();
        assert_eq!(bin, Path::new("/opt/bin/code"));
        assert_eq!(args, ["-n", "/src/acme corp"], "one argument, never split");
        let (bin, args) = dir_argv("'/x/my ed' --wait", dir, path, &only(&["my ed"])).unwrap();
        assert_eq!(
            (bin.as_path(), args[0].as_str()),
            (Path::new("/x/my ed"), "--wait")
        );
        assert!(
            dir_argv("nosuch", dir, path, &exec)
                .unwrap_err()
                .contains("not found")
        );
        assert!(
            dir_argv("vim", dir, path, &exec)
                .unwrap_err()
                .starts_with("terminal editor")
        );
        assert!(
            dir_argv("'open", dir, path, &exec)
                .unwrap_err()
                .contains("editor")
        );
        assert!(
            dir_argv("  ", dir, path, &exec)
                .unwrap_err()
                .contains("no program")
        );
        assert!(
            dir_argv("zed", dir, None, &exec).is_err(),
            "no PATH, no program"
        );
    }

    #[test]
    fn a_directory_editor_is_started_detached_and_reaped() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("argv");
        let script = d.path().join("fake-editor");
        crate::testing::put(
            &script,
            format!("#!/bin/sh\necho \"$@\" > '{}'\nexit 2\n", out.display()),
        );
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cmd = format!("{} --new", script.display());
        let (shown, reaper) = start_dir(&cmd, Path::new("/src/acme"), None).unwrap();
        assert!(shown.ends_with("--new /src/acme"), "{shown}");
        assert_eq!(reaper.join().unwrap().and_then(|s| s.code()), Some(2));
        assert_eq!(
            crate::testing::read(&out).unwrap().trim(),
            "--new /src/acme"
        );
        assert!(start_dir("/no/such/editor", Path::new("/x"), None).is_err());
        let broken = d.path().join("not-an-editor");
        crate::testing::put(&broken, [0u8, 1, 2, 3]);
        std::fs::set_permissions(&broken, std::fs::Permissions::from_mode(0o755)).unwrap();
        let started = start_dir(&broken.display().to_string(), Path::new("/x"), None);
        if cfg!(target_os = "macos") {
            let status = started.unwrap().1.join().unwrap();
            assert!(status.is_some_and(|s| !s.success()), "{status:?}");
        } else {
            let e = started.unwrap_err();
            assert!(e.starts_with(&broken.display().to_string()), "{e}");
        }
    }

    #[test]
    fn programs_are_found_by_absolute_path_or_over_path() {
        let exec = only(&["a"]);
        assert_eq!(
            find_program("a", Some(OsStr::new("/x:/y")), &exec),
            Some("/x/a".into())
        );
        assert_eq!(find_program("/z/a", None, &exec), Some("/z/a".into()));
        assert_eq!(find_program("b", Some(OsStr::new("/x")), &exec), None);
        assert_eq!(find_program("rel/a", None, &exec), None);
        assert_eq!(find_program("a", Some(OsStr::new("rel")), &exec), None);
    }

    #[test]
    fn executable_check_reads_metadata() {
        assert!(is_executable(Path::new("/bin/sh")));
        assert!(!is_executable(Path::new("/")));
        assert!(!is_executable(Path::new("/no/such/file")));
    }

    #[test]
    fn emacs_in_a_terminal_is_reported_and_gui_emacs_is_not() {
        let exec = only(&["emacs"]);
        let path = Some(OsStr::new("/opt/bin"));
        let e = dir_argv("emacs -nw", Path::new("/r"), path, &exec).unwrap_err();
        assert_eq!(e, "terminal editor not supported yet: emacs -nw");
        assert!(dir_argv("emacs", Path::new("/r"), path, &exec).is_ok());
    }
}
