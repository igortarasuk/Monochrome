use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mono_core::domain::RepoId;
use mono_core::events::{Bus, Event};
use tokio::sync::broadcast::error::RecvError;

use super::refresh::{due, next_wait};

pub struct Handle {
    task: tokio::task::JoinHandle<()>,
    cancel: Arc<AtomicBool>,
}

impl Handle {
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.task.abort();
    }

    pub async fn join(self) {
        let _ = self.task.await;
    }
}

pub(crate) fn spawn_loop<W: Send + 'static>(
    bus: &Bus,
    repos: Vec<RepoId>,
    interval: Duration,
    gap: Duration,
    cancel: Arc<AtomicBool>,
    worker: W,
    run: impl Fn(&mut W, RepoId, bool) + Send + Sync + 'static,
) -> Handle {
    let mut events = bus.subscribe();
    let run = Arc::new(run);
    let flag = cancel.clone();
    let task = tokio::spawn(async move {
        let mut tick = tokio::time::interval(interval);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut worker = Some(worker);
        let mut dirty: HashSet<RepoId> = HashSet::new();
        let mut last: HashMap<RepoId, Instant> = HashMap::new();
        tick.tick().await;
        let mut forced: Vec<RepoId> = repos.clone();
        loop {
            if forced.is_empty() {
                let wait = next_wait(&dirty, &last, Instant::now(), gap);
                tokio::select! {
                    _ = tick.tick() => forced.clone_from(&repos),
                    event = events.recv() => match event {
                        Ok(Event::RepoChanged { repo, .. }) if repos.contains(&repo) => {
                            dirty.insert(repo);
                        }
                        Ok(_) => continue,
                        Err(RecvError::Lagged(_)) => dirty.extend(repos.iter().copied()),
                        Err(RecvError::Closed) => break,
                    },
                    () = async {
                        match wait {
                            Some(d) => tokio::time::sleep(d).await,
                            None => std::future::pending::<()>().await,
                        }
                    } => {}
                }
            }
            let now = Instant::now();
            let mut runs: Vec<(RepoId, bool)> = forced.drain(..).map(|id| (id, true)).collect();
            for id in &dirty {
                if !runs.iter().any(|(r, _)| r == id) && due(last.get(id).copied(), now, gap) {
                    runs.push((*id, false));
                }
            }
            if runs.is_empty() {
                continue;
            }
            for (id, _) in &runs {
                dirty.remove(id);
                last.insert(*id, now);
            }
            let Some(mut w) = worker.take() else { break };
            let (run, flag) = (run.clone(), flag.clone());
            let done = tokio::task::spawn_blocking(move || {
                for (id, forced) in runs {
                    if flag.load(Ordering::SeqCst) {
                        break;
                    }
                    run(&mut w, id, forced);
                }
                w
            })
            .await;
            match done {
                Ok(w) => worker = Some(w),
                Err(_) => break,
            }
        }
    });
    Handle { task, cancel }
}

#[cfg(test)]
mod tests;
