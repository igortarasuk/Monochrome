use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use super::Vault;
use crate::broker::VaultSlot;

pub(crate) const NOT_ANSWERED: &str = "vault: keyring did not answer in time";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Shut {
    #[error("the vault is not open")]
    Closed,
    #[error("{0}")]
    Failed(String),
}

type Open = Box<dyn FnOnce() -> Result<Arc<Vault>, String> + Send>;

enum State {
    Idle(Open),
    Running,
    Opened,
    Failed(String),
}

struct Opener {
    state: Mutex<State>,
    done: Condvar,
    wait: Duration,
}

#[derive(Clone)]
pub struct LazyVault {
    slot: VaultSlot,
    opener: Option<Arc<Opener>>,
}

impl std::fmt::Debug for LazyVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LazyVault")
            .field("open", &self.slot.get().is_some())
            .field("lazy", &self.opener.is_some())
            .finish()
    }
}

impl From<VaultSlot> for LazyVault {
    fn from(slot: VaultSlot) -> Self {
        Self { slot, opener: None }
    }
}

impl LazyVault {
    pub fn new(
        slot: VaultSlot,
        wait: Duration,
        open: impl FnOnce() -> Result<Arc<Vault>, String> + Send + 'static,
    ) -> Self {
        let opener = Opener {
            state: Mutex::new(State::Idle(Box::new(open))),
            done: Condvar::new(),
            wait,
        };
        Self {
            slot,
            opener: Some(Arc::new(opener)),
        }
    }

    pub fn peek(&self) -> Option<&Arc<Vault>> {
        self.slot.get()
    }

    pub fn open(&self) -> Result<&Arc<Vault>, Shut> {
        if let Some(vault) = self.peek() {
            return Ok(vault);
        }
        let Some(opener) = &self.opener else {
            return Err(Shut::Closed);
        };
        let state = opener.state.lock().unwrap_or_else(PoisonError::into_inner);
        let state = start(opener, &self.slot, state).map_err(Shut::Failed)?;
        let (state, _) = opener
            .done
            .wait_timeout_while(state, opener.wait, |s| matches!(s, State::Running))
            .unwrap_or_else(PoisonError::into_inner);
        match &*state {
            State::Opened => self.peek().ok_or(Shut::Closed),
            State::Failed(e) => Err(Shut::Failed(e.clone())),
            State::Running => Err(Shut::Failed(NOT_ANSWERED.into())),
            State::Idle(_) => Err(Shut::Closed),
        }
    }
}

fn start<'a>(
    opener: &Arc<Opener>,
    slot: &VaultSlot,
    mut state: std::sync::MutexGuard<'a, State>,
) -> Result<std::sync::MutexGuard<'a, State>, String> {
    if !matches!(*state, State::Idle(_)) {
        return Ok(state);
    }
    let State::Idle(open) = std::mem::replace(&mut *state, State::Running) else {
        return Ok(state);
    };
    let (worker, slot) = (opener.clone(), slot.clone());
    let spawned = std::thread::Builder::new()
        .name("mono-vault".into())
        .spawn(move || {
            let next = match open() {
                Ok(vault) => {
                    let _ = slot.set(vault);
                    State::Opened
                }
                Err(e) => {
                    tracing::warn!("{e}; secrets stay in the plain table");
                    State::Failed(e)
                }
            };
            *worker.state.lock().unwrap_or_else(PoisonError::into_inner) = next;
            worker.done.notify_all();
        });
    if let Err(e) = spawned {
        let e = format!("vault: worker thread: {e}");
        *state = State::Failed(e.clone());
        return Err(e);
    }
    Ok(state)
}

#[cfg(test)]
mod tests;
