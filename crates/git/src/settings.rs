use mono_core::settings::{Key, Result, Scope, Setting, Settings};

use crate::run::{Git, GitError};

const BINARY: Key<String> = Key::new(Setting::GitBinary, String::new);
const FORGE_REFRESH: Key<u16> = Key::new(Setting::ForgeRefreshSecs, default_refresh);
const BRANCH_PATTERN: Key<String> = Key::new(Setting::BranchPattern, default_pattern);
const LONG_LINE: Key<u16> = Key::new(Setting::DiffLongLineChars, default_long_line);

fn default_long_line() -> u16 {
    mono_core::settings::DIFF_LONG_LINE_DEFAULT
}

pub fn diff_long_line_chars(settings: &Settings) -> Result<u16> {
    settings.get(&Scope::Global, &LONG_LINE)
}

fn default_refresh() -> u16 {
    mono_core::settings::FORGE_REFRESH_DEFAULT
}

pub fn forge_refresh_secs(settings: &Settings) -> Result<u16> {
    settings.get(&Scope::Global, &FORGE_REFRESH)
}

fn default_pattern() -> String {
    "{task}-{slug}".into()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitSettings {
    pub binary: String,
    pub branch_pattern: String,
}

impl GitSettings {
    pub fn load(settings: &Settings, scope: &Scope) -> Result<Self> {
        Ok(Self {
            binary: settings.get(&Scope::Global, &BINARY)?,
            branch_pattern: settings.get(scope, &BRANCH_PATTERN)?,
        })
    }

    pub fn save(&self, settings: &Settings, scope: &Scope) -> Result<()> {
        if *scope == Scope::Global {
            settings.set(scope, &BINARY, &self.binary)?;
        }
        settings.set(scope, &BRANCH_PATTERN, &self.branch_pattern)?;
        Ok(())
    }

    /// The configured binary, or git on `path` (the launch `PATH`) when none is set.
    pub fn git(&self, path: &std::ffi::OsStr) -> std::result::Result<Git, GitError> {
        Git::resolve(&self.binary, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mono_core::settings::RepositorySettings;
    use mono_core::store::Store;
    use std::path::Path;

    fn settings() -> Settings {
        Settings::new(Store::open_in_memory().unwrap())
    }

    fn repo(s: &Settings, path: &str) -> Scope {
        let r = RepositorySettings::register(s, Path::new(path), "acme").unwrap();
        Scope::Repo(r.id)
    }

    #[test]
    fn defaults_apply_when_nothing_is_stored() {
        let s = settings();
        let want = GitSettings {
            binary: String::new(),
            branch_pattern: "{task}-{slug}".into(),
        };
        assert_eq!(GitSettings::load(&s, &Scope::Global).unwrap(), want);
        let scope = repo(&s, "/src/acme");
        assert_eq!(GitSettings::load(&s, &scope).unwrap(), want);
    }

    #[test]
    fn the_refresh_period_defaults_to_a_minute_and_reads_what_is_stored() {
        let s = settings();
        assert_eq!(forge_refresh_secs(&s).unwrap(), 60);
        assert_eq!(Setting::ForgeRefreshSecs.default_text(), "60");
        let parsed = Setting::ForgeRefreshSecs.parse("0").unwrap();
        s.write(&Scope::Global, Setting::ForgeRefreshSecs, &parsed)
            .unwrap();
        assert_eq!(forge_refresh_secs(&s).unwrap(), 0);
    }

    #[test]
    fn the_long_line_cap_defaults_to_ten_thousand_and_reads_what_is_stored() {
        let s = settings();
        assert_eq!(diff_long_line_chars(&s).unwrap(), 10_000);
        let parsed = Setting::DiffLongLineChars.parse("500").unwrap();
        s.write(&Scope::Global, Setting::DiffLongLineChars, &parsed)
            .unwrap();
        assert_eq!(diff_long_line_chars(&s).unwrap(), 500);
    }

    #[test]
    fn defaults_agree_with_the_overlay_metadata_in_core() {
        let want = GitSettings::load(&settings(), &Scope::Global).unwrap();
        assert_eq!(Setting::GitBinary.default_text(), want.binary);
        assert_eq!(Setting::BranchPattern.default_text(), want.branch_pattern);
    }

    #[test]
    fn values_round_trip_and_a_repo_overrides_the_pattern_only() {
        let s = settings();
        let global = GitSettings {
            binary: "/usr/bin/git".into(),
            branch_pattern: "feat/{slug}".into(),
        };
        global.save(&s, &Scope::Global).unwrap();
        assert_eq!(GitSettings::load(&s, &Scope::Global).unwrap(), global);
        let scope = repo(&s, "/src/acme");
        let other = repo(&s, "/src/other");
        assert_eq!(GitSettings::load(&s, &scope).unwrap(), global);
        let own = GitSettings {
            binary: "/ignored".into(),
            branch_pattern: "x/{slug}".into(),
        };
        own.save(&s, &scope).unwrap();
        let got = GitSettings::load(&s, &scope).unwrap();
        assert_eq!(got.branch_pattern, "x/{slug}");
        assert_eq!(got.binary, "/usr/bin/git", "the binary is global only");
        assert_eq!(GitSettings::load(&s, &other).unwrap(), global);
    }

    #[test]
    fn a_relative_binary_is_refused_on_save() {
        let s = settings();
        let bad = GitSettings {
            binary: "git".into(),
            branch_pattern: "{slug}".into(),
        };
        assert!(bad.save(&s, &Scope::Global).is_err());
    }

    #[test]
    fn git_uses_the_configured_binary_or_path() {
        let mut g = GitSettings {
            binary: String::new(),
            branch_pattern: "{slug}".into(),
        };
        let on_path = Git::locate().unwrap().binary;
        let dir = on_path.parent().unwrap().as_os_str().to_owned();
        assert_eq!(g.git(&dir).unwrap().binary, on_path);
        assert!(matches!(
            g.git(std::ffi::OsStr::new("")),
            Err(GitError::NotFound)
        ));
        g.binary = on_path.display().to_string();
        assert_eq!(g.git(&dir).unwrap().binary, on_path);
        g.binary = "/nonexistent/git".into();
        assert!(matches!(g.git(&dir), Err(GitError::BadBinary { .. })));
    }
}
