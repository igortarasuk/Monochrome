use std::path::PathBuf;
use std::time::{Duration, Instant};

use iced::Task;
use mono_agents::speech::{self, Recorder};

use super::model::TabId;
use super::{Ctx, Msg, SessionView, Shared};

pub(super) const DICTATE_TIP: &str =
    "Dictate: hold to record, release to insert the text (Ctrl+Space)";
pub(super) const RECORDING_TIP: &str = "Recording: release to insert the text, Esc cancels";
pub(super) const HEARING_TIP: &str = "Turning the recording into text";
pub(super) const HEARING: &str = "transcribing…";
pub(super) const NO_RECORDER: &str = "pw-record is not on PATH; dictation records through PipeWire";
pub(super) const HEARD_NOTHING: &str = "Dictation heard nothing.";
const LOST: &str = "the dictation job stopped";
pub(super) const TICK: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) enum Dictation {
    #[default]
    Idle,
    Starting {
        released: bool,
    },
    Recording {
        rec: Shared<Recorder>,
        since: Instant,
    },
    Hearing,
}

pub(super) fn recording_line(took: Duration) -> String {
    let s = took.as_secs();
    format!(
        "● {}:{:02} · release to insert · Esc cancels",
        s / 60,
        s % 60
    )
}

impl SessionView {
    pub(super) fn dictation(&self, id: TabId) -> &Dictation {
        const IDLE: &Dictation = &Dictation::Idle;
        self.states.get(&id).map_or(IDLE, |s| &s.dictation)
    }

    pub(crate) fn holding(&self) -> Option<TabId> {
        self.states.iter().find_map(|(id, s)| {
            matches!(
                s.dictation,
                Dictation::Starting { released: false } | Dictation::Recording { .. }
            )
            .then_some(*id)
        })
    }

    fn take_file(&self, id: TabId) -> PathBuf {
        let launch = &self.wiring.launch;
        let dir = launch
            .runtime_dir
            .as_ref()
            .map(PathBuf::from)
            .filter(|d| d.is_absolute())
            .unwrap_or_else(|| launch.temp_dir.clone());
        dir.join(format!("mono-dictation-{}-{id}.wav", std::process::id()))
    }

    pub(super) fn dictate_down(&mut self, id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        if self.wiring.speech().is_none() || !matches!(self.dictation(id), Dictation::Idle) {
            return Task::none();
        }
        self.state(id).dictation = Dictation::Starting { released: false };
        let path = self.wiring.launch.search_path();
        let out = self.take_file(id);
        ctx.pool.task(
            move || {
                let bin = speech::recorder(&path).ok_or(NO_RECORDER)?;
                Recorder::start(&bin, &out).map(Shared::new)
            },
            move |r| Msg::DictateStarted(id, r.unwrap_or_else(|| Err(LOST.into()))),
        )
    }

    pub(super) fn dictate_up(&mut self, id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        let Some(address) = self.wiring.speech() else {
            return Task::none();
        };
        let Some(s) = self.states.get_mut(&id) else {
            return Task::none();
        };
        match std::mem::take(&mut s.dictation) {
            Dictation::Starting { .. } => {
                s.dictation = Dictation::Starting { released: true };
                Task::none()
            }
            Dictation::Recording { rec, .. } => {
                s.dictation = Dictation::Hearing;
                ctx.pool.task(
                    move || {
                        let wav = rec.take().ok_or(LOST)?.stop()?;
                        speech::transcribe(&address, &wav)
                    },
                    move |r| Msg::Dictated(id, r.unwrap_or_else(|| Err(LOST.into()))),
                )
            }
            other => {
                s.dictation = other;
                Task::none()
            }
        }
    }

    pub(super) fn dictate_started(
        &mut self,
        id: TabId,
        got: Result<Shared<Recorder>, String>,
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        let held = self.model.tab(id).is_some()
            && matches!(self.dictation(id), Dictation::Starting { released: false });
        match got {
            Ok(rec) if held => {
                self.state(id).dictation = Dictation::Recording {
                    rec,
                    since: Instant::now(),
                };
                self.dictate_tick(id, ctx)
            }
            Ok(rec) => {
                if let Some(s) = self.states.get_mut(&id) {
                    s.dictation = Dictation::Idle;
                }
                ctx.pool.detach(move || drop(rec.take()));
                Task::none()
            }
            Err(why) => {
                if let Some(s) = self.states.get_mut(&id) {
                    s.dictation = Dictation::Idle;
                }
                self.dictation_note(id, format!("Dictation: {why}"), ctx)
            }
        }
    }

    pub(super) fn dictate_tick(&mut self, id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        if !matches!(self.dictation(id), Dictation::Recording { .. }) {
            return Task::none();
        }
        Task::perform(ctx.pool.sleep(TICK), move |()| Msg::DictateTick(id))
    }

    pub(super) fn dictated(
        &mut self,
        id: TabId,
        got: Result<String, String>,
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        if self.model.tab(id).is_none() {
            return Task::none();
        }
        self.state(id).dictation = Dictation::Idle;
        match got {
            Ok(text) if !text.is_empty() => {
                self.put_prompt(id, &text);
                Task::none()
            }
            Ok(_) => self.dictation_note(id, HEARD_NOTHING.to_owned(), ctx),
            Err(why) => self.dictation_note(id, format!("Dictation failed: {why}"), ctx),
        }
    }

    pub(super) fn cancel_dictation(&mut self, id: TabId, ctx: &Ctx<'_>) -> bool {
        let Some(s) = self.states.get_mut(&id) else {
            return false;
        };
        match std::mem::take(&mut s.dictation) {
            Dictation::Recording { rec, .. } => {
                ctx.pool.detach(move || drop(rec.take()));
                true
            }
            Dictation::Starting { .. } => {
                s.dictation = Dictation::Starting { released: true };
                true
            }
            other => {
                s.dictation = other;
                false
            }
        }
    }

    fn dictation_note(&mut self, id: TabId, note: String, ctx: &Ctx<'_>) -> Task<Msg> {
        let fx = self.model.note(id, note);
        Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)))
    }
}
