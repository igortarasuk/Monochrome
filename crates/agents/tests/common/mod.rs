#![allow(dead_code, clippy::unwrap_used)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use std::sync::Arc;

use mono_agents::forge::{Error, Forge, Runner, RunnerFor, ToolRunner};
use mono_git::run::Git;

static SERIAL: Mutex<()> = Mutex::new(());

pub(crate) fn serial() -> MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) const GITLAB_URL: &str = "https://gitlab.example.com/acme/widget.git";
pub(crate) const GITHUB_URL: &str = "git@github.com:acme/widget.git";

pub(crate) fn fixture(name: &str) -> String {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/forge/");
    std::fs::read_to_string(format!("{dir}{name}")).unwrap_or_else(|e| panic!("{e}"))
}

pub(crate) fn isolated_git(home: &Path) -> Git {
    let mut git = Git::locate()
        .unwrap_or_else(|e| panic!("git on PATH: {e}"))
        .with_env("HOME", home)
        .with_env("XDG_CONFIG_HOME", home)
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_EDITOR", "true")
        .with_env("GIT_CONFIG_COUNT", "1")
        .with_env("GIT_CONFIG_KEY_0", "commit.gpgsign")
        .with_env("GIT_CONFIG_VALUE_0", "false");
    for (k, v) in [
        ("GIT_AUTHOR_NAME", "Acme Dev"),
        ("GIT_AUTHOR_EMAIL", "dev@example.com"),
        ("GIT_COMMITTER_NAME", "Acme Dev"),
        ("GIT_COMMITTER_EMAIL", "dev@example.com"),
    ] {
        git = git.with_env(k, v);
    }
    git
}

pub(crate) fn g(git: &Git, dir: &Path, argv: &[&str]) -> String {
    let out = git
        .raw(dir, argv, Duration::from_secs(60))
        .unwrap_or_else(|e| panic!("{e}"));
    String::from_utf8(out.stdout)
        .unwrap_or_else(|e| panic!("{e}"))
        .trim()
        .to_owned()
}

pub(crate) struct World {
    pub(crate) _home: tempfile::TempDir,
    pub(crate) root: tempfile::TempDir,
    pub(crate) git: Git,
    pub(crate) work: PathBuf,
    pub(crate) bare: PathBuf,
}

impl World {
    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }
}

pub(crate) fn world(url: &str) -> World {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let git = isolated_git(home.path());
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let bare = root.path().join("origin.git");
    let work = root.path().join("work");
    std::fs::create_dir_all(&bare).unwrap_or_else(|e| panic!("{e}"));
    std::fs::create_dir_all(&work).unwrap_or_else(|e| panic!("{e}"));
    g(&git, &bare, &["init", "-q", "--bare", "-b", "main"]);
    g(&git, &work, &["init", "-q", "-b", "main"]);
    std::fs::write(work.join("a.txt"), "base\n").unwrap_or_else(|e| panic!("{e}"));
    g(&git, &work, &["add", "-A"]);
    g(&git, &work, &["commit", "-q", "-m", "base"]);
    g(&git, &work, &["remote", "add", "origin", url]);
    let key = format!("url.{}.pushInsteadOf", bare.display());
    g(&git, &work, &["config", &key, url]);
    g(&git, &work, &["push", "-q", "origin", "main"]);
    World {
        _home: home,
        root,
        git,
        work,
        bare,
    }
}

pub(crate) fn fake_tool(dir: &Path, name: &str, noun: &str, list: &Path, log: &Path) -> PathBuf {
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\n\
         case \"$1 $2\" in\n\
         '{noun} list') cat '{list}' ;;\n\
         '{noun} create') echo 'https://example.com/created' ;;\n\
         *) echo \"unexpected $*\" >&2; exit 2 ;;\nesac\n",
        log = log.display(),
        list = list.display(),
    );
    install(dir, name, &script)
}

pub(crate) fn install(dir: &Path, name: &str, script: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, script).unwrap_or_else(|e| panic!("{e}"));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .unwrap_or_else(|e| panic!("{e}"));
    path
}

pub(crate) fn runners(glab: Option<PathBuf>, gh: Option<PathBuf>) -> RunnerFor {
    Arc::new(move |forge| {
        let (name, path) = match forge {
            Forge::GitLab => ("glab", glab.clone()),
            Forge::GitHub => ("gh", gh.clone()),
        };
        let path = path.ok_or(Error::MissingTool(name))?;
        Ok(Box::new(ToolRunner::new(name, path)) as Box<dyn Runner>)
    })
}
