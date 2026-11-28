use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use mono_agents::forge::RunnerFor;
use mono_agents::forge::refresh::{Handle, spawn_refresher};
use mono_core::domain::RepoId;
use mono_core::events::Bus;
use mono_core::settings::{Scope, Settings};
use mono_core::store::Store;
use mono_git::settings::{GitSettings, forge_refresh_secs};

use crate::views::repo::jobs;

pub(crate) mod pipeline;

/// The core default, widened: the refresher has no default of its own.
pub(crate) const DEFAULT_SECS: u64 = mono_core::settings::FORGE_REFRESH_DEFAULT as u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Period {
    pub(crate) secs: u64,
    pub(crate) git: String,
}

impl Default for Period {
    fn default() -> Self {
        Self {
            secs: DEFAULT_SECS,
            git: String::new(),
        }
    }
}

#[cfg(test)]
impl Period {
    pub(crate) fn every(secs: u64) -> Self {
        Self {
            secs,
            git: String::new(),
        }
    }
}

pub(crate) fn read_period(db: &Path) -> Period {
    let Ok(settings) = Settings::open_at(db) else {
        return Period::default();
    };
    Period {
        secs: forge_refresh_secs(&settings).map_or(DEFAULT_SECS, u64::from),
        git: GitSettings::load(&settings, &Scope::Global)
            .map_or_else(|_| String::new(), |g| g.binary),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    pub(crate) secs: u64,
    pub(crate) git: String,
    pub(crate) repos: Vec<RepoId>,
}

pub(crate) fn wanted(period: &Period, has_db: bool, mut repos: Vec<RepoId>) -> Option<Key> {
    repos.sort_by_key(|r| r.0);
    repos.dedup();
    (period.secs > 0 && has_db && !repos.is_empty()).then(|| Key {
        secs: period.secs,
        git: period.git.clone(),
        repos,
    })
}

#[derive(Clone)]
pub(crate) struct Started(pub(crate) Arc<Handle>);

impl std::fmt::Debug for Started {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Refresher")
    }
}

#[derive(Default)]
pub(crate) struct Refresher {
    key: Option<Key>,
    seq: u64,
    handle: Option<Arc<Handle>>,
}

impl Refresher {
    pub(crate) fn want(&mut self, key: Option<Key>) -> Option<(u64, Key)> {
        if key == self.key {
            return None;
        }
        self.stop();
        self.key.clone_from(&key);
        self.seq += 1;
        key.map(|k| (self.seq, k))
    }

    pub(crate) fn started(&mut self, seq: u64, handle: Started) {
        if seq == self.seq && self.key.is_some() {
            self.handle = Some(handle.0);
        } else {
            handle.0.stop();
        }
    }

    /// A start that failed leaves nothing running, so the next `want` of the
    /// same key tries again. A failure of an older start says nothing about
    /// the newer one.
    pub(crate) fn failed(&mut self, seq: u64) {
        if seq == self.seq {
            self.key = None;
        }
    }

    pub(crate) fn stop(&mut self) {
        if let Some(h) = self.handle.take() {
            h.stop();
        }
    }

    #[cfg(test)]
    pub(crate) fn running(&self) -> bool {
        self.handle.is_some()
    }

    #[cfg(test)]
    pub(crate) fn watch(&self) -> Option<Arc<Handle>> {
        self.handle.clone()
    }
}

#[cfg(test)]
pub(crate) fn ended(rt: &tokio::runtime::Runtime, h: Arc<Handle>) -> bool {
    let h = Arc::try_unwrap(h).ok().expect("the test is the last owner");
    let (tx, rx) = std::sync::mpsc::channel();
    rt.spawn(async move {
        h.join().await;
        tx.send(()).unwrap();
    });
    rx.recv_timeout(Duration::from_secs(10)).is_ok()
}

impl Drop for Refresher {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(crate) fn start(
    db: &Path,
    search: &OsStr,
    bus: Bus,
    runners: RunnerFor,
    key: &Key,
    pool: &tokio::runtime::Handle,
) -> Result<Started, String> {
    let settings = jobs::open_settings_at(db);
    let git = jobs::git_from(settings.as_ref(), search)
        .map_err(|c| format!("{}: {}", c.title, c.detail))?;
    let store = Store::open(db).map_err(|e| format!("{e:#}"))?;
    let _entered = pool.enter();
    let handle = spawn_refresher(
        bus,
        store,
        git,
        runners,
        key.repos.clone(),
        Duration::from_secs(key.secs),
    );
    Ok(Started(Arc::new(handle)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mono_agents::forge::Error;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap()
    }

    fn key(secs: u64) -> Key {
        wanted(&Period::every(secs), true, vec![RepoId::new()]).unwrap()
    }

    fn no_tools() -> RunnerFor {
        let runners: RunnerFor = Arc::new(|forge| Err(Error::MissingTool(forge.tool())));
        assert!(runners(mono_agents::forge::Forge::GitHub).is_err());
        runners
    }

    fn begin(rt: &tokio::runtime::Runtime, dir: &Path, key: &Key) -> Started {
        let search = crate::testing::git_search();
        start(
            &dir.join("m.db"),
            &search,
            Bus::new(),
            no_tools(),
            key,
            rt.handle(),
        )
        .unwrap()
    }

    #[test]
    fn the_period_is_read_from_the_setting_or_defaults() {
        use mono_core::settings::Setting;
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("m.db");
        assert_eq!(read_period(&db), Period::default(), "nothing stored");
        let settings = Settings::open_at(&db).unwrap();
        for (text, want) in [("15", 15), ("0", 0), ("3600", 3600)] {
            let parsed = Setting::ForgeRefreshSecs.parse(text).unwrap();
            settings
                .write(&Scope::Global, Setting::ForgeRefreshSecs, &parsed)
                .unwrap();
            assert_eq!(read_period(&db).secs, want, "{text}");
        }
        assert_eq!(
            read_period(&dir.path().join("no/dir/m.db")),
            Period::default()
        );
    }

    #[test]
    fn the_git_binary_is_read_with_the_period() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("m.db");
        let settings = Settings::open_at(&db).unwrap();
        let mut git = GitSettings::load(&settings, &Scope::Global).unwrap();
        git.binary = "/opt/git/bin/git".into();
        git.save(&settings, &Scope::Global).unwrap();
        assert_eq!(read_period(&db).git, "/opt/git/bin/git");
    }

    #[test]
    fn the_git_binary_is_part_of_the_key() {
        let repos = vec![RepoId::new()];
        let old = Period::every(60);
        let new = Period {
            git: "/opt/git/bin/git".into(),
            ..old
        };
        assert_eq!(
            wanted(&old, true, repos.clone()),
            wanted(&old, true, repos.clone())
        );
        assert_ne!(wanted(&old, true, repos.clone()), wanted(&new, true, repos));
        let mut r = Refresher::default();
        let id = vec![RepoId::new()];
        assert!(r.want(wanted(&old, true, id.clone())).is_some());
        assert_eq!(r.want(wanted(&old, true, id.clone())), None, "unchanged");
        let (seq, key) = r.want(wanted(&new, true, id)).unwrap();
        assert_eq!((seq, key.git.as_str()), (2, "/opt/git/bin/git"));
    }

    #[test]
    fn nothing_runs_without_a_period_a_database_or_a_project() {
        let id = RepoId::new();
        assert_eq!(wanted(&Period::every(0), true, vec![id]), None);
        assert_eq!(wanted(&Period::every(60), false, vec![id]), None);
        assert_eq!(wanted(&Period::every(60), true, Vec::new()), None);
        let k = wanted(&Period::every(60), true, vec![id]).unwrap();
        assert_eq!((k.secs, k.repos), (60, vec![id]));
    }

    #[test]
    fn the_key_ignores_the_order_and_repeats_of_the_repositories() {
        let (a, b) = (RepoId::new(), RepoId::new());
        assert_eq!(
            wanted(&Period::every(5), true, vec![a, b, a]),
            wanted(&Period::every(5), true, vec![b, a])
        );
        assert_ne!(
            wanted(&Period::every(5), true, vec![a]),
            wanted(&Period::every(5), true, vec![b])
        );
    }

    #[test]
    fn it_starts_once_restarts_on_a_new_key_and_stops_on_none() {
        let rt = rt();
        let dir = tempfile::tempdir().unwrap();
        let mut r = Refresher::default();
        assert_eq!(r.want(None), None, "nothing wanted, nothing started");
        let (k1, k2) = (key(60), key(30));
        let (seq, wanted_key) = r.want(Some(k1.clone())).unwrap();
        assert_eq!((seq, &wanted_key), (1, &k1));
        let first = begin(&rt, dir.path(), &k1);
        let watch = first.0.clone();
        r.started(seq, first);
        assert!(r.running());
        assert_eq!(r.want(Some(k1)), None, "the same key is not a restart");
        assert!(r.running());
        let (seq, _) = r.want(Some(k2.clone())).unwrap();
        assert_eq!(seq, 2);
        assert!(!r.running(), "a new key stops the old refresher");
        assert!(ended(&rt, watch));
        let second = begin(&rt, dir.path(), &k2);
        let watch = second.0.clone();
        r.started(seq, second);
        assert!(r.running());
        assert_eq!(r.want(None), None);
        assert!(!r.running());
        assert!(ended(&rt, watch));
    }

    #[test]
    fn a_failed_start_is_tried_again_by_the_next_want_of_the_same_key() {
        let mut r = Refresher::default();
        let k = key(60);
        let (first, _) = r.want(Some(k.clone())).unwrap();
        assert_eq!(r.want(Some(k.clone())), None, "still starting");
        r.failed(first);
        let (second, again) = r.want(Some(k.clone())).unwrap();
        assert_eq!((second, again), (first + 1, k.clone()));
        r.failed(first);
        assert_eq!(r.want(Some(k)), None, "an older failure changes nothing");
    }

    #[test]
    fn a_start_that_lost_its_turn_is_stopped_at_once() {
        let rt = rt();
        let dir = tempfile::tempdir().unwrap();
        let mut r = Refresher::default();
        let k = key(60);
        let (old, _) = r.want(Some(k.clone())).unwrap();
        let late = begin(&rt, dir.path(), &k);
        let watch = late.0.clone();
        r.want(None);
        r.started(old, late);
        assert!(!r.running(), "the wanted key is gone: it is not kept");
        assert!(ended(&rt, watch));
    }

    #[test]
    fn dropping_the_refresher_stops_it() {
        let rt = rt();
        let dir = tempfile::tempdir().unwrap();
        let mut r = Refresher::default();
        let k = key(60);
        let (seq, _) = r.want(Some(k.clone())).unwrap();
        let h = begin(&rt, dir.path(), &k);
        let watch = h.0.clone();
        r.started(seq, h);
        drop(r);
        assert!(ended(&rt, watch));
    }

    #[test]
    fn a_start_that_cannot_open_the_database_says_so() {
        let rt = rt();
        let dir = tempfile::tempdir().unwrap();
        let search = crate::testing::git_search();
        let e = start(
            dir.path(),
            &search,
            Bus::new(),
            no_tools(),
            &key(60),
            rt.handle(),
        )
        .err();
        assert!(e.is_some_and(|e| !e.is_empty()));
    }

    #[test]
    fn a_start_with_an_unusable_git_binary_says_so() {
        let rt = rt();
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("m.db");
        let settings = Settings::open_at(&db).unwrap();
        let mut git = GitSettings::load(&settings, &Scope::Global).unwrap();
        git.binary = "/nonexistent/git".into();
        git.save(&settings, &Scope::Global).unwrap();
        let e = start(
            &db,
            OsStr::new(""),
            Bus::new(),
            no_tools(),
            &key(60),
            rt.handle(),
        )
        .err();
        let e = e.unwrap();
        assert!(e.starts_with("Cannot open the repository: "), "{e}");
        assert!(e.contains("/nonexistent/git"), "{e}");
    }

    #[test]
    fn a_started_refresher_prints_without_its_insides() {
        let rt = rt();
        let dir = tempfile::tempdir().unwrap();
        let started = begin(&rt, dir.path(), &key(60));
        assert_eq!(format!("{started:?}"), "Refresher");
        started.0.stop();
    }
}
