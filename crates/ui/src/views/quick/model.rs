use mono_core::domain::{MonoId, RepoId};

pub(crate) const LINE_MAX: usize = 2_000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum State {
    #[default]
    Idle,
    Sending,
    Sent,
    Failed(String),
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Show(Option<String>),
    Loaded(Result<Vec<(MonoId, String)>, String>),
    Pick(MonoId),
    Text(String),
    Send,
    Submit,
    Requested(Result<i64, String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    Load,
    Request {
        mono: MonoId,
        repo: Option<RepoId>,
        prompt: String,
    },
    Start(i64),
    Focus,
    Select,
}

#[derive(Debug, Default)]
pub(crate) struct Model {
    pub(crate) monos: Vec<(MonoId, String)>,
    pub(crate) picked: Option<MonoId>,
    pub(crate) text: String,
    pub(crate) repo: Option<RepoId>,
    pub(crate) state: State,
    pub(crate) socket: Option<String>,
    pub(crate) hint: bool,
}

impl Model {
    pub(crate) fn refusal(&self) -> Option<&'static str> {
        if self.state == State::Sending {
            Some("sending…")
        } else if self.picked.is_none() {
            Some("pick a Mono")
        } else if self.text.trim().is_empty() {
            Some("write a question")
        } else {
            None
        }
    }

    pub(crate) fn guarded(&self) -> bool {
        self.socket
            .as_deref()
            .is_some_and(|s| self.text.contains(s.trim()))
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Show(text) => {
                self.state = State::Idle;
                self.hint = false;
                let Some(t) = text.filter(|t| !t.trim().is_empty()) else {
                    return vec![Effect::Load, Effect::Focus];
                };
                self.text = t.chars().take(LINE_MAX).collect();
                self.socket = Some(self.text.clone());
                return vec![Effect::Load, Effect::Focus, Effect::Select];
            }
            Msg::Loaded(Ok(list)) => {
                if self.picked.is_none_or(|p| !list.iter().any(|m| m.0 == p)) {
                    self.picked = list.first().map(|m| m.0);
                }
                self.monos = list;
            }
            Msg::Pick(id) => self.picked = Some(id),
            Msg::Text(t) => {
                self.text = t.chars().take(LINE_MAX).collect();
                self.hint = false;
                if !self.guarded() {
                    self.socket = None;
                }
            }
            Msg::Submit if self.guarded() => self.hint = true,
            Msg::Send | Msg::Submit => {
                if self.refusal().is_none()
                    && let Some(mono) = self.picked
                {
                    self.state = State::Sending;
                    self.socket = None;
                    self.hint = false;
                    return vec![Effect::Request {
                        mono,
                        repo: self.repo,
                        prompt: self.text.trim().to_owned(),
                    }];
                }
            }
            Msg::Requested(Ok(id)) => {
                self.state = State::Sent;
                self.text.clear();
                return vec![Effect::Start(id)];
            }
            Msg::Loaded(Err(e)) | Msg::Requested(Err(e)) => self.state = State::Failed(e),
        }
        Vec::new()
    }
}
