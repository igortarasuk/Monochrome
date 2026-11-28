use super::parse;
use crate::linear::testserver::fixture;

#[test]
fn the_structured_choice_is_read_from_a_real_claude_reply() {
    assert_eq!(
        parse(&fixture("claude_classify.json")),
        Some(("general".to_owned(), vec!["update".to_owned()]))
    );
}

#[test]
fn a_reply_without_structured_output_sets_nothing() {
    let mut reply: serde_json::Value =
        serde_json::from_slice(&fixture("claude_classify.json")).unwrap();
    reply.as_object_mut().unwrap().remove("structured_output");
    assert_eq!(parse(&serde_json::to_vec(&reply).unwrap()), None);
}

#[test]
fn classification_runs_claude_only_with_the_profiles_absolute_config_dir() {
    use std::os::unix::fs::PermissionsExt;
    let bin = tempfile::tempdir().unwrap();
    let fake = bin.path().join("claude");
    std::fs::write(
        &fake,
        "#!/bin/sh\ncat >/dev/null\nprintf '{\"structured_output\":{\"project\":\"%s\",\"tags\":[]}}' \"$CLAUDE_CONFIG_DIR\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path_env = bin.path().as_os_str().to_owned();
    let profile = tempfile::tempdir().unwrap();
    let dir = profile.path().display().to_string();
    let runner = crate::harness::claude::one_shot(&path_env, profile.path()).unwrap();
    let got = super::Claude {
        runner,
        cwd: bin.path().to_owned(),
    }
    .classify("t", "d", std::slice::from_ref(&dir), &[]);
    assert_eq!(got, Some((dir, Vec::new())));
    let relative = std::path::Path::new("Users/dev/.claude-work");
    assert!(crate::harness::claude::one_shot(&path_env, relative).is_none());
}
