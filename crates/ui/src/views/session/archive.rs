use std::path::Path;

use mono_agents::audit::sources::Context;
use mono_core::domain::{RepoId, SessionId};

pub(super) fn context(
    session: Option<SessionId>,
    repo: Option<RepoId>,
    cwd: Option<&Path>,
    root: &Path,
) -> Context {
    Context {
        session: session.map(|s| s.0.to_string()),
        repo: repo.map(|r| r.0.to_string()),
        cwd: Some(cwd.unwrap_or(root).display().to_string()),
    }
}

#[cfg(test)]
mod tests {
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
}
