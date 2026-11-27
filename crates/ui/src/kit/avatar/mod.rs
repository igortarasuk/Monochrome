mod sprites;
#[cfg(test)]
mod tests;
mod view;

pub(crate) use self::view::{Face, side, view};
use crate::theme::Look;

pub(crate) const GRID: usize = 16;

pub(crate) const PLATE: usize = 2;

pub(crate) const FPS: u32 = 8;

pub(crate) type Frame = [[u8; GRID]; GRID];

pub(crate) mod tone {
    pub(crate) const CLEAR: u8 = 0;
    pub(crate) const INK: u8 = 1;
    pub(crate) const BODY: u8 = 2;
    pub(crate) const LIGHT: u8 = 3;
    pub(crate) const ACCENT: u8 = 4;
    pub(crate) const MARK: u8 = 5;
    pub(crate) const DARK: u8 = 6;
    pub(crate) const ACCENT_DIM: u8 = 7;
    #[cfg(test)]
    pub(crate) const MAX: u8 = ACCENT_DIM;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Animal {
    Cat,
    Dog,
    Fox,
    Owl,
    Hamster,
    Chinchilla,
    Rat,
    Hedgehog,
}

pub(crate) const NAMES: [&str; 8] = mono_core::domain::AVATAR_NAMES;

impl Animal {
    pub(crate) const ALL: [Animal; 8] = [
        Animal::Cat,
        Animal::Dog,
        Animal::Fox,
        Animal::Owl,
        Animal::Hamster,
        Animal::Chinchilla,
        Animal::Rat,
        Animal::Hedgehog,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Animal::Cat => NAMES[0],
            Animal::Dog => NAMES[1],
            Animal::Fox => NAMES[2],
            Animal::Owl => NAMES[3],
            Animal::Hamster => NAMES[4],
            Animal::Chinchilla => NAMES[5],
            Animal::Rat => NAMES[6],
            Animal::Hedgehog => NAMES[7],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum State {
    Working,
    Waiting,
    Question,
    Done,
    Failed,
    Stopped,
    Idle,
    Ended,
}

impl State {
    pub(crate) const ALL: [State; 8] = [
        State::Working,
        State::Waiting,
        State::Question,
        State::Done,
        State::Failed,
        State::Stopped,
        State::Idle,
        State::Ended,
    ];

    pub(crate) fn frame_count(self) -> usize {
        match self {
            State::Working | State::Waiting | State::Question => 4,
            State::Done => 16,
            State::Failed | State::Stopped | State::Idle | State::Ended => 1,
        }
    }

    pub(crate) fn moves(self) -> bool {
        self.frame_count() > 1
    }
}

pub(crate) fn frames(animal: Animal, state: State) -> &'static [Frame] {
    sprites::frames(animal, state)
}

pub(crate) fn frame_at(animal: Animal, state: State, tick: u64) -> &'static Frame {
    let all = frames(animal, state);
    let len = u64::try_from(all.len()).unwrap_or(1).max(1);
    let ix = usize::try_from(tick % len).unwrap_or(0);
    &all[ix]
}

pub(crate) fn animal_for(name: &str) -> Option<Animal> {
    Animal::ALL.into_iter().find(|a| a.name() == name)
}

pub(crate) fn animal_of(stored: Option<&str>, auto_from: &str) -> Animal {
    stored
        .and_then(animal_for)
        .unwrap_or_else(|| auto_pick(auto_from))
}

const FNV_BASIS: u32 = 2_166_136_261;
const FNV_PRIME: u32 = 16_777_619;

fn fnv1a(text: &str) -> u32 {
    text.bytes()
        .fold(FNV_BASIS, |h, b| (h ^ u32::from(b)).wrapping_mul(FNV_PRIME))
}

pub(crate) fn auto_pick(project_name: &str) -> Animal {
    let ix = usize::try_from(fnv1a(project_name) % 8).unwrap_or(0);
    Animal::ALL[ix]
}

pub(crate) fn tone_rgb(l: Look, t: u8, state: State, accent: u32) -> Option<u32> {
    use crate::theme;
    let tone = match t {
        tone::INK => Some(theme::BG_BLACK),
        tone::BODY => Some(theme::UNTRACKED),
        tone::LIGHT => Some(theme::TEXT),
        tone::DARK => Some(theme::TEXT_FAINT),
        tone::ACCENT => Some(accent),
        tone::ACCENT_DIM => Some(mix(accent, theme::BG_BLACK, 28)),
        tone::MARK => Some(match state {
            State::Waiting => theme::WAITING,
            State::Question => theme::QUESTION,
            State::Failed => theme::FAILED,
            State::Stopped => theme::IDLE,
            State::Done => theme::DONE,
            State::Working | State::Idle | State::Ended => theme::TEXT,
        }),
        _ => None,
    };
    tone.map(|c| l.themed(c))
}

fn mix(a: u32, b: u32, percent: u32) -> u32 {
    let channel = |shift: u32| {
        let (x, y) = ((a >> shift) & 0xff, (b >> shift) & 0xff);
        ((x * (100 - percent) + y * percent) / 100) << shift
    };
    channel(16) | channel(8) | channel(0)
}
