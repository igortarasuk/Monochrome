use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak, mpsc};
use std::time::{Duration, Instant};

use mono_core::domain::SessionId;
use mono_core::memory::RecordId;
use mono_core::redact::Home;
use mono_core::store::events::{self, NewEvent};
use mono_core::store::{Store, sessions};
use serde_json::Value;
use time::OffsetDateTime;

use crate::memory::gc::StoreAccess;

pub const MESSAGE: &str = "user/message";
pub const TOOL_RESULT: &str = "user/tool_result";
pub const REPLAY: &str = "user/replay";
const UNLOGGED: [&str; 3] = ["stream_event", "mono_conversation", "mono_choice"];

pub type Shared = Arc<dyn StoreAccess + Send + Sync>;

pub struct EventLog {
    tx: Mutex<mpsc::Sender<Job>>,
}

enum Job {
    Line(SessionId, u64, String, OffsetDateTime),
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

#[derive(Default)]
struct Causes {
    calls: HashMap<String, RecordId>,
    said: Option<RecordId>,
    last_user: Option<RecordId>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Shape {
    pub kind: String,
    pub request_id: Option<String>,
    pub calls: Vec<String>,
    pub results: Vec<String>,
    pub under: Option<String>,
}

pub(crate) fn shape(line: &str) -> Shape {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return Shape {
            kind: "raw".into(),
            ..Shape::default()
        };
    };
    let kind = v["type"].as_str().unwrap_or("raw").to_owned();
    let blocks = v["message"]["content"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let ids = |ty: &str, key: &str| -> Vec<String> {
        blocks
            .iter()
            .filter(|b| b["type"].as_str() == Some(ty))
            .filter_map(|b| b[key].as_str().map(str::to_owned))
            .collect()
    };
    let calls = ids("tool_use", "id");
    let results = ids("tool_result", "tool_use_id");
    let under = v["parent_tool_use_id"].as_str().map(str::to_owned);
    let kind = match (kind.as_str(), v["subtype"].as_str()) {
        ("user", _) if v["isReplay"] == true => REPLAY.to_owned(),
        ("user", _) if !results.is_empty() => TOOL_RESULT.to_owned(),
        ("user", _) if under.is_none() => MESSAGE.to_owned(),
        (_, Some(sub)) => format!("{kind}/{sub}"),
        _ => kind,
    };
    Shape {
        kind,
        request_id: v["request_id"].as_str().map(str::to_owned),
        calls,
        results,
        under,
    }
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

    pub(crate) fn write(&self, session: SessionId, line: u64, text: &str, at: OffsetDateTime) {
        let job = Job::Line(session, line, text.to_owned(), at);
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

    fn write(&mut self, session: SessionId, line: u64, text: &str, at: OffsetDateTime) {
        let causes = self.causes.entry(session).or_default();
        let mut wrote = None;
        let home = &self.home;
        self.store.with(&mut |st| {
            wrote = Some(log_line(st.conn(), causes, home, (session, line), text, at));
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

fn parent_of(causes: &Causes, s: &Shape) -> Option<RecordId> {
    match s.kind.as_str() {
        TOOL_RESULT => s.results.iter().find_map(|r| causes.calls.get(r)).cloned(),
        MESSAGE => None,
        "assistant" => match &s.under {
            Some(call) => causes.calls.get(call).cloned(),
            None => causes.last_user.clone(),
        },
        k if k.starts_with("result") => causes.said.clone(),
        _ => s.under.as_ref().and_then(|c| causes.calls.get(c)).cloned(),
    }
}

fn learn(causes: &mut Causes, s: Shape, id: RecordId) {
    for call in s.calls {
        causes.calls.insert(call, id.clone());
    }
    match s.kind.as_str() {
        MESSAGE => {
            causes.said = Some(id.clone());
            causes.last_user = Some(id);
        }
        TOOL_RESULT if s.under.is_none() => causes.last_user = Some(id),
        _ => {}
    }
}

fn log_line(
    conn: &rusqlite::Connection,
    causes: &mut Causes,
    home: &Home,
    (session, line): (SessionId, u64),
    text: &str,
    at: OffsetDateTime,
) -> mono_core::store::Result<()> {
    let s = shape(text);
    if UNLOGGED.contains(&s.kind.as_str()) {
        return Ok(());
    }
    let new = NewEvent {
        session,
        line: Some(line),
        parent: parent_of(causes, &s),
        kind: s.kind.clone(),
        at,
        body: home.mask(text.trim_end_matches(['\n', '\r'])),
        request_id: s.request_id.clone(),
    };
    if let Some(id) = events::append(conn, &new)? {
        learn(causes, s, id);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Backfilled {
    pub sessions: usize,
    pub events: usize,
}

pub fn backfill(
    store: &Store,
    home: &Home,
    at: OffsetDateTime,
) -> mono_core::store::Result<Backfilled> {
    let conn = store.conn();
    let mut out = Backfilled::default();
    for session in events::logged_sessions(conn)? {
        let Some(row) = sessions::get(conn, session)? else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(&row.transcript_path) else {
            continue;
        };
        let size = u64::try_from(text.len()).unwrap_or(u64::MAX);
        if events::tail(conn, session)? == Some(size) {
            continue;
        }
        let last = events::last_line(conn, session)?;
        let mut causes = Causes::default();
        for e in events::after(conn, session, None)? {
            let id = e.id.clone();
            learn(&mut causes, shape(&e.body), id);
        }
        let before = events::after(conn, session, None)?.len();
        for (n, line) in text.lines().enumerate() {
            let n = u64::try_from(n).unwrap_or(u64::MAX);
            if last.is_some_and(|l| n <= l) {
                continue;
            }
            log_line(conn, &mut causes, home, (session, n), line, at)?;
        }
        let added = events::after(conn, session, None)?.len() - before;
        events::set_tail(conn, session, size)?;
        out.events += added;
        out.sessions += usize::from(added > 0);
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
