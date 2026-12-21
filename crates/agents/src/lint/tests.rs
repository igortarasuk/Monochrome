use std::path::Path;

use mono_core::settings::{Scope, Setting, Settings};
use mono_core::store::Store;

use super::fixtures::{GOVULNCHECK_FINDINGS, TFLINT_FINDINGS};
use super::*;

fn touch(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn applies_to(tool: Tool, root: &Path) -> bool {
    applies(tool, root, &modules::walk(root))
}

#[test]
fn parse_dispatches_by_tool() {
    let found = parse(
        Tool::Tflint,
        TFLINT_FINDINGS,
        Path::new("/r"),
        Path::new(""),
    )
    .unwrap();
    assert_eq!(found.len(), 3);
    let vulns = parse(
        Tool::Govulncheck,
        GOVULNCHECK_FINDINGS,
        Path::new("/r"),
        Path::new(""),
    )
    .unwrap();
    assert!(vulns.iter().all(|d| d.tool == Tool::Govulncheck) && !vulns.is_empty());
}

#[test]
fn parse_problems_are_redacted_and_short() {
    let e = parse_error(
        Tool::Tflint,
        format!("see https://u:secret@example.com/{}", "x".repeat(500)),
    );
    let Error::Parse { tool, message } = e else {
        panic!("expected a parse error");
    };
    assert_eq!(tool, "tflint");
    assert!(!message.contains("secret"));
    assert!(message.chars().count() <= 200);
}

#[test]
fn repo_paths_drop_a_leading_dot_and_take_the_module_prefix() {
    assert_eq!(repo_path(Path::new(""), "./a.go"), Path::new("a.go"));
    assert_eq!(
        repo_path(Path::new("svc"), "a/b.go"),
        Path::new("svc/a/b.go")
    );
}

#[test]
fn every_tool_is_enabled_by_default_and_a_repo_can_turn_one_off() {
    let settings = Settings::new(Store::open_in_memory().unwrap());
    assert_eq!(enabled(&settings, &Scope::Global).unwrap(), Tool::ALL);
    let off = Setting::LintTflint.parse("false").unwrap();
    settings
        .write(&Scope::Global, Setting::LintTflint, &off)
        .unwrap();
    assert_eq!(
        enabled(&settings, &Scope::Global).unwrap()[0],
        Tool::AnsibleLint
    );
}

#[test]
fn a_repo_value_overrides_the_global_one() {
    let settings = Settings::new(Store::open_in_memory().unwrap());
    let repo = mono_core::settings::RepositorySettings::register(
        &settings,
        Path::new("/src/acme"),
        "acme",
    )
    .unwrap()
    .id;
    let off = Setting::LintGovulncheck.parse("false").unwrap();
    settings
        .write(&Scope::Repo(repo), Setting::LintGovulncheck, &off)
        .unwrap();
    assert_eq!(enabled(&settings, &Scope::Repo(repo)).unwrap().len(), 3);
    assert_eq!(enabled(&settings, &Scope::Global).unwrap().len(), 4);
}

#[test]
fn tflint_applies_to_a_tree_with_tf_files() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!applies_to(Tool::Tflint, dir.path()));
    touch(dir.path(), "modules/net/main.tf", "");
    assert!(applies_to(Tool::Tflint, dir.path()));
    assert!(!applies_to(Tool::GolangciLint, dir.path()));
}

#[test]
fn ansible_applies_with_a_roles_directory_or_a_playbook() {
    let dir = tempfile::tempdir().unwrap();
    touch(dir.path(), "docker-compose.yml", "services: {}\n");
    assert!(!applies_to(Tool::AnsibleLint, dir.path()));
    touch(dir.path(), "site.yaml", "- hosts: all\n");
    assert!(applies_to(Tool::AnsibleLint, dir.path()));
    let roles = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(roles.path().join("roles/web")).unwrap();
    assert!(applies_to(Tool::AnsibleLint, roles.path()));
}

#[test]
fn go_tools_apply_with_a_module_below_the_root() {
    let dir = tempfile::tempdir().unwrap();
    touch(dir.path(), "svc/go.mod", "");
    assert!(applies_to(Tool::GolangciLint, dir.path()));
    assert!(applies_to(Tool::Govulncheck, dir.path()));
}

#[test]
fn a_tool_reported_error_reads_on_one_line() {
    let e = reported(Tool::Tflint, "a\n\n b   c");
    assert_eq!(e.to_string(), "tflint reported: a b c");
}

#[test]
fn installed_lists_only_tools_with_an_executable_on_an_absolute_path() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    for (name, mode) in [("ansible-lint", 0o755), ("govulncheck", 0o644)] {
        let path = dir.path().join(name);
        std::fs::write(&path, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    let path = std::env::join_paths([dir.path()]).unwrap();
    assert_eq!(installed(&path), [Tool::AnsibleLint]);
    let relative = std::env::join_paths(["relative/bin"]).unwrap();
    assert!(installed(&relative).is_empty());
    assert!(installed(std::ffi::OsStr::new("")).is_empty());
}
