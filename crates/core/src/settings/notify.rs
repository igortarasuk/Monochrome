use crate::domain::RepoId;

use super::{Key, Result, Scope, Setting, Settings};

pub(super) const SOUNDS: Key<bool> = Key::new(Setting::Sounds, yes);
pub(super) const BANNERS: Key<bool> = Key::new(Setting::Banners, bool::default);
pub(super) const AGENT_DONE: Key<bool> = Key::new(Setting::NotifyAgentDone, yes);
pub(super) const NEEDS_INPUT: Key<bool> = Key::new(Setting::NotifyNeedsInput, yes);
pub(super) const CI_FAILED: Key<bool> = Key::new(Setting::NotifyCiFailed, yes);

fn yes() -> bool {
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotifySettings {
    pub sounds: bool,
    pub banners: bool,
    pub agent_done: bool,
    pub needs_input: bool,
    pub ci_failed: bool,
}

impl NotifySettings {
    pub fn load(settings: &Settings, repo: Option<RepoId>) -> Result<Self> {
        let g = Scope::Global;
        let here = repo.map_or(Scope::Global, Scope::Repo);
        Ok(Self {
            sounds: settings.get(&g, &SOUNDS)?,
            banners: settings.get(&g, &BANNERS)?,
            agent_done: settings.get(&here, &AGENT_DONE)?,
            needs_input: settings.get(&here, &NEEDS_INPUT)?,
            ci_failed: settings.get(&here, &CI_FAILED)?,
        })
    }
}
