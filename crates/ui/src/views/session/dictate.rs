use std::path::PathBuf;

use iced::Task;
use mono_agents::speech::{self, Recorder};

use super::model::TabId;
use super::{Ctx, Msg, SessionView, Shared};

pub(super) const DICTATE_TIP: &str = "Dictate: click to record, click again to insert the text";
pub(super) const STOP_TIP: &str = "Stop and insert the text (Esc cancels)";
pub(super) const HEARING_TIP: &str = "Turning the recording into text";
pub(super) const RECORDING: &str = "recording · Esc cancels";
pub(super) const HEARING: &str = "transcribing…";
pub(super) const NO_RECORDER: &str = "pw-record is not on PATH; dictation records through PipeWire";
pub(super) const HEARD_NOTHING: &str = "Dictation heard nothing.";
const LOST: &str = "the dictation job stopped";

#[derive(Default)]
pub(super) enum Dictation {
    #[default]
    Idle,
    Starting,
    Recording(Shared<Recorder>),
    Hearing,
}

impl SessionView {
    pub(super) fn dictation(&self, id: TabId) -> &Dictation {
        const IDLE: &Dictation = &Dictation::Idle;
        self.states.get(&id).map_or(IDLE, |s| &s.dictation)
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

    pub(super) fn dictate(&mut self, id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        let Some(address) = self.wiring.speech() else {
            return Task::none();
        };
        match std::mem::take(&mut self.state(id).dictation) {
            Dictation::Idle => {
                self.state(id).dictation = Dictation::Starting;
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
            Dictation::Recording(rec) => {
                self.state(id).dictation = Dictation::Hearing;
                ctx.pool.task(
                    move || {
                        let wav = rec.take().ok_or(LOST)?.stop()?;
                        speech::transcribe(&address, &wav)
                    },
                    move |r| Msg::Dictated(id, r.unwrap_or_else(|| Err(LOST.into()))),
                )
            }
            other => {
                self.state(id).dictation = other;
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
        let wanted =
            self.model.tab(id).is_some() && matches!(self.dictation(id), Dictation::Starting);
        match got {
            Ok(rec) if wanted => {
                self.state(id).dictation = Dictation::Recording(rec);
                Task::none()
            }
            Ok(rec) => {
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
            Dictation::Recording(rec) => {
                ctx.pool.detach(move || drop(rec.take()));
                true
            }
            Dictation::Starting => true,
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
