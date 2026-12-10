use tokio::sync::broadcast;

use crate::domain::{RepoId, SessionId, TaskId};
use crate::rules::plan_draft::Item;

#[derive(Clone, Debug)]
pub enum Event {
    RepoChanged {
        repo: RepoId,
        generation: u64,
    },
    LintChanged {
        repo: RepoId,
        generation: u64,
    },
    TaskChanged(TaskId),
    SessionOutput(SessionId),
    SkillsStale {
        repo: RepoId,
        generation: u64,
        count: usize,
    },
    Audit(i64),
    MonoRun(i64),
    Quick(Option<String>),
    Show,
    SessionEnded(SessionId),
    WeekPlan(WeekPlan),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeekPlan {
    pub session: Option<SessionId>,
    pub cycle: u32,
    pub items: Vec<Item>,
}

#[derive(Clone)]
pub struct Bus(broadcast::Sender<Event>);

impl Bus {
    pub fn new() -> Self {
        Self(broadcast::channel(1024).0)
    }

    pub fn publish(&self, event: Event) {
        let _ = self.0.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.0.subscribe()
    }
}

impl Default for Bus {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::TaskId;

    #[test]
    fn a_default_bus_delivers_to_its_subscribers() {
        let bus = Bus::default();
        let mut rx = bus.subscribe();
        let task = TaskId::new();
        bus.publish(Event::TaskChanged(task));
        assert!(matches!(rx.try_recv(), Ok(Event::TaskChanged(t)) if t == task));
    }
}
