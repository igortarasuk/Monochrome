use std::path::{Path, PathBuf};

use super::*;

fn issues(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|s| (*s).to_owned()).collect()
}

fn snap(head: HeadState) -> Snapshot {
    Snapshot {
        generation: 0,
        head,
        staged: vec![],
        unstaged: vec![],
        untracked: vec![],
        conflicted: vec![],
        ahead: 0,
        behind: 0,
        upstream_gone: false,
        upstream: None,
        stamps: std::collections::BTreeMap::default(),
    }
}

fn on(name: &str) -> HeadState {
    HeadState::OnBranch { name: name.into() }
}

fn policy(direct: bool) -> Policy {
    Policy {
        default_branch: "main".into(),
        direct_commits_allowed: direct,
        remote: None,
    }
}

#[test]
fn issue_ids_are_team_dash_number() {
    for (id, ok) in [
        ("ENG-1", true),
        ("DEV7-2355", true),
        ("eng-1", false),
        ("ENG-", false),
        ("-1", false),
        ("ENG1", false),
        ("ENG-1x", false),
        ("7ENG-1", false),
        ("ENG-1 --flag", false),
        ("", false),
    ] {
        assert_eq!(is_issue_id(id), ok, "{id}");
    }
}

#[test]
fn the_title_leads_with_the_issue_ids() {
    assert_eq!(
        title_with_ids(&issues(&["ENG-1"]), " fix the flag "),
        "[ENG-1] fix the flag"
    );
    assert_eq!(
        title_with_ids(&issues(&["ENG-1", "ENG-2"]), "fix"),
        "[ENG-1][ENG-2] fix"
    );
    assert_eq!(title_with_ids(&[], "fix"), "fix");
}

#[test]
fn the_body_ends_with_a_refs_line() {
    let ids = issues(&["ENG-1", "ENG-2"]);
    assert_eq!(body_with_refs("why\n", &ids), "why\n\nRefs: ENG-1, ENG-2");
    assert_eq!(body_with_refs("", &ids), "Refs: ENG-1, ENG-2");
    assert_eq!(body_with_refs(" why ", &[]), "why");
}

#[test]
fn a_name_in_argv_is_not_an_option_and_has_no_whitespace() {
    for (name, ok) in [
        ("main", true),
        ("release/1.2", true),
        ("", false),
        ("-d", false),
        ("a b", false),
        ("a\nb", false),
    ] {
        assert_eq!(check_name("base branch", name).is_ok(), ok, "{name:?}");
    }
}

#[test]
fn the_commit_count_is_a_number_or_nothing() {
    assert_eq!(parse_count(b"3\n"), Some(3));
    assert_eq!(parse_count(b" 0 "), Some(0));
    assert_eq!(parse_count(b""), None);
    assert_eq!(parse_count(b"x"), None);
}

#[test]
fn a_feature_branch_is_offered_create_mr() {
    let s = snap(on("eng-1-x"));
    assert!(refusal(&s, &policy(false)).is_none());
    assert!(refusal(&s, &policy(true)).is_none());
}

#[test]
fn each_refusal_names_its_cause() {
    let main = snap(on("main"));
    assert!(matches!(
        refusal(&main, &policy(false)),
        Some(Error::DefaultBranch(b)) if b == "main"
    ));
    assert!(refusal(&main, &policy(true)).is_none());
    let detached = snap(HeadState::Detached {
        commit: "abc".into(),
    });
    assert!(matches!(
        refusal(&detached, &policy(false)),
        Some(Error::NotOffered(HeadState::Detached { .. }))
    ));
    let merging = snap(HeadState::Merging {
        into: "main".into(),
    });
    assert!(matches!(
        refusal(&merging, &policy(false)),
        Some(Error::NotOffered(HeadState::Merging { .. }))
    ));
}

#[test]
fn a_commit_count_git_does_not_print_as_a_number_is_invalid() {
    let echo = Git::new(PathBuf::from("/bin/echo"));
    let err = commits_ahead(&echo, Path::new("."), "origin", "main").unwrap_err();
    assert!(
        matches!(
            err,
            Error::Invalid {
                what: "commit count",
                ..
            }
        ),
        "{err}"
    );
}
