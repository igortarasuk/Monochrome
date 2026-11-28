use super::{Effect, RepoModel};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Generate {
    Commit,
    Mr,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Generated {
    Commit(String),
    Mr { title: String, body: String },
}

pub(crate) const GENERATING: &str = "Asking the session…";
const NOTHING_STAGED: &str = "Generate a message: nothing is staged";
const NO_CARD: &str = "Generate the merge request text: open the Create MR card first";
const CARD_GONE: &str = "The Create MR card closed before the text came";

impl RepoModel {
    pub(crate) fn generating(&self) -> Option<Generate> {
        self.generating
    }

    pub(crate) fn generate_note(&self, kind: Generate) -> Option<&str> {
        self.generate_note
            .as_ref()
            .filter(|(k, _)| *k == kind)
            .map(|(_, n)| n.as_str())
    }

    pub(crate) fn generate_refusal(&self, kind: Generate) -> Option<&'static str> {
        if self.generating.is_some() {
            return Some(GENERATING);
        }
        match kind {
            Generate::Commit => self
                .snapshot
                .as_ref()
                .is_none_or(|s| s.staged.is_empty())
                .then_some(NOTHING_STAGED),
            Generate::Mr => self.confirm_mr.is_none().then_some(NO_CARD),
        }
    }

    pub(super) fn generate(&mut self, kind: Generate) -> Vec<Effect> {
        if let Some(why) = self.generate_refusal(kind) {
            self.generate_note = Some((kind, why.to_owned()));
            return Vec::new();
        }
        self.generating = Some(kind);
        self.generate_note = None;
        vec![Effect::Generate(kind)]
    }

    pub(super) fn generated(&mut self, kind: Generate, r: Result<Generated, String>) {
        if self.generating != Some(kind) {
            return;
        }
        self.generating = None;
        match r {
            Ok(Generated::Commit(text)) => {
                self.message = text;
                self.message_epoch = self.message_epoch.wrapping_add(1);
            }
            Ok(Generated::Mr { title, body }) => match self.confirm_mr.as_mut() {
                Some(ask) => {
                    ask.title = title;
                    ask.body = body;
                }
                None => self.generate_note = Some((kind, CARD_GONE.to_owned())),
            },
            Err(why) => self.generate_note = Some((kind, why)),
        }
    }
}

#[cfg(test)]
mod tests;
