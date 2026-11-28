use super::*;

#[test]
fn ssh_and_https_remotes_of_one_project_read_alike() {
    let want = "git.example.org/group/widget";
    for url in [
        "git@git.example.org:group/widget.git",
        "ssh://git@Git.Example.org/group/widget.git",
        "https://git.example.org/group/widget",
        "https://user@git.example.org/group/widget.git/",
    ] {
        assert_eq!(normal_url(url), want, "{url}");
    }
}

#[test]
fn a_key_is_readable_and_stable_and_names_differ_by_identity() {
    let a = key("git.example.org/group/widget");
    assert_eq!(a, key("git.example.org/group/widget"));
    assert!(
        a.starts_with("widget-") && a.len() == "widget-".len() + HASH_HEX,
        "{a}"
    );
    assert_ne!(a, key("git.example.org/other/widget"));
    assert!(key("path:/tmp/a b").starts_with("a-b-"));
}
