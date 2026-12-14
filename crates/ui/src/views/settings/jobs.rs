use std::path::PathBuf;
use std::sync::Arc;

use mono_agents::linear::connect::client_for;
use mono_agents::linear::sprint::fetch_viewer_teams;
use mono_agents::policy::Gatekeeper;
use mono_core::settings::{
    EnvOp, EnvRow, EnvSettings, GeneralSettings, Overview, RepositorySettings, Scope, Setting,
    Settings,
};

use super::SettingsRef;
use super::model::{Facts, Masked, Planned, RepoFacts, TeamChoice, Write};

pub(super) type Scan = (
    Vec<mono_agents::harness::scan::Checked>,
    Vec<(String, usize)>,
);

pub(super) fn scan_profiles(
    settings: Option<&Settings>,
    path: &std::ffi::OsStr,
    home: &mono_agents::harness::profiles::Home,
) -> Result<Scan, String> {
    let lines = settings
        .map(mono_core::settings::AgentSettings::profiles)
        .transpose()
        .map_err(mono_core::err::text)?
        .unwrap_or_default();
    let all = mono_agents::harness::profiles::from_lines(&lines);
    let counts = settings
        .map(|s| s.with_store(|st| mono_core::store::sessions::count_by_profile(st.conn())))
        .transpose()
        .map_err(mono_core::err::text)?
        .unwrap_or_default();
    Ok((
        mono_agents::harness::scan::check_all(path, home, &all),
        counts,
    ))
}

pub(super) fn fetch(
    existing: Option<SettingsRef>,
    path: Option<PathBuf>,
) -> Result<(SettingsRef, Overview), String> {
    let settings = if let Some(s) = existing {
        s
    } else {
        let path = path.ok_or("no data directory: neither XDG_DATA_HOME nor HOME is set")?;
        let opened = Settings::open_at(&path).map_err(|e| format!("{e:#}"))?;
        SettingsRef(Arc::new(opened))
    };
    let overview = settings.0.overview().map_err(mono_core::err::text)?;
    Ok((settings, overview))
}

pub(super) fn boot(path: Option<PathBuf>) -> Result<(SettingsRef, GeneralSettings), String> {
    let path = path.ok_or("no data directory: neither XDG_DATA_HOME nor HOME is set")?;
    let settings = Settings::open_at(&path).map_err(|e| format!("{e:#}"))?;
    let general = GeneralSettings::load(&settings).map_err(mono_core::err::text)?;
    Ok((SettingsRef(Arc::new(settings)), general))
}

pub(super) fn save(settings: &Settings, writes: &[Planned]) -> Vec<Result<(), String>> {
    writes
        .iter()
        .map(|w| {
            match &w.write {
                Write::Set(p) => settings.write(&w.target.scope, w.target.setting, p),
                Write::Inherit => settings
                    .clear(&w.target.scope, w.target.setting)
                    .map(|_| ()),
            }
            .map_err(mono_core::err::text)
        })
        .collect()
}

pub(super) fn repo_facts(
    settings: Option<&Settings>,
    repos: &[(mono_core::domain::RepoId, PathBuf, bool)],
    path: &std::ffi::OsStr,
) -> Facts {
    let git = crate::views::repo::jobs::git_from(settings, path)
        .map_err(|e| tracing::warn!("settings: no git for branches: {}", e.detail))
        .ok();
    let cache = mono_agents::forge::mode::shared();
    let repos = repos
        .iter()
        .map(|(id, root, allow_direct)| {
            if let Some(s) = settings {
                s.with_store(|store| mono_agents::forge::refresh::restore_mode(store, *id));
            }
            let mr = cache.mode(*id, *allow_direct) == mono_agents::forge::mode::Mode::Mr;
            let branch = git.as_ref().map(|g| mono_git::base::guess_default(g, root));
            (*id, RepoFacts { branch, mr })
        })
        .collect();
    Facts {
        installed: mono_agents::lint::installed(path),
        repos,
    }
}

pub(super) fn store_diff_wrap(settings: &Settings, on: bool) -> Result<(), String> {
    let value = Setting::DiffWrap.parse(&on.to_string())?;
    settings
        .write(&Scope::Global, Setting::DiffWrap, &value)
        .map_err(mono_core::err::text)
}

pub(super) fn set_avatar(
    settings: &Settings,
    id: mono_core::domain::RepoId,
    name: Option<&str>,
) -> Result<(), String> {
    let meta = mono_core::store::repos::Meta::Glyph(name.map(str::to_owned));
    RepositorySettings::set_meta(settings, id, &meta).map_err(mono_core::err::text)
}

pub(super) fn set_token(settings: &Settings, token: &Masked) -> Result<(), String> {
    settings
        .set_secret(Setting::LinearToken, token.expose())
        .map_err(mono_core::err::text)
}

pub(super) fn clear_token(settings: &Settings) -> Result<(), String> {
    settings
        .clear_secret(Setting::LinearToken)
        .map(drop)
        .map_err(mono_core::err::text)
}

pub(super) fn teams(settings: &Settings) -> Result<Vec<TeamChoice>, String> {
    let client = client_for(settings)?;
    let teams = fetch_viewer_teams(&client).map_err(mono_core::err::text)?;
    Ok(teams
        .into_iter()
        .map(|t| TeamChoice {
            key: t.key,
            name: t.name,
        })
        .collect())
}

pub(super) fn env_rows(settings: &Settings, scope: &Scope) -> Result<Vec<EnvRow>, String> {
    EnvSettings::rows(settings, scope).map_err(mono_core::err::text)
}

pub(super) fn env_edit(
    settings: &Settings,
    scope: &Scope,
    op: EnvOp,
    gate: Option<&Gatekeeper>,
) -> Result<Vec<EnvRow>, String> {
    let check = |v: &mono_core::settings::EnvVar| mono_agents::session_env::check_masked(gate, v);
    EnvSettings::edit(settings, scope, op, &check).map_err(mono_core::err::text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::settings::model::Target;
    use mono_core::domain::{Repo, RepoId};
    use mono_core::settings::{GeneralSettings, Scope, Setting, Theme};
    use mono_core::store::{Store, repos};
    use std::fs;
    use std::path::Path;

    fn planned(target: Target, text: &str) -> Planned {
        Planned {
            write: Write::Set(target.setting.parse(text).unwrap()),
            target,
            sent: text.into(),
        }
    }

    #[test]
    fn set_avatar_stores_an_animal_clears_it_and_refuses_an_old_mascot() {
        let s = Settings::new(Store::open_in_memory().unwrap());
        let repo = RepositorySettings::register(&s, Path::new("/src/acme"), "acme").unwrap();
        let glyph = |s: &Settings| RepositorySettings::list(s).unwrap()[0].meta.glyph.clone();
        set_avatar(&s, repo.id, Some("chinchilla")).unwrap();
        assert_eq!(glyph(&s).as_deref(), Some("chinchilla"));
        assert!(set_avatar(&s, repo.id, Some("crab")).is_err());
        assert_eq!(
            glyph(&s).as_deref(),
            Some("chinchilla"),
            "refused, unchanged"
        );
        set_avatar(&s, repo.id, None).unwrap();
        assert_eq!(glyph(&s), None, "automatic again");
        assert!(
            set_avatar(&s, RepoId::new(), Some("cat")).is_err(),
            "unknown project"
        );
    }

    fn exe(dir: &Path, name: &str, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        fs::write(&path, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn repo_facts_read_the_branch_from_git_the_mode_from_the_store_and_the_linters_from_path() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let git = crate::testing::isolated_git(&home);
        let run = |cwd: &Path, argv: &[&str]| {
            git.raw(cwd, argv, std::time::Duration::from_secs(20))
                .unwrap();
        };
        let (tracked, plain, other) = (
            dir.path().join("tracked"),
            dir.path().join("plain"),
            dir.path().join("other"),
        );
        for root in [&tracked, &plain, &other] {
            std::fs::create_dir_all(root).unwrap();
            run(root, &["init", "-q", "-b", "trunk"]);
            run(root, &["commit", "-q", "--allow-empty", "-m", "start"]);
        }
        run(
            &tracked,
            &["remote", "add", "origin", "https://example.com/acme.git"],
        );
        run(
            &tracked,
            &["update-ref", "refs/remotes/origin/trunk", "HEAD"],
        );
        run(
            &tracked,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/trunk",
            ],
        );
        let store = Store::open_in_memory().unwrap();
        let (mr, direct, allowed) = (RepoId::new(), RepoId::new(), RepoId::new());
        for (id, root) in [(mr, &tracked), (direct, &plain), (allowed, &other)] {
            let repo = Repo {
                id,
                path: root.clone(),
                name: id.0.to_string(),
                default_branch: "dev".into(),
                allow_direct_commits: id == allowed,
                meta: mono_core::domain::RepoMeta::default(),
            };
            repos::insert(store.conn(), &repo).unwrap();
        }
        mono_core::store::repo_mode::set(store.conn(), mr, true).unwrap();
        mono_core::store::repo_mode::set(store.conn(), allowed, true).unwrap();
        let s = Settings::new(store);
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        exe(&bin, "tflint", 0o755);
        exe(&bin, "golangci-lint", 0o644);
        let git = mono_git::run::Git::locate().unwrap().binary;
        std::os::unix::fs::symlink(git, bin.join("git")).unwrap();
        let asked = [
            (mr, tracked, false),
            (direct, plain, false),
            (allowed, other, true),
        ];
        let facts = repo_facts(Some(&s), &asked, bin.as_os_str());
        assert_eq!(facts.installed, [mono_core::diagnostics::Tool::Tflint]);
        let of = |id: RepoId| {
            facts
                .repos
                .iter()
                .find(|(r, _)| *r == id)
                .unwrap()
                .1
                .clone()
        };
        assert_eq!(
            of(mr),
            RepoFacts {
                branch: Some("trunk".into()),
                mr: true
            },
            "origin/HEAD, not the stored dev; MR from the stored mode"
        );
        assert_eq!(
            of(direct),
            RepoFacts {
                branch: Some("main".into()),
                mr: false
            },
            "no origin: the base fallback; nothing stored: direct"
        );
        assert!(
            !of(allowed).mr,
            "a stored allow still makes it direct, as the sessions do"
        );
    }

    #[test]
    fn store_diff_wrap_stores_both_values_globally() {
        let s = Settings::new(Store::open_in_memory().unwrap());
        assert!(GeneralSettings::load(&s).unwrap().diff_wrap, "default on");
        store_diff_wrap(&s, false).unwrap();
        assert!(!GeneralSettings::load(&s).unwrap().diff_wrap);
        store_diff_wrap(&s, true).unwrap();
        assert!(GeneralSettings::load(&s).unwrap().diff_wrap);
    }

    fn put(path: &Path, text: &str) {
        use std::io::Write as _;
        std::fs::File::create(path)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }

    fn open(dir: &Path) -> SettingsRef {
        fetch(None, Some(dir.join("data/mono.db"))).unwrap().0
    }

    #[test]
    fn fetch_creates_the_database_and_reuses_an_open_one() {
        let d = tempfile::tempdir().unwrap();
        let broken = d.path().join("registry.db");
        crate::testing::corrupt_registry(&broken);
        assert!(
            fetch(None, Some(broken)).is_err(),
            "a repository row that cannot be read"
        );

        let dir = tempfile::tempdir().unwrap();
        let (s, overview) = fetch(None, Some(dir.path().join("data/mono.db"))).unwrap();
        assert!(dir.path().join("data/mono.db").exists());
        assert!(overview.repos.is_empty());
        let (again, _) = fetch(Some(s.clone()), None).unwrap();
        assert!(Arc::ptr_eq(&s.0, &again.0));
        assert!(fetch(None, None).unwrap_err().contains("no data directory"));
        let blocked = dir.path().join("file");
        put(&blocked, "x");
        assert!(fetch(None, Some(blocked.join("mono.db"))).is_err());
    }

    #[test]
    fn boot_opens_the_database_and_reads_the_general_section() {
        let d = tempfile::tempdir().unwrap();
        let bad = d.path().join("bad.db");
        crate::testing::corrupt_settings(&bad);
        assert!(boot(Some(bad)).is_err(), "a theme of the wrong type");

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data/mono.db");
        let (s, g) = boot(Some(path.clone())).unwrap();
        assert_eq!(g.theme, Theme::Graphite);
        assert!(save(&s.0, &[planned(Target::global(Setting::Theme), "black")])[0].is_ok());
        assert_eq!(boot(Some(path)).unwrap().1.theme, Theme::Black);
        assert!(boot(None).unwrap_err().contains("no data directory"));
        let blocked = dir.path().join("file");
        put(&blocked, "x");
        assert!(boot(Some(blocked.join("mono.db"))).is_err());
    }

    #[test]
    fn save_reports_each_write_on_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let s = open(dir.path());
        let gone = Target::repo(RepoId::new(), Setting::DefaultBranch);
        let writes = vec![
            planned(Target::global(Setting::Theme), "black"),
            planned(gone, "trunk"),
            Planned {
                target: Target::global(Setting::DefaultBranch),
                write: Write::Inherit,
                sent: String::new(),
            },
        ];
        let results = save(&s.0, &writes);
        assert_eq!(results.len(), 3);
        assert!(results[0].is_ok());
        assert!(
            results[1]
                .as_ref()
                .unwrap_err()
                .contains("unknown repository")
        );
        assert!(results[2].as_ref().unwrap_err().contains("per repository"));
        assert_eq!(GeneralSettings::load(&s.0).unwrap().theme, Theme::Black);
    }

    #[test]
    fn save_inherit_removes_a_repo_override() {
        let dir = tempfile::tempdir().unwrap();
        let s = open(dir.path());
        let db = dir.path().join("data/mono.db");
        let repo = Repo {
            id: RepoId::new(),
            path: "/src/acme".into(),
            name: "acme".into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: mono_core::domain::RepoMeta::default(),
        };
        repos::insert(Store::open(&db).unwrap().conn(), &repo).unwrap();
        let t = Target::repo(repo.id, Setting::BranchPattern);
        assert!(save(&s.0, &[planned(t.clone(), "x/{slug}")])[0].is_ok());
        let o = s.0.overview().unwrap();
        assert_eq!(o.repos[0].overrides.len(), 1);
        let inherit = Planned {
            target: t,
            write: Write::Inherit,
            sent: String::new(),
        };
        assert!(save(&s.0, &[inherit])[0].is_ok());
        assert!(s.0.overview().unwrap().repos[0].overrides.is_empty());
        assert_eq!(Scope::Repo(repo.id).text(), repo.id.0.to_string());
    }

    #[test]
    fn the_token_round_trips_through_the_secrets_and_stays_out_of_the_overview() {
        let dir = tempfile::tempdir().unwrap();
        let s = open(dir.path());
        assert!(set_token(&s.0, &Masked::new("lin_api_secret")).is_ok());
        assert_eq!(
            s.0.secret(Setting::LinearToken).unwrap().as_deref(),
            Some("lin_api_secret")
        );
        let o = s.0.overview().unwrap();
        assert_eq!(o.secrets_set, [Setting::LinearToken]);
        assert!(!format!("{o:?}").contains("lin_api_secret"));
        let err = set_token(&s.0, &Masked::new("two words")).unwrap_err();
        assert!(!err.contains("two words"), "{err}");
        assert!(clear_token(&s.0).is_ok());
        assert_eq!(s.0.secret(Setting::LinearToken).unwrap(), None);
    }

    #[test]
    fn a_refused_teams_request_is_one_line() {
        use crate::views::board::jobs::tests::{fixture, serve};
        let dir = tempfile::tempdir().unwrap();
        let s = open(dir.path());
        let (endpoint, server) = serve(vec![(401, fixture("unauthorized.json"))]);
        let t = Setting::LinearEndpoint;
        s.0.write(&Scope::Global, t, &t.parse(&endpoint).unwrap())
            .unwrap();
        s.0.set_secret(Setting::LinearToken, "lin_api_test")
            .unwrap();
        let err = teams(&s.0).unwrap_err();
        server.join().unwrap();
        assert!(err.contains("rejected the api key"), "{err}");
    }

    #[test]
    fn a_token_the_store_cannot_clear_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let s = open(dir.path());
        s.0.set_secret(Setting::LinearToken, "lin_api_secret")
            .unwrap();
        let store = mono_core::store::Store::open(&dir.path().join("data/mono.db")).unwrap();
        store
            .conn()
            .execute_batch("DROP TABLE secret_value")
            .unwrap();
        drop(store);
        let err = clear_token(&s.0).unwrap_err();
        assert!(!err.contains("lin_api_secret"), "{err}");
    }

    #[test]
    fn the_teams_come_from_the_viewer_of_the_key() {
        use crate::views::board::jobs::tests::{fixture, serve};
        let dir = tempfile::tempdir().unwrap();
        let s = open(dir.path());
        assert!(teams(&s.0).is_err(), "no token or key file");
        let (endpoint, server) = serve(vec![(200, fixture("viewer_teams.json"))]);
        let t = Setting::LinearEndpoint;
        s.0.write(&Scope::Global, t, &t.parse(&endpoint).unwrap())
            .unwrap();
        s.0.set_secret(Setting::LinearToken, "lin_api_test")
            .unwrap();
        let got = teams(&s.0).unwrap();
        let seen = server.join().unwrap();
        assert!(seen[0].contains("lin_api_test") && seen[0].contains("viewer"));
        assert_eq!(
            got,
            [TeamChoice {
                key: "ENG".into(),
                name: "Acme Engineering".into()
            }]
        );
    }
}
