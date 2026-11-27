use std::io::Cursor;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::mpsc;

use super::claude::Turns;
use super::{
    Attachment, Change, Harness, Input, Permission, Profile, Session, SessionEvent, SpawnError,
    SpawnSpec, pump,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spawned {
    pub model: Option<String>,
    pub resume: Option<String>,
    pub fork: bool,
    pub throwaway: bool,
    pub mode: Option<String>,
    pub effort: Option<String>,
    pub profile: Option<Profile>,
    pub cwd: std::path::PathBuf,
    pub project: std::path::PathBuf,
    pub branch: Option<String>,
    pub allow: Vec<String>,
    pub system: Option<String>,
    pub plugins: Vec<std::path::PathBuf>,
}

#[derive(Clone, Debug, Default)]
pub struct FakeHarness {
    lines: Vec<String>,
    pub sent: Arc<Mutex<Vec<String>>>,
    pub controls: Arc<Mutex<Vec<Change>>>,
    pub kills: Arc<Mutex<usize>>,
    pub spawned: Arc<Mutex<Vec<Spawned>>>,
    pub answers: Arc<Mutex<Vec<(String, Permission)>>>,
    refuse: Option<usize>,
    hold: bool,
}

impl FakeHarness {
    pub fn replay(lines: Vec<String>) -> Self {
        Self {
            lines,
            sent: Arc::default(),
            controls: Arc::default(),
            kills: Arc::default(),
            spawned: Arc::default(),
            answers: Arc::default(),
            refuse: None,
            hold: false,
        }
    }

    #[must_use]
    pub fn held(mut self) -> Self {
        self.hold = true;
        self
    }

    #[must_use]
    pub fn refusing_sends_after(mut self, ok: usize) -> Self {
        self.refuse = Some(ok);
        self
    }
}

struct FakeInput {
    sent: Arc<Mutex<Vec<String>>>,
    controls: Arc<Mutex<Vec<Change>>>,
    kills: Arc<Mutex<usize>>,
    answers: Arc<Mutex<Vec<(String, Permission)>>>,
    refuse: Option<usize>,
    hold: Option<mpsc::Sender<SessionEvent>>,
}

impl Input for FakeInput {
    fn send(&mut self, text: &str, images: &[Attachment]) -> std::io::Result<String> {
        match &mut self.refuse {
            Some(0) => return Err(std::io::ErrorKind::BrokenPipe.into()),
            Some(left) => *left -= 1,
            None => {}
        }
        let line = super::claude::marked_message(text, images);
        self.sent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(line.clone());
        Ok(line)
    }

    fn control(&mut self, change: &Change) -> std::io::Result<String> {
        self.controls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(change.clone());
        Ok(super::claude::control_line(1, change))
    }

    fn interrupt(&mut self) -> std::io::Result<String> {
        Ok(super::claude::interrupt_line(1))
    }

    fn answer(&mut self, request_id: &str, answer: &Permission) -> std::io::Result<String> {
        self.answers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((request_id.to_owned(), answer.clone()));
        let input = serde_json::Value::Null;
        Ok(super::claude::permission_line(request_id, answer, &input))
    }

    fn kill(&mut self) -> bool {
        *self.kills.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        self.hold = None;
        false
    }
}

impl Harness for FakeHarness {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn spawn(&self, spec: SpawnSpec<'_>) -> Result<Session, SpawnError> {
        self.spawned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Spawned {
                model: spec.model.clone(),
                resume: spec.resume.clone(),
                fork: spec.fork,
                throwaway: spec.throwaway,
                mode: spec.mode.clone(),
                effort: spec.effort.clone(),
                profile: spec.profile.clone(),
                cwd: spec.cwd.to_owned(),
                project: spec.project.to_owned(),
                branch: spec.branch.clone(),
                allow: spec.allow.clone(),
                system: spec.system.clone(),
                plugins: spec.plugins.clone(),
            });
        let text = self.lines.join("\n");
        let mut events = Vec::new();
        let mut turns = Turns::default();
        let mut emit = |e: SessionEvent| {
            events.push(e);
            true
        };
        pump(
            Cursor::new(text),
            spec.recorder.as_ref(),
            &mut |l: &str| turns.events(l),
            &mut emit,
        );
        let (tx, rx) = mpsc::channel(events.len().max(1));
        for e in events {
            let _ = tx.try_send(e);
        }
        let input = FakeInput {
            sent: self.sent.clone(),
            controls: self.controls.clone(),
            kills: self.kills.clone(),
            answers: self.answers.clone(),
            refuse: self.refuse,
            hold: self.hold.then(|| tx.clone()),
        };
        Ok(Session::new(rx, Box::new(input), spec.recorder))
    }
}
