use mono_core::embed::{EmbedError, Embedder, Role};
use mono_core::store::Store;
use mono_core::store::vectors::{self, Kind, Sqlite, VectorIndex as _};
use time::OffsetDateTime;

pub const BATCH: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error("{0}")]
    Embed(#[from] EmbedError),
    #[error("store: {0}")]
    Store(#[from] mono_core::store::Error),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Indexed {
    pub embedded: usize,
    pub retired: usize,
    pub done: bool,
}

pub fn pass(store: &Store, e: &dyn Embedder, now: OffsetDateTime) -> Result<Indexed, IndexError> {
    let conn = store.conn();
    let tag = e.tag();
    let pending = vectors::missing(conn, tag, BATCH)?;
    if pending.is_empty() {
        let retired = if vectors::others(conn, tag)? > 0 {
            Sqlite(conn).keep_only(tag)?
        } else {
            0
        };
        return Ok(Indexed {
            embedded: 0,
            retired,
            done: true,
        });
    }
    let texts: Vec<&str> = pending.iter().map(|p| p.text.as_str()).collect();
    let got = e.embed(Role::Document, &texts)?;
    if got.len() != pending.len() {
        return Err(EmbedError::Malformed(format!(
            "{} vectors for {} texts",
            got.len(),
            pending.len()
        ))
        .into());
    }
    let dims = got.first().map_or(0, Vec::len);
    let ix = Sqlite(conn);
    let model = ix.model(tag, dims, now)?;
    let mut embedded = 0;
    for kind in [Kind::Record, Kind::Note] {
        let items: Vec<(i64, Vec<f32>)> = pending
            .iter()
            .zip(&got)
            .filter(|(p, _)| p.kind == kind)
            .map(|(p, v)| (p.id, v.clone()))
            .collect();
        embedded += ix.put(&model, kind, &items)?;
    }
    Ok(Indexed {
        embedded,
        retired: 0,
        done: false,
    })
}

pub fn all(store: &Store, e: &dyn Embedder, now: OffsetDateTime) -> Result<Indexed, IndexError> {
    let mut total = Indexed::default();
    loop {
        let one = pass(store, e, now)?;
        total.embedded += one.embedded;
        total.retired += one.retired;
        if one.done {
            total.done = true;
            return Ok(total);
        }
        if one.embedded == 0 {
            return Err(EmbedError::Malformed("a pass stored no vector".into()).into());
        }
    }
}

pub type Connect = fn(Option<&str>, &str) -> Result<std::sync::Arc<dyn Embedder>, EmbedError>;

pub type Models = fn(&str) -> Result<Vec<String>, EmbedError>;

#[expect(
    clippy::unnecessary_wraps,
    reason = "it stands in for the fallible ollama model list"
)]
fn none_installed(_: &str) -> Result<Vec<String>, EmbedError> {
    Ok(Vec::new())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub model: Option<String>,
    pub tag: Option<String>,
    pub done: usize,
    pub total: usize,
    pub busy: bool,
    pub error: Option<String>,
}

#[derive(Default)]
struct Flag {
    stop: std::sync::atomic::AtomicBool,
    due: std::sync::atomic::AtomicBool,
    progress: std::sync::RwLock<Progress>,
    thread: std::sync::OnceLock<std::thread::Thread>,
}

impl std::fmt::Debug for Flag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Flag")
    }
}

#[derive(Clone, Debug)]
pub struct IndexHandle(std::sync::Arc<Flag>);

impl IndexHandle {
    pub fn wake(&self) {
        self.0.due.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(t) = self.0.thread.get() {
            t.unpark();
        }
    }

    pub fn progress(&self) -> Progress {
        self.0
            .progress
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[derive(Debug)]
pub struct Indexer {
    flag: std::sync::Arc<Flag>,
    thread: Option<std::thread::JoinHandle<()>>,
}

type Key = (Option<String>, String);

struct Run {
    db: std::path::PathBuf,
    shared: super::Shared,
    every: Option<std::time::Duration>,
    connect: Connect,
    models: Models,
    flag: std::sync::Arc<Flag>,
}

impl Run {
    fn stopped(&self) -> bool {
        self.flag.stop.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn note(
        &self,
        store: &Store,
        model: Option<&str>,
        tag: Option<&str>,
        f: impl FnOnce(&mut Progress),
    ) {
        let (done, total) =
            vectors::counts(store.conn(), tag.unwrap_or_default()).unwrap_or_default();
        let mut p = self
            .flag
            .progress
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        p.model = model.map(str::to_owned);
        p.tag = tag.map(str::to_owned);
        p.done = if tag.is_some() { done } else { 0 };
        p.total = total;
        f(&mut p);
    }

    fn follow(
        &self,
        store: &Store,
        now: &mut Option<(Key, std::sync::Arc<dyn Embedder>)>,
    ) -> Option<std::sync::Arc<dyn Embedder>> {
        let want = match vectors::embedding(store.conn()) {
            Ok(e) => match e.model {
                Some(m) => Some((e.host, m)),
                None => self.auto(store, e.host),
            },
            Err(err) => {
                tracing::debug!("embedding settings not read: {err}");
                None
            }
        };
        let Some(key) = want else {
            *now = None;
            self.shared.set(None);
            self.note(store, None, None, |p| {
                p.busy = false;
                p.error = None;
            });
            return None;
        };
        if let Some((k, e)) = now.as_ref()
            && *k == key
        {
            return Some(e.clone());
        }
        match (self.connect)(key.0.as_deref(), &key.1) {
            Ok(e) => {
                self.note(store, Some(&key.1), Some(e.tag()), |p| {
                    p.busy = false;
                    p.error = None;
                });
                *now = Some((key, e.clone()));
                self.shared.set(Some(e.clone()));
                Some(e)
            }
            Err(err) => {
                tracing::debug!("vectors off: {err}");
                *now = None;
                self.shared.set(None);
                self.note(store, Some(&key.1), None, |p| {
                    p.busy = false;
                    p.error = Some(err.to_string());
                });
                None
            }
        }
    }

    fn auto(&self, store: &Store, host: Option<String>) -> Option<Key> {
        let at = host.as_deref().unwrap_or(super::HOST_DEFAULT);
        let pick = super::pick_auto(&(self.models)(at).ok()?)?;
        let chosen = vectors::Embedding {
            host: host.clone(),
            model: Some(pick.clone()),
        };
        if let Err(err) = vectors::set_embedding(store.conn(), &chosen) {
            tracing::warn!("the picked embedding model is not saved: {err}");
        }
        tracing::info!(model = %pick, "embedding model picked from ollama");
        Some((host, pick))
    }

    fn work(&self, store: &Store, model: &str, e: &dyn Embedder) -> bool {
        let tag = Some(e.tag());
        self.note(store, Some(model), tag, |p| {
            p.busy = true;
            p.error = None;
        });
        while !self.stopped() {
            match pass(store, e, OffsetDateTime::now_utc()) {
                Ok(i) if i.done => {
                    self.note(store, Some(model), tag, |p| p.busy = false);
                    return true;
                }
                Ok(_) => self.note(store, Some(model), tag, |p| p.busy = true),
                Err(err) => {
                    tracing::debug!("vector pass stopped: {err}");
                    self.note(store, Some(model), tag, |p| {
                        p.busy = false;
                        p.error = Some(err.to_string());
                    });
                    return false;
                }
            }
        }
        true
    }

    fn run(self) {
        let store = match Store::open(&self.db) {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!("vector index not started: {err}");
                return;
            }
        };
        let mut now: Option<(Key, std::sync::Arc<dyn Embedder>)> = None;
        while !self.stopped() {
            let due = self.every.is_some()
                || self
                    .flag
                    .due
                    .swap(false, std::sync::atomic::Ordering::SeqCst);
            if let Some(e) = self.follow(&store, &mut now)
                && due
                && let Some(model) = now.as_ref().map(|(k, _)| k.1.clone())
                && !self.work(&store, &model, e.as_ref())
            {
                now = None;
                self.shared.set(None);
            }
            match self.every {
                Some(every) => std::thread::park_timeout(every),
                None if self.flag.due.load(std::sync::atomic::Ordering::SeqCst) => {}
                None => std::thread::park(),
            }
        }
        self.shared.set(None);
    }
}

impl Indexer {
    pub fn start(db: &std::path::Path, shared: super::Shared) -> std::io::Result<Self> {
        Self::at_launch(db, shared, (super::connect, super::models))
    }

    pub fn at_launch(
        db: &std::path::Path,
        shared: super::Shared,
        (connect, models): (Connect, Models),
    ) -> std::io::Result<Self> {
        let ix = Self::spawn(db, shared, (None, connect, models))?;
        ix.wake();
        Ok(ix)
    }

    pub fn start_with(
        db: &std::path::Path,
        shared: super::Shared,
        (every, connect): (std::time::Duration, Connect),
    ) -> std::io::Result<Self> {
        Self::spawn(db, shared, (Some(every), connect, none_installed))
    }

    pub fn start_on_demand(
        db: &std::path::Path,
        shared: super::Shared,
        (connect, models): (Connect, Models),
    ) -> std::io::Result<Self> {
        Self::spawn(db, shared, (None, connect, models))
    }

    fn spawn(
        db: &std::path::Path,
        shared: super::Shared,
        (every, connect, models): (Option<std::time::Duration>, Connect, Models),
    ) -> std::io::Result<Self> {
        let flag = std::sync::Arc::new(Flag::default());
        let run = Run {
            db: db.to_owned(),
            shared,
            every,
            connect,
            models,
            flag: flag.clone(),
        };
        let thread = std::thread::Builder::new()
            .name("mono-vectors".into())
            .spawn(move || run.run())?;
        let _ = flag.thread.set(thread.thread().clone());
        Ok(Self {
            flag,
            thread: Some(thread),
        })
    }

    pub fn handle(&self) -> IndexHandle {
        IndexHandle(self.flag.clone())
    }

    pub fn wake(&self) {
        self.handle().wake();
    }

    pub fn halt(&self) {
        self.flag
            .stop
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.wake();
    }

    pub fn stop(mut self) {
        self.halt();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Indexer {
    fn drop(&mut self) {
        self.halt();
    }
}

#[cfg(test)]
mod tests;
