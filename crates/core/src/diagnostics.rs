use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::watch;

use crate::domain::RepoId;
use crate::events::{Bus, Event};
use crate::settings::Setting;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Tool {
    Tflint,
    AnsibleLint,
    GolangciLint,
    Govulncheck,
}

impl Tool {
    pub const ALL: [Tool; 4] = [
        Tool::Tflint,
        Tool::AnsibleLint,
        Tool::GolangciLint,
        Tool::Govulncheck,
    ];

    pub fn binary(self) -> &'static str {
        match self {
            Tool::Tflint => "tflint",
            Tool::AnsibleLint => "ansible-lint",
            Tool::GolangciLint => "golangci-lint",
            Tool::Govulncheck => "govulncheck",
        }
    }

    pub fn program(self) -> &'static str {
        match self {
            Tool::Govulncheck => "go",
            t => t.binary(),
        }
    }

    pub fn argv(self) -> &'static [&'static str] {
        match self {
            Tool::Tflint => &["--recursive", "--format=json"],
            Tool::AnsibleLint => &["--offline", "-f", "json"],
            Tool::GolangciLint => &[
                "run",
                "--path-mode=abs",
                "--output.json.path=stdout",
                "./...",
            ],
            Tool::Govulncheck => &[
                "run",
                "golang.org/x/vuln/cmd/govulncheck@latest",
                "-json",
                "./...",
            ],
        }
    }

    pub fn timeout(self) -> Duration {
        Duration::from_secs(match self {
            Tool::Tflint => 30,
            Tool::AnsibleLint | Tool::GolangciLint => 60,
            Tool::Govulncheck => 180,
        })
    }

    pub fn setting(self) -> Setting {
        match self {
            Tool::Tflint => Setting::LintTflint,
            Tool::AnsibleLint => Setting::LintAnsibleLint,
            Tool::GolangciLint => Setting::LintGolangciLint,
            Tool::Govulncheck => Setting::LintGovulncheck,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub path: PathBuf,
    pub line: u32,
    pub col: Option<u32>,
    pub severity: Severity,
    pub tool: Tool,
    pub code: String,
    pub message: String,
    pub url: Option<String>,
}

pub type Snapshot = HashMap<RepoId, (u64, Arc<Vec<Diagnostic>>)>;

pub struct DiagnosticsCache {
    tx: watch::Sender<Snapshot>,
    next: AtomicU64,
    floor: Mutex<HashMap<RepoId, u64>>,
}

impl Default for DiagnosticsCache {
    fn default() -> Self {
        Self {
            tx: watch::channel(HashMap::new()).0,
            next: AtomicU64::new(1),
            floor: Mutex::new(HashMap::new()),
        }
    }
}

impl std::fmt::Debug for DiagnosticsCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DiagnosticsCache")
    }
}

impl DiagnosticsCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn latest(&self, repo: RepoId) -> Option<(u64, Arc<Vec<Diagnostic>>)> {
        self.tx.borrow().get(&repo).cloned()
    }

    pub fn subscribe(&self) -> watch::Receiver<Snapshot> {
        self.tx.subscribe()
    }

    pub fn begin(&self) -> u64 {
        self.next.fetch_add(1, Ordering::SeqCst)
    }

    pub fn update(
        &self,
        bus: &Bus,
        repo: RepoId,
        ticket: u64,
        found: Vec<Diagnostic>,
        cancel: &AtomicBool,
    ) -> Option<u64> {
        let mut generation = None;
        self.tx.send_if_modified(|map| {
            let mut floor = self
                .floor
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if cancel.load(Ordering::SeqCst) || floor.get(&repo).is_some_and(|f| *f > ticket) {
                return false;
            }
            floor.insert(repo, ticket);
            if map.get(&repo).is_some_and(|(_, old)| **old == found) {
                return false;
            }
            map.insert(repo, (ticket, Arc::new(found)));
            generation = Some(ticket);
            true
        });
        if let Some(generation) = generation {
            bus.publish(Event::LintChanged { repo, generation });
        }
        generation
    }

    pub fn forget(&self, bus: &Bus, repo: RepoId) -> bool {
        let ticket = self.begin();
        let gone = self.tx.send_if_modified(|map| {
            let mut floor = self
                .floor
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            floor.insert(repo, ticket);
            map.remove(&repo).is_some()
        });
        if gone {
            bus.publish(Event::LintChanged {
                repo,
                generation: ticket,
            });
        }
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(line: u32) -> Diagnostic {
        Diagnostic {
            path: "main.tf".into(),
            line,
            col: None,
            severity: Severity::Warning,
            tool: Tool::Tflint,
            code: "rule".into(),
            message: "text".into(),
            url: None,
        }
    }

    fn put(
        cache: &DiagnosticsCache,
        bus: &Bus,
        repo: RepoId,
        found: Vec<Diagnostic>,
    ) -> Option<u64> {
        let ticket = cache.begin();
        cache.update(bus, repo, ticket, found, &AtomicBool::new(false))
    }

    fn event(rx: &mut tokio::sync::broadcast::Receiver<Event>) -> Option<(RepoId, u64)> {
        match rx.try_recv() {
            Ok(Event::LintChanged { repo, generation }) => Some((repo, generation)),
            _ => None,
        }
    }

    #[test]
    fn tools_have_distinct_binaries_settings_and_sane_limits() {
        let bins: std::collections::HashSet<_> = Tool::ALL.iter().map(|t| t.binary()).collect();
        assert_eq!(bins.len(), Tool::ALL.len());
        let settings: std::collections::HashSet<_> =
            Tool::ALL.iter().map(|t| t.setting()).collect();
        assert_eq!(settings.len(), Tool::ALL.len());
        for t in Tool::ALL {
            assert!(!t.argv().is_empty());
            assert!(t.timeout() >= Duration::from_secs(30));
            assert!(!t.argv().iter().any(|a| a.contains(' ')));
        }
    }

    #[test]
    fn argv_and_timeouts_follow_the_spec() {
        assert_eq!(Tool::Tflint.argv(), ["--recursive", "--format=json"]);
        assert_eq!(Tool::AnsibleLint.argv(), ["--offline", "-f", "json"]);
        assert_eq!(
            Tool::GolangciLint.argv(),
            [
                "run",
                "--path-mode=abs",
                "--output.json.path=stdout",
                "./..."
            ]
        );
        assert_eq!(
            Tool::Govulncheck.argv(),
            [
                "run",
                "golang.org/x/vuln/cmd/govulncheck@latest",
                "-json",
                "./..."
            ]
        );
        assert_eq!(Tool::Govulncheck.program(), "go");
        assert_eq!(Tool::Tflint.program(), "tflint");
        let secs: Vec<u64> = Tool::ALL.iter().map(|t| t.timeout().as_secs()).collect();
        assert_eq!(secs, [30, 60, 60, 180]);
        assert_eq!(Tool::AnsibleLint.binary(), "ansible-lint");
        assert_eq!(Tool::GolangciLint.setting(), Setting::LintGolangciLint);
    }

    #[test]
    fn errors_sort_before_warnings_before_info() {
        assert!(Severity::Error < Severity::Warning);
        assert!(Severity::Warning < Severity::Info);
    }

    #[test]
    fn a_new_cache_is_empty_and_default_matches() {
        let id = RepoId::new();
        assert!(DiagnosticsCache::new().latest(id).is_none());
        assert!(DiagnosticsCache::default().latest(id).is_none());
    }

    #[test]
    fn update_stores_bumps_the_generation_and_announces() {
        let (cache, bus, id) = (DiagnosticsCache::new(), Bus::new(), RepoId::new());
        let mut rx = bus.subscribe();
        let first = put(&cache, &bus, id, vec![finding(1)]).unwrap();
        let second = put(&cache, &bus, id, vec![finding(2)]).unwrap();
        assert!(second > first);
        let (g, list) = cache.latest(id).unwrap();
        assert_eq!((g, list[0].line), (second, 2));
        assert_eq!(event(&mut rx), Some((id, first)));
        assert_eq!(event(&mut rx), Some((id, second)));
    }

    #[test]
    fn an_equal_list_changes_nothing_and_says_nothing() {
        let (cache, bus, id) = (DiagnosticsCache::new(), Bus::new(), RepoId::new());
        let first = put(&cache, &bus, id, vec![finding(1)]).unwrap();
        let mut rx = bus.subscribe();
        assert_eq!(put(&cache, &bus, id, vec![finding(1)]), None);
        assert_eq!(cache.latest(id).unwrap().0, first);
        assert!(event(&mut rx).is_none());
    }

    #[test]
    fn an_empty_result_is_stored_so_old_marks_clear() {
        let (cache, bus, id) = (DiagnosticsCache::new(), Bus::new(), RepoId::new());
        put(&cache, &bus, id, vec![finding(1)]);
        assert!(put(&cache, &bus, id, Vec::new()).is_some());
        assert!(cache.latest(id).unwrap().1.is_empty());
    }

    #[test]
    fn repositories_do_not_share_diagnostics() {
        let (cache, bus) = (DiagnosticsCache::new(), Bus::new());
        let (a, b) = (RepoId::new(), RepoId::new());
        put(&cache, &bus, a, vec![finding(1)]);
        assert!(cache.latest(b).is_none());
    }

    #[test]
    fn forget_removes_and_announces_once() {
        let (cache, bus, id) = (DiagnosticsCache::new(), Bus::new(), RepoId::new());
        put(&cache, &bus, id, vec![finding(1)]);
        let mut rx = bus.subscribe();
        assert!(cache.forget(&bus, id));
        assert!(cache.latest(id).is_none());
        assert!(event(&mut rx).is_some());
        assert!(!cache.forget(&bus, id));
        assert!(event(&mut rx).is_none());
    }

    #[test]
    fn subscribers_are_woken_by_a_write() {
        let (cache, bus, id) = (DiagnosticsCache::new(), Bus::new(), RepoId::new());
        let mut rx = cache.subscribe();
        assert!(!rx.has_changed().unwrap());
        put(&cache, &bus, id, vec![finding(3)]);
        assert!(rx.has_changed().unwrap());
        assert!(rx.borrow_and_update().contains_key(&id));
    }

    #[test]
    fn a_scan_older_than_one_that_landed_is_dropped() {
        let (cache, bus, id) = (DiagnosticsCache::new(), Bus::new(), RepoId::new());
        let no = AtomicBool::new(false);
        let (old, new) = (cache.begin(), cache.begin());
        assert_eq!(
            cache.update(&bus, id, new, vec![finding(2)], &no),
            Some(new)
        );
        assert_eq!(cache.update(&bus, id, old, vec![finding(1)], &no), None);
        assert_eq!(cache.latest(id).unwrap().1[0].line, 2);
    }

    #[test]
    fn an_older_scan_is_dropped_even_after_an_equal_newer_one() {
        let (cache, bus, id) = (DiagnosticsCache::new(), Bus::new(), RepoId::new());
        let no = AtomicBool::new(false);
        let (a, b, c) = (cache.begin(), cache.begin(), cache.begin());
        cache.update(&bus, id, a, vec![finding(1)], &no);
        assert_eq!(cache.update(&bus, id, c, vec![finding(1)], &no), None);
        assert_eq!(cache.update(&bus, id, b, vec![finding(9)], &no), None);
        assert_eq!(cache.latest(id).unwrap().1[0].line, 1);
    }

    #[test]
    fn a_scan_finishing_after_forget_writes_nothing() {
        let (cache, bus, id) = (DiagnosticsCache::new(), Bus::new(), RepoId::new());
        let late = cache.begin();
        put(&cache, &bus, id, vec![finding(1)]);
        assert!(cache.forget(&bus, id));
        let no = AtomicBool::new(false);
        assert_eq!(cache.update(&bus, id, late, vec![finding(5)], &no), None);
        assert!(cache.latest(id).is_none());
        assert!(put(&cache, &bus, id, vec![finding(6)]).is_some());
    }

    #[test]
    fn forget_without_data_still_blocks_scans_begun_before_it() {
        let (cache, bus, id) = (DiagnosticsCache::new(), Bus::new(), RepoId::new());
        let early = cache.begin();
        assert!(!cache.forget(&bus, id));
        let no = AtomicBool::new(false);
        assert_eq!(cache.update(&bus, id, early, vec![finding(1)], &no), None);
    }

    #[test]
    fn a_cancelled_scan_writes_nothing() {
        let (cache, bus, id) = (DiagnosticsCache::new(), Bus::new(), RepoId::new());
        let ticket = cache.begin();
        let yes = AtomicBool::new(true);
        assert_eq!(cache.update(&bus, id, ticket, vec![finding(1)], &yes), None);
        assert!(cache.latest(id).is_none());
    }

    #[test]
    fn tickets_grow() {
        let cache = DiagnosticsCache::new();
        let (a, b) = (cache.begin(), cache.begin());
        assert!(b > a);
    }
}
