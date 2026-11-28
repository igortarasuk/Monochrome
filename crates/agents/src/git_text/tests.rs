use std::path::PathBuf;
use std::time::Duration;

use super::*;
use crate::harness::fake::FakeHarness;

const SECRET: &str = "AKIAIOSFODNN7EXAMPLE";

fn git() -> Git {
    Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
        .with_env("GIT_AUTHOR_NAME", "a")
        .with_env("GIT_AUTHOR_EMAIL", "a@b")
        .with_env("GIT_COMMITTER_NAME", "a")
        .with_env("GIT_COMMITTER_EMAIL", "a@b")
}

struct Rig {
    _dir: tempfile::TempDir,
    work: PathBuf,
    git: Git,
}

impl Rig {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bare = dir.path().join("origin.git");
        let work = dir.path().join("work");
        let git = git();
        std::fs::create_dir_all(&bare).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        let r = Self {
            _dir: dir,
            work,
            git,
        };
        r.at(&bare, &["init", "-q", "--bare", "-b", "main"]);
        r.run(&["init", "-q", "-b", "main"]);
        r.run(&["remote", "add", "origin", bare.to_str().unwrap()]);
        r.write("a", "base\n");
        r.run(&["add", "-A"]);
        r.run(&["commit", "-q", "-m", "base"]);
        r.run(&["push", "-q", "-u", "origin", "main"]);
        r
    }

    fn at(&self, dir: &Path, argv: &[&str]) {
        self.git
            .raw(dir, argv, Duration::from_secs(30))
            .unwrap_or_else(|e| panic!("{e}"));
    }

    fn run(&self, argv: &[&str]) {
        self.at(&self.work, argv);
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.work.join(file), text).unwrap();
    }
}

fn answer(text: &str) -> String {
    serde_json::json!({
        "type": "result", "subtype": "success", "is_error": false,
        "result": text, "session_id": "id_0001", "total_cost_usd": 0.0
    })
    .to_string()
}

fn spec<'a>(h: &'a FakeHarness, git: &'a Git, cwd: &'a Path) -> PassSpec<'a> {
    PassSpec {
        harness: h,
        git,
        cwd,
        project: cwd,
        session: mono_core::domain::SessionId::new(),
        conversation: "6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e5f".into(),
        model: Some("claude-sonnet-5-5".into()),
        profile: None,
        mcp_config: PathBuf::new(),
        path_env: std::ffi::OsStr::new(""),
        rules: Rules::builtin(),
    }
}

#[test]
fn a_reply_with_unclosed_braces_before_the_json_still_parses() {
    for noise in [
        "{",
        "{{",
        "a { b { c ",
        "x }{ y {",
        "use {a, b} and { then ",
    ] {
        let raw = format!("{noise}{{\"subject\": \"Ok\"}}");
        assert_eq!(parse_commit(&raw).as_deref(), Some("Ok"), "{raw}");
        let mr = format!("{noise}{{\"title\": \"T\", \"body\": \"B\"}}");
        assert_eq!(parse_mr(&mr), Some(("T".into(), "B".into())), "{mr}");
    }
}

#[test]
fn a_commit_message_is_subject_and_body_from_the_json() {
    let raw = "Sure: {\"subject\": \"Fix the login.\", \"body\": [\"- one\", \"- two\"]}";
    assert_eq!(
        parse_commit(raw).as_deref(),
        Some("Fix the login\n\n- one\n- two")
    );
    let bare = "{\"message\": \"Add b\", \"body\": \"\"}";
    assert_eq!(parse_commit(bare).as_deref(), Some("Add b"));
    let long = format!("{{\"subject\": \"{}\"}}", "x".repeat(80));
    assert_eq!(parse_commit(&long).unwrap().len(), 72);
    assert_eq!(parse_commit("no json here"), None);
    assert_eq!(parse_commit("{\"subject\": \"\"}"), None);
    assert_eq!(
        parse_commit("a { brace, then {\"subject\": \"Real\"}").as_deref(),
        Some("Real")
    );
}

#[test]
fn a_merge_request_text_needs_a_title() {
    let raw = "{\"title\": \"Add login\\nmore\", \"body\": \"## Summary\\n- x\"}";
    assert_eq!(
        parse_mr(raw),
        Some(("Add login".to_owned(), "## Summary\n- x".to_owned()))
    );
    assert_eq!(parse_mr("{\"body\": \"only\"}"), None);
}

#[test]
fn long_sections_are_cut_with_a_mark() {
    assert_eq!(limit("abc", 3), "abc");
    assert_eq!(limit("abcd", 3), "abc\n\n[truncated]");
}

#[test]
fn the_staged_context_is_only_what_is_staged() {
    let r = Rig::new();
    assert!(staged(&r.git, &r.work).is_err(), "nothing staged");
    r.write("a", "changed\n");
    r.write("b", "new\n");
    r.run(&["add", "b"]);
    let s = staged(&r.git, &r.work).unwrap();
    assert_eq!(s.branch.as_deref(), Some("main"));
    assert!(s.summary.contains('b') && !s.patch.contains("changed"));
}

#[test]
fn the_range_is_the_branch_against_the_remote_default() {
    let r = Rig::new();
    r.run(&["switch", "-q", "-c", "feat"]);
    assert!(range(&r.git, &r.work, "main").is_err(), "no commits yet");
    r.write("b", "new\n");
    r.run(&["add", "b"]);
    r.run(&["commit", "-q", "-m", "add b"]);
    let g = range(&r.git, &r.work, "main").unwrap();
    assert_eq!((g.base.as_str(), g.head.as_str()), ("main", "feat"));
    assert_eq!(g.commits.trim(), "add b");
    assert!(g.patch.contains("+new"));
}

#[test]
fn the_commit_message_is_asked_of_a_fork_of_the_same_session_with_the_diff_masked() {
    let r = Rig::new();
    r.write("b", &format!("key = {SECRET}\n"));
    r.run(&["add", "b"]);
    let h = FakeHarness::replay(vec![answer("{\"subject\": \"Add b\", \"body\": \"\"}")]);
    let said = fork_commit_message(&spec(&h, &r.git, &r.work));
    assert_eq!(said.as_deref(), Ok("Add b"));
    let spawned = h.spawned.lock().unwrap().clone();
    assert_eq!(
        spawned[0].resume.as_deref(),
        Some("6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e5f")
    );
    assert!(spawned[0].fork && spawned[0].throwaway);
    assert_eq!(spawned[0].model.as_deref(), Some("claude-sonnet-5-5"));
    let sent = h.sent.lock().unwrap().join("\n");
    assert!(sent.contains("Staged patch:"), "{sent}");
    assert!(!sent.contains(SECRET), "the diff is masked before it goes");
}

#[test]
fn an_unusable_answer_is_an_error_with_what_the_model_said() {
    let r = Rig::new();
    r.write("b", "new\n");
    r.run(&["add", "b"]);
    let h = FakeHarness::replay(vec![answer("I cannot do that")]);
    let err = fork_commit_message(&spec(&h, &r.git, &r.work)).unwrap_err();
    assert!(err.contains("Model replied: I cannot do that"), "{err}");
    let h = FakeHarness::replay(Vec::new());
    assert!(fork_commit_message(&spec(&h, &r.git, &r.work)).is_err());
}

#[test]
fn the_merge_request_text_is_asked_of_the_fork_from_the_branch_range() {
    let r = Rig::new();
    r.run(&["switch", "-q", "-c", "feat"]);
    r.write("b", "new\n");
    r.run(&["add", "b"]);
    r.run(&["commit", "-q", "-m", "add b"]);
    let h = FakeHarness::replay(vec![answer(
        "{\"title\": \"Add b\", \"body\": \"## Summary\\n- b\"}",
    )]);
    let said = fork_mr_text(&spec(&h, &r.git, &r.work), "main");
    assert_eq!(said, Ok(("Add b".into(), "## Summary\n- b".into())));
    let sent = h.sent.lock().unwrap().join("\n");
    assert!(sent.contains("Head branch: feat") && sent.contains("add b"));
}

#[test]
fn a_patch_is_cut_to_a_window_before_masking_and_a_secret_on_the_cut_is_masked() {
    let line = "+ unchanged context line of a long patch\n";
    let pad = line.repeat(40_000 / line.len());
    let secret = ["AKIA", "FAKEFAKEFAKE0123"].concat();
    let patch = format!("{pad}+the key {secret}\n{}", line.repeat(20_000));
    let at = patch.find(&secret).unwrap();
    assert!(
        at < 40_000 && at + secret.len() > 40_000,
        "straddles the cut"
    );
    assert!(window(&patch, 40_000).len() <= 160_000);
    assert!(window(&patch, 40_000).ends_with("patch"));
    let out = masked_section(Rules::builtin(), &patch, 40_000);
    assert!(!out.contains("FAKEFAKE"), "no part of the secret");
    assert!(out.ends_with("\n\n[truncated]"));
    assert!(units(&out) <= 40_000 + "\n\n[truncated]".len());
    let short = masked_section(Rules::builtin(), &format!("+key {secret}\n"), 40_000);
    assert_eq!(short, format!("+key {}\n", "*".repeat(32)));
}
