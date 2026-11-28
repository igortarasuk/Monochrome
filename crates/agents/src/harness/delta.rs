use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak, mpsc};
use std::time::{Duration, Instant};

use mono_core::domain::SessionId;
use mono_core::redact::{Home, Redacted};
use mono_core::store::events::lines::{Causes, log_line};
use time::OffsetDateTime;

use crate::memory::gc::StoreAccess;

pub type Shared = Arc<dyn StoreAccess + Send + Sync>;

pub struct EventLog {
    tx: Mutex<mpsc::Sender<Job>>,
}

enum Job {
    Line(SessionId, u64, Redacted, OffsetDateTime),
    Flush(mpsc::Sender<()>),
}

impl std::fmt::Debug for EventLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EventLog")
    }
}

type Running = Vec<(Weak<EventLog>, std::thread::JoinHandle<()>)>;

fn running() -> &'static Mutex<Running> {
    static ALL: OnceLock<Mutex<Running>> = OnceLock::new();
    ALL.get_or_init(Mutex::default)
}

pub fn drain_all(wait: Duration) -> usize {
    let deadline = Instant::now() + wait;
    let all = std::mem::take(&mut *running().lock().unwrap_or_else(PoisonError::into_inner));
    let mut left = 0;
    for (log, handle) in all {
        if let Some(log) = log.upgrade() {
            left += usize::from(!log.flush_until(deadline));
            continue;
        }
        while !handle.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        left += usize::from(!handle.is_finished());
    }
    left
}

impl EventLog {
    pub fn new(store: Shared, home: Home) -> Arc<Self> {
        let (tx, rx) = mpsc::channel();
        let log = Arc::new(Self { tx: Mutex::new(tx) });
        let spawned = std::thread::Builder::new()
            .name("mono-events".into())
            .spawn(move || Writer::new(store, home).run(&rx));
        match spawned {
            Ok(handle) => {
                let mut all = running().lock().unwrap_or_else(PoisonError::into_inner);
                all.retain(|(_, h)| !h.is_finished());
                all.push((Arc::downgrade(&log), handle));
            }
            Err(e) => tracing::warn!("session events are not logged: {e}"),
        }
        log
    }

    pub(crate) fn write(&self, session: SessionId, line: u64, text: &Redacted, at: OffsetDateTime) {
        let job = Job::Line(session, line, text.clone(), at);
        let _ = self.sender().send(job);
    }

    pub fn flush(&self) {
        let (done, wait) = mpsc::channel();
        if self.sender().send(Job::Flush(done)).is_ok() {
            let _ = wait.recv();
        }
    }

    fn flush_until(&self, deadline: Instant) -> bool {
        let (done, wait) = mpsc::channel();
        if self.sender().send(Job::Flush(done)).is_err() {
            return true;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        !matches!(
            wait.recv_timeout(left),
            Err(mpsc::RecvTimeoutError::Timeout)
        )
    }

    fn sender(&self) -> mpsc::Sender<Job> {
        self.tx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

struct Writer {
    store: Shared,
    home: Home,
    causes: HashMap<SessionId, Causes>,
    failed: bool,
}

impl Writer {
    fn new(store: Shared, home: Home) -> Self {
        Self {
            store,
            home,
            causes: HashMap::new(),
            failed: false,
        }
    }

    fn run(mut self, rx: &mpsc::Receiver<Job>) {
        for job in rx {
            match job {
                Job::Line(session, line, text, at) => self.write(session, line, &text, at),
                Job::Flush(done) => {
                    let _ = done.send(());
                }
            }
        }
    }

    fn write(&mut self, session: SessionId, line: u64, text: &Redacted, at: OffsetDateTime) {
        let causes = self.causes.entry(session).or_default();
        let mut wrote = None;
        let home = &self.home;
        self.store.with(&mut |st| {
            wrote = Some(log_line(st, causes, home, (session, line), text, at));
        });
        match wrote {
            Some(Ok(())) => {}
            Some(Err(e)) => self.failed(&e.to_string()),
            None => self.failed("the store is not open"),
        }
    }

    fn failed(&mut self, why: &str) {
        if !std::mem::replace(&mut self.failed, true) {
            tracing::warn!("session event not logged: {why}");
        }
    }
}

#[cfg(test)]
mod tests;
