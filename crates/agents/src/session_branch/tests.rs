use std::os::unix::fs::PermissionsExt;

use super::*;

const LOCAL: Duration = Duration::from_secs(30);

fn git() -> Git {
    Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
        .with_env("GIT_AUTHOR_NAME", "a")
        .with_env("GIT_AUTHOR_EMAIL", "a@b")
        .with_env("GIT_COMMITTER_NAME", "a")
        .with_env("GIT_COMMITTER_EMAIL", "a@b")
        .with_env("GIT_EDITOR", "true")
}

struct Rig {
    _dir: tempfile::TempDir,
    bare: PathBuf,
    work: PathBuf,
    git: Git,
}

impl Rig {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bare = dir.path().join("origin.git");
        let work = dir.path().join("work");
        let git = git();
        let at = |p: &Path, argv: &[&str]| {
            git.raw(p, argv, LOCAL).unwrap_or_else(|e| panic!("{e}"));
        };
        std::fs::create_dir_all(&bare).unwrap();
        at(&bare, &["init", "-q", "--bare", "-b", "main"]);
        std::fs::create_dir_all(&work).unwrap();
        at(&work, &["init", "-q", "-b", "main"]);
        at(&work, &["remote", "add", "origin", bare.to_str().unwrap()]);
        std::fs::write(work.join("a"), "base\n").unwrap();
        at(&work, &["add", "-A"]);
        at(&work, &["commit", "-q", "-m", "base"]);
        at(&work, &["push", "-q", "-u", "origin", "main"]);
        Self {
            _dir: dir,
            bare,
            work,
            git,
        }
    }

    fn run(&self, argv: &[&str]) -> String {
        let o = self
            .git
            .raw(&self.work, argv, LOCAL)
            .unwrap_or_else(|e| panic!("{e}"));
        String::from_utf8_lossy(&o.stdout).trim().to_owned()
    }

    fn commit(&self, file: &str, text: &str) {
        std::fs::write(self.work.join(file), text).unwrap();
        self.run(&["add", "-A"]);
        self.run(&["commit", "-q", "-m", text]);
    }

    fn request<'a>(&'a self, branch: &'a str, in_main: bool) -> Request<'a> {
        Request {
            cwd: &self.work,
            project: &self.work,
            branch: Some(branch),
            default: "main",
            remote: "origin",
            in_main,
        }
    }
}

fn named(n: &'static str) -> impl Fn() -> Option<String> {
    move || Some(n.to_owned())
}

fn merged_rig() -> Rig {
    let r = Rig::new();
    r.run(&["switch", "-q", "-c", "feat"]);
    r.commit("f", "work");
    r.run(&["push", "-q", "origin", "feat:main"]);
    r
}

#[test]
fn a_branch_not_in_the_default_is_kept() {
    let r = Rig::new();
    r.run(&["switch", "-q", "-c", "feat"]);
    r.commit("f", "work");
    let memo = FetchMemo::new();
    let out = check(
        &r.git,
        &memo,
        &r.request("feat", false),
        &named("next"),
        "mc/fb",
    )
    .unwrap();
    assert_eq!(out, Outcome::Keep);
    assert_eq!(r.run(&["branch", "--show-current"]), "feat");
}

#[test]
fn a_merged_branch_in_a_worktree_session_switches_to_a_new_one_from_the_fresh_default() {
    let r = merged_rig();
    let other = r.bare.parent().unwrap().join("other");
    r.git
        .raw(
            r.bare.parent().unwrap(),
            &["clone", "-q", r.bare.to_str().unwrap(), "other"],
            LOCAL,
        )
        .unwrap();
    std::fs::write(other.join("later"), "x\n").unwrap();
    for argv in [
        &["add", "-A"][..],
        &["commit", "-q", "-m", "later"],
        &["push", "-q", "origin", "main"],
    ] {
        r.git.raw(&other, argv, LOCAL).unwrap();
    }
    let memo = FetchMemo::new();
    let out = check(
        &r.git,
        &memo,
        &r.request("feat", false),
        &named("eng-1-next"),
        "mc/fb",
    )
    .unwrap();
    assert_eq!(out, Outcome::Switched("eng-1-next".into()));
    assert_eq!(r.run(&["branch", "--show-current"]), "eng-1-next");
    assert_eq!(
        r.run(&["rev-parse", "HEAD"]),
        r.run(&["rev-parse", "origin/main"]),
        "from the fresh origin/main"
    );
    let tracking = r
        .git
        .raw_any(
            &r.work,
            &["config", "--get", "branch.eng-1-next.remote"],
            LOCAL,
            None,
        )
        .unwrap();
    assert_eq!(tracking.status.code(), Some(1), "no tracking");
}

#[test]
fn a_main_checkout_with_a_dirty_tree_is_not_switched() {
    let r = merged_rig();
    std::fs::write(r.work.join("dirt"), "x\n").unwrap();
    let memo = FetchMemo::new();
    let out = check(
        &r.git,
        &memo,
        &r.request("feat", true),
        &named("next"),
        "mc/fb",
    )
    .unwrap();
    assert_eq!(out, Outcome::Dirty);
    assert_eq!(
        r.run(&["branch", "--show-current"]),
        "feat",
        "nothing switched"
    );
    std::fs::remove_file(r.work.join("dirt")).unwrap();
    let out = check(
        &r.git,
        &memo,
        &r.request("feat", true),
        &named("next"),
        "mc/fb",
    )
    .unwrap();
    assert_eq!(out, Outcome::Switched("next".into()));
}

#[test]
fn a_failed_name_falls_back_and_a_taken_name_gets_a_number() {
    let r = merged_rig();
    let memo = FetchMemo::new();
    r.run(&["branch", "mc/ab12cd34"]);
    let none = || None;
    let out = check(
        &r.git,
        &memo,
        &r.request("feat", false),
        &none,
        "mc/ab12cd34",
    )
    .unwrap();
    assert_eq!(out, Outcome::Switched("mc/ab12cd34-2".into()));
}

#[test]
fn the_fetch_is_quiet_and_cached_per_project() {
    let r = Rig::new();
    let memo = FetchMemo::new();
    let t = Instant::now();
    assert!(memo.due(&r.work, t));
    fetch(&r.git, &r.work, "origin", &memo, t).unwrap();
    assert!(!memo.due(&r.work, t + Duration::from_secs(5)));
    assert!(memo.due(&r.work, t + FETCH_EVERY));
    assert!(fetch(&r.git, &r.work, "nowhere", &memo, t + FETCH_EVERY).is_err());
}

#[test]
fn a_failed_fetch_pauses_as_long_as_the_start_fetch_and_a_success_clears_it() {
    let r = Rig::new();
    let memo = FetchMemo::new();
    let t = Instant::now();
    assert!(fetch(&r.git, &r.work, "nowhere", &memo, t).is_err());
    assert!(
        !memo.due(&r.work, t + FETCH_EVERY),
        "not on the next message"
    );
    let pause = mono_git::base::BACKOFF;
    let just_before = (t + pause).checked_sub(Duration::from_secs(1)).unwrap();
    assert!(!memo.due(&r.work, just_before));
    assert!(
        fetch(&r.git, &r.work, "nowhere", &memo, t + FETCH_EVERY).is_ok(),
        "skipped, nothing ran"
    );
    assert!(memo.due(&r.work, t + pause));
    fetch(&r.git, &r.work, "origin", &memo, t + pause).unwrap();
    assert!(
        memo.due(&r.work, t + pause + FETCH_EVERY),
        "the pause is gone"
    );
}

#[test]
fn a_detached_or_default_branch_is_not_checked() {
    let r = Rig::new();
    let memo = FetchMemo::new();
    let detached = Request {
        branch: None,
        ..r.request("x", false)
    };
    assert_eq!(
        check(&r.git, &memo, &detached, &named("n"), "f").unwrap(),
        Outcome::Keep
    );
    let on_default = r.request("main", false);
    assert_eq!(
        check(&r.git, &memo, &on_default, &named("n"), "f").unwrap(),
        Outcome::Keep
    );
}

#[test]
fn the_agent_is_told_the_branch_and_the_names_are_read_carefully() {
    assert_eq!(told("eng-1-x"), "now on branch eng-1-x");
    assert_eq!(
        parse_name("ENG-123-fix-login\n").as_deref(),
        Some("ENG-123-fix-login")
    );
    assert_eq!(
        parse_name("`feat/new-thing`").as_deref(),
        Some("feat/new-thing")
    );
    assert_eq!(
        parse_name("\n  \"quoted-name\"  \nmore").as_deref(),
        Some("quoted-name")
    );
    for bad in ["", "two words", "-lead", "a..b", "bad:name", "x//y", "dir/"] {
        assert_eq!(parse_name(bad), None, "{bad:?}");
    }
    assert!(name_prompt("fix login").contains("fix login"));
}

#[test]
fn a_refused_push_of_main_moves_the_commits_to_a_branch_and_resets_main() {
    let r = Rig::new();
    let hook = r.bare.join("hooks/pre-receive");
    std::fs::write(
        &hook,
        "#!/bin/sh\necho 'GitLab: You are not allowed to push code to protected branches on this project.' >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    r.commit("mine", "my work");
    let tip = r.run(&["rev-parse", "HEAD"]);
    let Err(mono_git::run::GitError::Failed { stderr, .. }) =
        r.git.raw(&r.work, &["push", "origin", "HEAD"], NETWORK)
    else {
        panic!("the hook refuses the push");
    };
    assert!(
        mono_git::ops::push_refused_by_server(&stderr, "main"),
        "{stderr}"
    );
    let name = rescue(&r.git, &r.work, &r.work, "task-x", "origin", "main", false).unwrap();
    assert_eq!(name, "task-x");
    assert_eq!(
        r.run(&["rev-parse", "main"]),
        tip,
        "main untouched until confirmed"
    );
    r.run(&["switch", "-q", "main"]);
    let again = rescue(&r.git, &r.work, &r.work, "task-x", "origin", "main", true).unwrap();
    assert_eq!(again, "task-x-2");
    assert_eq!(r.run(&["branch", "--show-current"]), "task-x-2");
    assert_eq!(
        r.run(&["rev-parse", "HEAD"]),
        tip,
        "the commits live on the branch"
    );
    assert_eq!(
        r.run(&["rev-parse", "main"]),
        r.run(&["rev-parse", "origin/main"]),
        "main is origin/main again"
    );
}

#[test]
fn the_naming_fork_is_the_same_session_and_model_and_a_bad_answer_is_none() {
    use crate::harness::fake::FakeHarness;
    let line = |text: &str| {
        serde_json::json!({
            "type": "result", "subtype": "success", "is_error": false,
            "result": text, "session_id": "id_0001", "total_cost_usd": 0.0
        })
        .to_string()
    };
    let dir = tempfile::tempdir().unwrap();
    let git = git();
    let ask = |answer: &str| {
        let h = FakeHarness::replay(vec![line(answer)]);
        let spec = crate::memory::gc::PassSpec {
            harness: &h,
            git: &git,
            cwd: dir.path(),
            project: dir.path(),
            session: mono_core::domain::SessionId::new(),
            conversation: "6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e5f".into(),
            model: Some("claude-sonnet-5-5".into()),
            profile: None,
            mcp_config: PathBuf::new(),
            path_env: std::ffi::OsStr::new(""),
            rules: mono_core::redact::Rules::builtin(),
        };
        let name = fork_name(&spec, "fix the login");
        let spawned = h.spawned.lock().unwrap().clone();
        (name, spawned)
    };
    let (name, spawned) = ask("eng-7-fix-login\n");
    assert_eq!(name.as_deref(), Some("eng-7-fix-login"));
    let s = &spawned[0];
    assert_eq!(
        s.resume.as_deref(),
        Some("6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e5f")
    );
    assert!(s.fork && s.throwaway, "a throwaway fork");
    assert_eq!(
        s.model.as_deref(),
        Some("claude-sonnet-5-5"),
        "the same model"
    );
    assert_eq!(ask("I would call it something nice").0, None, "not a name");
}

#[test]
fn a_branch_without_commits_of_its_own_is_never_merged() {
    let r = Rig::new();
    let memo = FetchMemo::new();
    r.run(&["switch", "-q", "-c", "fresh"]);
    assert!(!has_own_commits(&r.git, &r.work, "fresh"));
    assert_eq!(
        merged(&r.git, &r.work, "fresh", "origin", "main"),
        Merged::No
    );
    let out = check(
        &r.git,
        &memo,
        &r.request("fresh", false),
        &named("next"),
        "mc/fb",
    )
    .unwrap();
    assert_eq!(out, Outcome::Keep, "a fresh branch stays");
    let merged_rig = merged_rig();
    let m = FetchMemo::new();
    let out = check(
        &merged_rig.git,
        &m,
        &merged_rig.request("feat", false),
        &named("n2"),
        "mc/fb",
    )
    .unwrap();
    assert_eq!(out, Outcome::Switched("n2".into()));
    let again = check(
        &merged_rig.git,
        &m,
        &merged_rig.request("n2", false),
        &named("n3"),
        "mc/fb",
    )
    .unwrap();
    assert_eq!(again, Outcome::Keep, "right after a switch: not merged");
    assert!(has_own_commits(&merged_rig.git, &merged_rig.work, "feat"));
}

#[test]
fn a_tree_is_judged_clean_from_a_subdirectory_too() {
    let rig = Rig::new();
    let sub = rig.work.join("nested");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join("kept"), "x\n").unwrap();
    rig.run(&["add", "-A"]);
    rig.run(&["commit", "-q", "-m", "nested"]);
    assert!(tree_clean(&rig.git, &rig.work));
    assert!(
        tree_clean(&rig.git, &sub),
        "a subdirectory is still the repo"
    );
    std::fs::write(sub.join("kept"), "y\n").unwrap();
    assert!(!tree_clean(&rig.git, &sub));
}
