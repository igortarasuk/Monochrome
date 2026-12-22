use std::path::Path;
use std::time::Duration;

use mono_core::store::{Store, shares};

use crate::client::{Client, ClientError, Endpoint, Identity, Wait};
use crate::daemon::{self, Held, IDENTITY, LAST_TICK, LOG};
use crate::proto::{RevokeAsk, Target, personal};
use crate::queue::{self, Queue};

const STOP_WAIT: Duration = Duration::from_secs(LAST_TICK.as_secs() + 5);
const REVOKE_WAIT: Duration = Duration::from_secs(15);
const STOP_STEP: Duration = Duration::from_millis(100);

#[derive(Debug, thiserror::Error)]
pub enum LeaveError {
    #[error("this profile has not joined a sync server: {0}")]
    NotJoined(std::io::Error),
    #[error("the sync service did not stop, so nothing was changed; try again")]
    Busy,
    #[error("queue: {0}")]
    Queue(#[from] queue::Error),
    #[error("store: {0}")]
    Store(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Left {
    pub device: String,
    pub unsent: usize,
    pub kept_on_server: Option<String>,
}

pub async fn leave(dir: &Path, db: Option<&Path>) -> Result<Left, LeaveError> {
    leave_within(dir, db, STOP_WAIT).await
}

async fn leave_within(dir: &Path, db: Option<&Path>, wait: Duration) -> Result<Left, LeaveError> {
    let (ep, id) = daemon::load(dir).map_err(LeaveError::NotJoined)?;
    let _held = stopped(dir, wait).await?;
    let unsent = Queue::open(dir)?.status()?.queued;
    if let Some(db) = db {
        forget_place(dir, db)?;
    }
    let kept_on_server = revoke(ep, &id).await.err().map(|e| e.to_string());
    clear(dir)?;
    Ok(Left {
        device: id.device,
        unsent,
        kept_on_server,
    })
}

fn forget_place(dir: &Path, db: &Path) -> Result<(), LeaveError> {
    let store = Store::open(db).map_err(|e| LeaveError::Store(e.to_string()))?;
    shares::set_cursor(store.conn(), &dir.display().to_string(), 0)
        .map_err(|e| LeaveError::Store(e.to_string()))
}

async fn stopped(dir: &Path, wait: Duration) -> Result<Held, LeaveError> {
    daemon::stop(dir)?;
    let end = tokio::time::Instant::now() + wait;
    loop {
        if let Some(held) = daemon::hold(dir)? {
            return Ok(held);
        }
        if tokio::time::Instant::now() >= end {
            return Err(LeaveError::Busy);
        }
        tokio::time::sleep(STOP_STEP).await;
    }
}

async fn revoke(ep: Endpoint, id: &Identity) -> Result<(), ClientError> {
    let ask = RevokeAsk {
        tenant: personal(&id.user),
        target: Target::Device(id.device.clone()),
    };
    let wait = Wait {
        call: REVOKE_WAIT,
        ..Wait::default()
    };
    match Client::new(ep, id)?.waiting(wait).revoke(&ask).await {
        Ok(_) | Err(ClientError::Refused { status: 403, .. }) => Ok(()),
        Err(e) => Err(e),
    }
}

fn clear(dir: &Path) -> std::io::Result<()> {
    let db = queue::FILE;
    let rest = [
        db.to_owned(),
        format!("{db}-wal"),
        format!("{db}-shm"),
        LOG.to_owned(),
        crate::control::SOCKET.to_owned(),
    ];
    for name in &rest {
        gone(&dir.join(name))?;
    }
    gone(&dir.join(IDENTITY))?;
    for name in &rest {
        gone(&dir.join(name))?;
    }
    Ok(())
}

fn gone(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests;
