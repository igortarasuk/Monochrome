use std::ffi::OsString;
use std::path::{Path, PathBuf};

use mono_core::settings::{GitIdentity, ProfileLine};

pub const CONFIG_ENV: &str = "CLAUDE_CONFIG_DIR";

/// The variable the agent CLI reads for its API endpoint: the app sets it to its egress proxy,
/// and reads it once at boot to learn the engineer's own endpoint.
pub const BASE_URL_ENV: &str = "ANTHROPIC_BASE_URL";

pub const NO_PROFILE: &str = "no Claude profile: add one in Settings → Agents";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub config_dir: PathBuf,
    pub git: Option<GitIdentity>,
}

impl Profile {
    pub fn check(&self) -> Result<(), String> {
        let d = &self.config_dir;
        if d.as_os_str().is_empty() {
            return Err(format!("profile {} has no config dir", self.name));
        }
        if d.is_absolute() && !d.is_dir() {
            return Err(format!(
                "profile {}: config dir {} is missing",
                self.name,
                d.display()
            ));
        }
        Ok(())
    }
}

pub fn from_lines(lines: &[ProfileLine]) -> Vec<Profile> {
    lines
        .iter()
        .map(|l| Profile {
            name: l.name.clone(),
            config_dir: l.config_dir.clone(),
            git: l.git.clone(),
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Home(pub Option<PathBuf>);

impl Home {
    pub fn from_env(home: Option<OsString>) -> Self {
        Self(home.map(PathBuf::from))
    }

    pub fn dir_for(&self, profile: Option<&Profile>) -> Option<PathBuf> {
        profile.map(|p| expand_home(&p.config_dir, self.0.as_deref()))
    }
}

pub fn identity(profile: Option<&Profile>, home: &Home) -> Option<String> {
    let dir = home.dir_for(profile)?;
    Some(dir.to_string_lossy().into_owned())
}

pub fn named_identities(lines: &[ProfileLine], home: &Home) -> Vec<(String, String)> {
    from_lines(lines)
        .iter()
        .filter_map(|p| Some((p.name.clone(), identity(Some(p), home)?)))
        .collect()
}

pub fn backfill(
    store: &mono_core::store::Store,
    lines: &[ProfileLine],
    default: Option<&str>,
    home: &Home,
) -> mono_core::store::Result<mono_core::store::profiles::Backfilled> {
    let named = named_identities(lines, home);
    let chosen = default.filter(|d| !d.is_empty());
    let fallback = named
        .iter()
        .find(|(n, _)| Some(n.as_str()) == chosen)
        .or_else(|| named.first())
        .map(|(_, d)| d.as_str());
    mono_core::store::profiles::backfill(store.conn(), &named, fallback)
}

pub fn expand_home(dir: &Path, home: Option<&Path>) -> PathBuf {
    let Some(home) = home else {
        return dir.to_owned();
    };
    match dir.strip_prefix("~") {
        Ok(rest) => home.join(rest),
        Err(_) => dir.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(name: &str, dir: &str) -> ProfileLine {
        ProfileLine {
            name: name.into(),
            config_dir: dir.into(),
            git: None,
        }
    }

    #[test]
    fn only_named_profiles_exist() {
        let all = from_lines(&[line("Work", "/srv/acme/cfg"), line("Personal", "~/.p")]);
        let names: Vec<&str> = all.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Work", "Personal"]);
        assert!(from_lines(&[]).is_empty());
    }

    #[test]
    fn a_missing_config_dir_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let ok = Profile {
            name: "work".into(),
            config_dir: dir.path().to_owned(),
            git: None,
        };
        assert_eq!(ok.check(), Ok(()));
        let gone = Profile {
            config_dir: dir.path().join("nope"),
            ..ok
        };
        let err = gone.check().unwrap_err();
        assert!(err.contains("work") && err.contains("nope"), "{err}");
        let blank = Profile {
            name: "old".into(),
            config_dir: PathBuf::new(),
            git: None,
        };
        assert!(blank.check().unwrap_err().contains("old"));
    }

    #[test]
    fn a_tilde_profile_dir_is_under_home_and_anything_else_is_kept() {
        let home = Some(Path::new("/home/acme"));
        assert_eq!(
            expand_home(Path::new("~/.claude-work"), home),
            PathBuf::from("/home/acme/.claude-work")
        );
        assert_eq!(
            expand_home(Path::new("/srv/cfg"), home),
            PathBuf::from("/srv/cfg")
        );
        assert_eq!(expand_home(Path::new("~/x"), None), PathBuf::from("~/x"));
    }

    #[test]
    fn without_a_profile_there_is_no_dir_and_no_identity() {
        let home = Home::from_env(Some("/home/acme".into()));
        assert_eq!(home.dir_for(None), None);
        assert_eq!(identity(None, &home), None);
        let work = &from_lines(&[line("work", "~/.claude-work")])[0];
        assert_eq!(
            identity(Some(work), &home).as_deref(),
            Some("/home/acme/.claude-work")
        );
    }

    #[test]
    fn old_rows_fall_back_to_the_chosen_profile_else_the_first() {
        use mono_core::domain::{Repo, RepoId, RepoMeta, Session, SessionId};
        use mono_core::store::{Store, profiles, repos, sessions};
        let store = Store::open_in_memory().unwrap();
        let repo = Repo {
            id: RepoId::new(),
            path: "/srv/acme".into(),
            name: "acme".into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: RepoMeta::default(),
        };
        repos::insert(store.conn(), &repo).unwrap();
        let s = Session {
            id: SessionId::new(),
            workstream: None,
            harness: "claude".into(),
            model: "m".into(),
            started_at: time::OffsetDateTime::UNIX_EPOCH,
            ended_at: None,
            transcript_path: PathBuf::new(),
        };
        sessions::insert(store.conn(), &s).unwrap();
        let home = Home::from_env(Some("/home/acme".into()));
        let lines = [line("work", "~/.claude-work"), line("me", "~/.claude-me")];
        backfill(&store, &lines, Some("me"), &home).unwrap();
        let got = profiles::of_session(store.conn(), s.id).unwrap();
        assert_eq!(got.as_deref(), Some("/home/acme/.claude-me"));
        let t = Session {
            id: SessionId::new(),
            ..s
        };
        sessions::insert(store.conn(), &t).unwrap();
        backfill(&store, &lines, Some(""), &home).unwrap();
        let got = profiles::of_session(store.conn(), t.id).unwrap();
        assert_eq!(got.as_deref(), Some("/home/acme/.claude-work"));
    }
}
