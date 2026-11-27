use super::*;
use crate::transcript::fixture;

#[test]
fn fixture_cases() {
    let cases = fixture::cases("command_label");
    for case in &cases {
        let input = &case["input"];
        let cwd = input["cwd"].as_str().unwrap_or("");
        let got = display_command(input["command"].as_str().unwrap(), Path::new(cwd));
        assert_eq!(got, case["expected"].as_str().unwrap(), "{}", case["name"]);
    }
    assert_eq!(cases.len(), 8);
}

#[test]
fn split_cd_forms() {
    assert_eq!(split_cd("cd /a && ls"), Some(("/a", "ls")));
    assert_eq!(split_cd("  cd '/a b';ls"), Some(("/a b", "ls")));
    assert_eq!(split_cd("cd /a&&ls"), Some(("/a", "ls")));
    assert_eq!(split_cd("cd /a &&   "), None);
    assert_eq!(split_cd("cd /a"), None);
    assert_eq!(split_cd("cdx /a && ls"), None);
    assert_eq!(split_cd("cd \"/a && ls"), None);
    assert_eq!(split_cd("ls"), None);
    assert_eq!(split_cd("cd"), None);
}

#[test]
fn trim_dir_keeps_a_lone_root() {
    assert_eq!(trim_dir("/a/b//"), "/a/b");
    assert_eq!(trim_dir("/"), "/");
    assert_eq!(trim_dir(""), "");
}

#[test]
fn tilde_needs_a_path_after_it() {
    assert!(tilde_matches("~/acme", "/home/a/acme"));
    assert!(!tilde_matches("~/acme", "/home/a/other"));
    assert!(!tilde_matches("~/", "/home/a"));
    assert!(!tilde_matches("/x", "/x"));
}

#[test]
fn same_dir_is_symmetric_and_ignores_slashes() {
    assert!(same_dir("/a/b/", "/a/b"));
    assert!(same_dir("/h/acme", "~/acme"));
    assert!(same_dir("~/acme", "/h/acme"));
    assert!(!same_dir("/a", "/b"));
}

#[test]
fn empty_project_strips_nothing() {
    assert_eq!(display_command("cd / && ls", Path::new("")), "cd / && ls");
}

#[test]
fn root_project_strips_a_root_cd() {
    assert_eq!(display_command("cd / && ls", Path::new("/")), "ls");
}
