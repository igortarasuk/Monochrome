use mono_git::ops;
use mono_git::read::ReadError;
use mono_git::run::GitError;
use mono_git::snapshot::SnapshotError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ErrorCard {
    pub title: String,
    pub argv: Option<String>,
    pub detail: String,
}

impl ErrorCard {
    pub(crate) fn plain(title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            argv: None,
            detail: detail.into(),
        }
    }

    pub(crate) fn git(title: impl Into<String>, e: &GitError) -> Self {
        let argv = |a: &[String]| Some(format!("git {}", a.join(" ")));
        let (argv, detail) = match e {
            GitError::Failed {
                argv: a,
                code,
                stderr,
            } => (
                argv(a),
                format!(
                    "exit {}: {stderr}",
                    code.map_or_else(|| "by signal".to_owned(), |c| c.to_string())
                ),
            ),
            GitError::Timeout { argv: a, after } => (argv(a), format!("timed out after {after:?}")),
            GitError::Io { argv: a, source } => (argv(a), source.to_string()),
            GitError::OutputLimit { argv: a, .. } => (argv(a), e.to_string()),
            GitError::NotFound | GitError::BadBinary { .. } => (None, e.to_string()),
        };
        Self {
            title: title.into(),
            argv,
            detail,
        }
    }

    pub(crate) fn read(title: &str, e: &ReadError) -> Self {
        match e {
            ReadError::Git(g) => Self::git(title, g),
            other => Self::plain(title, other.to_string()),
        }
    }

    pub(crate) fn snapshot(title: &str, e: &SnapshotError) -> Self {
        match e {
            SnapshotError::Git(g) => Self::git(title, g),
            other => Self::plain(title, other.to_string()),
        }
    }

    pub(crate) fn op(title: &str, e: &ops::Error) -> Self {
        match e {
            ops::Error::Git(g) => Self::git(title, g),
            ops::Error::State(s) => Self::snapshot(title, s),
            other => Self::plain(title, other.to_string()),
        }
    }

    pub(crate) fn died() -> Self {
        Self::plain(
            "Background job failed",
            "the job panicked or the runtime stopped",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_cards_carry_argv_and_stderr() {
        let failed = GitError::Failed {
            argv: vec!["apply".into(), "--cached".into()],
            code: Some(1),
            stderr: "patch does not apply".into(),
        };
        let c = ErrorCard::git("Stage failed", &failed);
        assert_eq!(c.argv.as_deref(), Some("git apply --cached"));
        assert_eq!(c.detail, "exit 1: patch does not apply");
        let killed = GitError::Failed {
            argv: vec![],
            code: None,
            stderr: String::new(),
        };
        assert!(
            ErrorCard::git("t", &killed)
                .detail
                .starts_with("exit by signal")
        );
        let t = GitError::Timeout {
            argv: vec!["log".into()],
            after: std::time::Duration::from_secs(1),
        };
        assert_eq!(ErrorCard::git("t", &t).detail, "timed out after 1s");
        let io = GitError::Io {
            argv: vec!["x".into()],
            source: std::io::Error::other("boom"),
        };
        assert_eq!(ErrorCard::git("t", &io).detail, "boom");
        assert_eq!(ErrorCard::git("t", &GitError::NotFound).argv, None);
        let bad = GitError::BadBinary {
            path: "/nope/git".into(),
            reason: "does not exist or is not a file",
        };
        let card = ErrorCard::git("t", &bad);
        assert_eq!(card.argv, None);
        assert!(card.detail.contains("/nope/git"), "{}", card.detail);

        assert_eq!(
            ErrorCard::read("r", &ReadError::Git(GitError::NotFound)).argv,
            None
        );
        let parse = ReadError::Parse(mono_git::parse::ParseError::Truncated { what: "x" });
        assert_eq!(ErrorCard::read("r", &parse).detail, "truncated x");
        assert_eq!(
            ErrorCard::snapshot("s", &SnapshotError::Git(failed))
                .argv
                .as_deref(),
            Some("git apply --cached")
        );
        let gd = SnapshotError::GitDir {
            path: "/r".into(),
            source: std::io::Error::other("gone"),
        };
        assert!(ErrorCard::snapshot("s", &gd).detail.contains("gone"));
        let invalid = ops::Error::Invalid {
            what: "patch",
            reason: "empty".into(),
        };
        assert_eq!(ErrorCard::op("o", &invalid).detail, "invalid patch: empty");
        assert_eq!(
            ErrorCard::op("o", &ops::Error::Git(GitError::NotFound)).argv,
            None
        );
        assert!(
            ErrorCard::op("o", &ops::Error::State(gd))
                .detail
                .contains("gone")
        );
        assert_eq!(ErrorCard::died().title, "Background job failed");
    }
}
