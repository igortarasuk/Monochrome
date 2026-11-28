use super::*;

#[test]
fn a_message_is_filed_under_its_session_project_and_worktree() {
    let (s, r) = (SessionId::new(), RepoId::new());
    let c = context(
        Some(s),
        Some(r),
        Some(Path::new("/w/acme-wt")),
        Path::new("/w/acme"),
    );
    assert_eq!(c.session, Some(s.0.to_string()));
    assert_eq!(c.repo, Some(r.0.to_string()));
    assert_eq!(c.cwd.as_deref(), Some("/w/acme-wt"));
    let bare = context(None, None, None, Path::new("/w/acme"));
    assert_eq!((bare.session, bare.repo), (None, None));
    assert_eq!(bare.cwd.as_deref(), Some("/w/acme"));
}
