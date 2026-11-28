use std::path::{Path, PathBuf};

use nix::unistd::{AccessFlags, access};

use super::Caller;

const SHELLS: &[&str] = &[
    "sh", "bash", "zsh", "fish", "dash", "ash", "ksh", "mksh", "csh", "tcsh", "busybox", "eval",
    "watch", "awk", "gawk", "mawk", "nawk",
];

const RUNNERS: &[&str] = &[
    "env",
    "xargs",
    "nohup",
    "timeout",
    "nice",
    "ionice",
    "setsid",
    "stdbuf",
    "chroot",
    "sudo",
    "doas",
    "su",
    "script",
    "expect",
    "strace",
    "gdb",
    "make",
    "cargo",
    "npm",
    "npx",
    "node",
    "deno",
    "bun",
    "perl",
    "ruby",
    "php",
    "lua",
    "luajit",
    "tclsh",
    "sed",
    "find",
    "git",
    "ssh",
    "tar",
    "rsync",
    "flock",
    "unshare",
    "systemd-run",
    "vim",
    "less",
    "docker",
];

const SCRATCH: &[&str] = &["/tmp", "/var/tmp", "/dev/shm"];

pub(crate) const RESERVED_VARS: &[&str] = &[
    "PATH",
    "HOME",
    "ENV",
    "BASH_ENV",
    "SHELLOPTS",
    "PS4",
    "IFS",
    "CDPATH",
    "PERL5OPT",
    "PERL5LIB",
    "PYTHONSTARTUP",
    "PYTHONPATH",
    "PYTHONHOME",
    "NODE_OPTIONS",
    "RUBYOPT",
    "GCONV_PATH",
    "GLIBC_TUNABLES",
    "LC_ALL",
    "TMPDIR",
    "TERM",
];

fn is_runner(name: &str) -> bool {
    SHELLS.contains(&name) || RUNNERS.contains(&name) || name.starts_with("python")
}

const INTERPRETERS: &[&str] = &[
    "perl", "ruby", "node", "deno", "bun", "php", "tclsh", "expect", "script", "flock", "su",
    "make",
];

const FAMILIES: &[&str] = &["python", "lua"];

const INLINE_LONG: &[&str] = &["--eval", "--exec", "--print", "-exec"];

fn interpreter(name: &str) -> Option<&'static str> {
    let listed = INTERPRETERS.iter().find(|i| **i == name);
    listed
        .or_else(|| FAMILIES.iter().find(|f| name.starts_with(**f)))
        .copied()
}

fn is_inline_flag(word: &str) -> bool {
    let long = word.split('=').next().unwrap_or(word);
    if INLINE_LONG.contains(&long) {
        return true;
    }
    let Some(cluster) = word.strip_prefix('-') else {
        return false;
    };
    cluster
        .bytes()
        .take_while(u8::is_ascii_alphabetic)
        .any(|b| b"ceEprRB".contains(&b))
}

fn is_split_flag(word: &str) -> bool {
    word.starts_with("--split-string")
        || word.strip_prefix('-').is_some_and(|c| {
            !c.starts_with('-')
                && c.bytes()
                    .take_while(u8::is_ascii_alphabetic)
                    .any(|b| b == b'S')
        })
}

fn names(token: &str) -> impl Iterator<Item = &str> {
    let after = token.split_once('=').map(|(_, v)| v);
    [Some(token), after]
        .into_iter()
        .flatten()
        .map(|t| t.rsplit('/').next().unwrap_or(t))
}

pub(crate) fn shell_word(argv: &[String]) -> Option<&'static str> {
    let tokens: Vec<&str> = argv
        .iter()
        .flat_map(|w| w.split_ascii_whitespace())
        .collect();
    for (i, token) in tokens.iter().enumerate() {
        let rest = &tokens[i + 1..];
        for name in names(token) {
            if let Some(shell) = SHELLS.iter().find(|s| **s == name) {
                return Some(shell);
            }
            if let Some(entry) = interpreter(name)
                && rest.iter().any(|w| is_inline_flag(w))
            {
                return Some(entry);
            }
            if name == "env" && rest.iter().any(|w| is_split_flag(w)) {
                return Some("env");
            }
        }
    }
    None
}

fn writable(path: &Path) -> bool {
    access(path, AccessFlags::W_OK).is_ok()
}

pub(crate) fn cardless_path(
    binary: &Path,
    caller: &Caller,
    home: Option<&Path>,
) -> Option<PathBuf> {
    let real = std::fs::canonicalize(binary).ok()?;
    let names = [binary.file_name(), real.file_name()];
    if names
        .iter()
        .any(|n| n.and_then(|n| n.to_str()).is_none_or(is_runner))
    {
        return None;
    }
    let roots = caller
        .cwd
        .as_deref()
        .into_iter()
        .chain(home)
        .chain(SCRATCH.iter().map(Path::new));
    for root in roots {
        let canon = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_owned());
        if binary.starts_with(root) || real.starts_with(&canon) {
            return None;
        }
    }
    (!real.ancestors().any(writable)).then_some(real)
}

pub(crate) fn check_env_var(name: &str, base: &[(String, String)]) -> Result<(), &'static str> {
    let mut bytes = name.bytes();
    let first = bytes
        .next()
        .is_some_and(|b| b.is_ascii_uppercase() || b == b'_');
    let rest = bytes.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    if !first || !rest || name.len() > 128 {
        return Err("`env_var` must match ^[A-Z_][A-Z0-9_]*$");
    }
    if name.starts_with("LD_") || name.starts_with("DYLD_") {
        return Err("`env_var` must not be a loader variable");
    }
    if RESERVED_VARS.contains(&name) {
        return Err("`env_var` is reserved");
    }
    if base.iter().any(|(k, _)| k == name) {
        return Err("`env_var` would replace a base variable");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use super::*;

    fn caller(cwd: Option<&str>) -> Caller {
        Caller {
            cwd: cwd.map(PathBuf::from),
            ..Caller::default()
        }
    }

    #[test]
    fn cardless_runs_are_for_fixed_system_programs_only() {
        let dir = tempfile::tempdir().unwrap();
        let tool = dir.path().join("acme-tool");
        std::fs::write(&tool, "#!/bin/sh\ntrue\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let none = caller(None);
        let table: [(&Path, &Caller, Option<&str>, bool, &str); 9] = [
            (
                Path::new("/usr/bin/true"),
                &none,
                None,
                true,
                "system binary",
            ),
            (
                Path::new("/usr/bin/true"),
                &none,
                Some("/usr"),
                false,
                "under HOME",
            ),
            (
                Path::new("/usr/bin/true"),
                &caller(Some("/usr/bin")),
                None,
                false,
                "under repo",
            ),
            (Path::new("/bin/sh"), &none, None, false, "a shell"),
            (Path::new("/usr/bin/env"), &none, None, false, "env"),
            (tool.as_path(), &none, None, false, "scratch and writable"),
            (
                Path::new("/usr/bin/acme-missing"),
                &none,
                None,
                false,
                "missing",
            ),
            (Path::new("/usr/bin/xargs"), &none, None, false, "xargs"),
            (
                Path::new("/usr/bin/git"),
                &none,
                None,
                false,
                "git aliases run a shell",
            ),
        ];
        for (path, who, home, want, why) in table {
            let got = cardless_path(path, who, home.map(Path::new)).is_some();
            assert_eq!(got, want, "{why}: {}", path.display());
        }
    }

    #[test]
    fn a_cardless_run_is_given_the_canonical_path_it_was_checked_at() {
        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let link = dir.path().join("acme-true");
        std::os::unix::fs::symlink("/usr/bin/true", &link).unwrap();
        let real = std::fs::canonicalize("/usr/bin/true").unwrap();
        let got = cardless_path(&link, &caller(None), None);
        assert_eq!(got.as_deref(), Some(real.as_path()));
        assert_ne!(got.as_deref(), Some(link.as_path()));
    }

    #[test]
    fn runner_names_include_every_python() {
        let more = [
            "git",
            "ssh",
            "tar",
            "rsync",
            "watch",
            "flock",
            "unshare",
            "systemd-run",
            "vim",
            "less",
            "docker",
        ];
        for name in ["python", "python3", "python3.12", "perl", "busybox", "make"]
            .into_iter()
            .chain(more)
        {
            assert!(is_runner(name), "{name}");
        }
        assert!(!is_runner("printenv"));
        assert!(writable(tempfile::tempdir().unwrap().path()));
        assert!(!writable(Path::new("/usr/bin")));
    }

    #[test]
    fn shell_word_finds_shells_eval_and_inline_interpreters() {
        let table: &[(&[&str], Option<&str>)] = &[
            (&["sh", "-c", "true"], Some("sh")),
            (&["bash", "-c", "env"], Some("bash")),
            (&["env", "-i", "bash", "-c", "env"], Some("bash")),
            (&["timeout", "5", "sh"], Some("sh")),
            (&["/usr/bin/python3", "-c", "print(1)"], Some("python")),
            (&["python3.12", "-Ic", "x"], Some("python")),
            (&["python3", "script.py"], None),
            (&["perl", "-E", "say"], Some("perl")),
            (&["ruby", "-e", "x"], Some("ruby")),
            (&["node", "--eval", "x"], Some("node")),
            (&["node", "--eval=x"], Some("node")),
            (&["node", "--print=process.env"], Some("node")),
            (&["bun", "--eval=x"], Some("bun")),
            (&["node", "--version"], None),
            (&["node", "-p", "process.env"], Some("node")),
            (&["php", "-r", "x"], Some("php")),
            (&["php", "-R", "x"], Some("php")),
            (&["php", "-B", "x"], Some("php")),
            (&["php", "-f", "x.php"], None),
            (&["luajit", "-e", "x"], Some("lua")),
            (&["deno", "eval", "x"], Some("eval")),
            (&["xargs", "eval"], Some("eval")),
            (&["busybox", "ash"], Some("busybox")),
            (&["env", "-S", "sh -c 'printenv T'"], Some("env")),
            (&["/usr/bin/time", "sh -c 'printenv T'"], Some("sh")),
            (&["taskset", "-c", "0", "bash -c x"], Some("bash")),
            (&["env", "-S", "printenv T"], Some("env")),
            (&["env", "--split-string=printenv T"], Some("env")),
            (&["env", "-u", "HOME", "printenv"], None),
            (
                &["script", "-qc", "printenv T", "/dev/null"],
                Some("script"),
            ),
            (&["script", "out.log"], None),
            (&["watch", "printenv T"], Some("watch")),
            (&["flock", "f", "-c", "printenv T"], Some("flock")),
            (&["flock", "f", "true"], None),
            (&["su", "-c", "printenv T"], Some("su")),
            (&["su", "acme"], None),
            (&["make", "--eval=x:;printenv T"], Some("make")),
            (&["make", "target"], None),
            (&["expect", "-c", "x"], Some("expect")),
            (&["expect", "run.exp"], None),
            (&["awk", "BEGIN{print ENVIRON[\"T\"]}"], Some("awk")),
            (&["gawk", "x"], Some("gawk")),
            (&["mawk", "x"], Some("mawk")),
            (&["nawk", "x"], Some("nawk")),
            (&["git", "log"], None),
            (&["grep", "-c", "x"], None),
            (&["curl", "--eval"], None),
            (
                &["ansible-vault", "view", "group_vars/all/vault.yaml"],
                None,
            ),
        ];
        for (argv, want) in table {
            let argv: Vec<String> = argv.iter().map(|w| (*w).to_owned()).collect();
            assert_eq!(shell_word(&argv), *want, "{argv:?}");
        }
        assert_eq!(shell_word(&[]), None);
    }

    #[test]
    fn an_agent_chosen_name_is_reported_as_its_table_entry() {
        let argv = vec!["python_token=hunter2-fake-2026".to_owned(), "-c".into()];
        assert_eq!(shell_word(&argv), Some("python"));
        let lua = vec!["luaHUNTER2".to_owned(), "-e".into()];
        assert_eq!(shell_word(&lua), Some("lua"));
    }

    #[test]
    fn inline_flags_are_long_names_or_short_clusters() {
        let yes = [
            "-c",
            "-e",
            "-E",
            "-ne",
            "-p",
            "-r",
            "-R",
            "-B",
            "-cprint(1)",
            "-e=x",
            "--eval",
            "--eval=x",
            "-exec",
        ];
        for yes in yes {
            assert!(is_inline_flag(yes), "{yes}");
        }
        for no in ["-", "--", "-u", "-m", "-V", "--verbose", "x", "--execute"] {
            assert!(!is_inline_flag(no), "{no}");
        }
        for yes in ["-S", "-iS", "--split-string", "--split-string=x"] {
            assert!(is_split_flag(yes), "{yes}");
        }
        for no in ["-i", "-u", "--unset=S", "S"] {
            assert!(!is_split_flag(no), "{no}");
        }
        assert_eq!(interpreter("python"), Some("python"));
        assert_eq!(interpreter("lua5.4"), Some("lua"));
        assert_eq!(interpreter("grep"), None);
        let found: Vec<&str> = names("--shell=/bin/zsh").collect();
        assert_eq!(found, ["zsh", "zsh"]);
        let found: Vec<&str> = names("--shell=bash").collect();
        assert_eq!(found, ["--shell=bash", "bash"]);
    }

    #[test]
    fn env_var_names_follow_the_rule() {
        assert_eq!(check_env_var("ACME_TOKEN", &[]), Ok(()));
        assert_eq!(check_env_var("_A1", &[]), Ok(()));
        for bad in ["", "acme", "1A", "A-B", "A B", "Ä"] {
            assert!(check_env_var(bad, &[]).is_err(), "{bad:?}");
        }
        for loader in ["LD_PRELOAD", "LD_LIBRARY_PATH", "DYLD_INSERT_LIBRARIES"] {
            assert!(check_env_var(loader, &[]).is_err(), "{loader}");
        }
        let base = vec![("ACME_BASE".to_owned(), "x".to_owned())];
        assert!(check_env_var("ACME_BASE", &base).is_err());
    }

    #[test]
    fn each_reserved_variable_is_refused() {
        assert_eq!(RESERVED_VARS.len(), 20);
        for name in RESERVED_VARS {
            assert_eq!(
                check_env_var(name, &[]),
                Err("`env_var` is reserved"),
                "{name}"
            );
        }
    }
}
