use iced::keyboard::{self, key::Named};
use iced::{Task, window};

use super::quick::QUICK_CHORD;
use super::strip;
use super::{App, Message, Overlay};
use crate::keymap::{self, Chord, Key};
use crate::pages::{Keys, menu_key};
use crate::views::projects;
use crate::views::repo::RepoView;
use crate::views::repo::model::{self as repo_model};
use crate::widgets::menu;

pub(super) fn chord_of(
    event: iced::Event,
    status: iced::event::Status,
    id: window::Id,
) -> Option<Message> {
    let iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        ..
    }) = event
    else {
        if let iced::Event::Keyboard(keyboard::Event::ModifiersChanged(m)) = event {
            return Some(Message::Modifiers(m));
        }
        if let iced::Event::Mouse(iced::mouse::Event::ButtonPressed(_)) = event {
            return Some(Message::Pressed);
        }
        return match event {
            iced::Event::Window(window::Event::Focused) => Some(Message::Focus(id, true)),
            iced::Event::Window(window::Event::Unfocused) => Some(Message::Focus(id, false)),
            _ => None,
        };
    };
    let key = match &key {
        keyboard::Key::Named(Named::Escape) => Key::Escape,
        keyboard::Key::Named(Named::Enter) => Key::Enter,
        keyboard::Key::Named(Named::ArrowUp) => Key::Up,
        keyboard::Key::Named(Named::ArrowDown) => Key::Down,
        keyboard::Key::Named(Named::ArrowLeft) => Key::Left,
        keyboard::Key::Named(Named::ArrowRight) => Key::Right,
        keyboard::Key::Named(Named::Delete) => Key::Delete,
        keyboard::Key::Named(Named::Space) => Key::Char(' '),
        keyboard::Key::Named(named) => Key::F(function_key(*named)?),
        keyboard::Key::Character(c) => {
            let ch = punct_of(physical_key)
                .or_else(|| key.to_latin(physical_key))
                .or_else(|| c.chars().next())?
                .to_lowercase()
                .next()?;
            Key::Char(ch)
        }
        keyboard::Key::Unidentified => return None,
    };
    let chord = Chord {
        ctrl: modifiers.command(),
        shift: modifiers.shift(),
        alt: modifiers.alt(),
        key,
    };
    if status == iced::event::Status::Captured && keymap::editor_takes(&chord) {
        return None;
    }
    Some(Message::Chord(chord, status))
}

pub(super) fn explorer_key(chord: &Chord) -> Option<repo_model::ExplorerKey> {
    use repo_model::ExplorerKey as K;
    if chord.alt || chord.shift {
        return None;
    }
    Some(match (chord.ctrl, chord.key) {
        (false, Key::Up) => K::Up,
        (false, Key::Down) => K::Down,
        (false, Key::Left) => K::Left,
        (false, Key::Right) => K::Right,
        (false, Key::Enter) => K::Enter,
        (false, Key::F(2)) => K::Rename,
        (false, Key::Delete) => K::Trash,
        (true, Key::Delete) => K::Delete,
        _ => return None,
    })
}

pub(super) fn changes_key(chord: &Chord) -> Option<repo_model::ChangesKey> {
    use repo_model::ChangesKey as K;
    if chord.ctrl || chord.alt || chord.shift {
        return None;
    }
    match chord.key {
        Key::Char(' ') => Some(K::Toggle),
        Key::Delete => Some(K::Discard),
        Key::Enter => Some(K::Open),
        _ => None,
    }
}

pub(super) fn history_key(
    chord: &Chord,
    status: iced::event::Status,
) -> Option<repo_model::HistoryKey> {
    use repo_model::HistoryKey as K;
    let free = status == iced::event::Status::Ignored;
    match (chord.ctrl, chord.shift, chord.alt, chord.key) {
        (false, false, false, Key::Up) => Some(K::Up),
        (false, false, false, Key::Down) => Some(K::Down),
        (false, false, false, Key::Enter) if free => Some(K::Enter),
        (true, false, false, Key::Char('c')) if free => Some(K::Copy),
        _ => None,
    }
}

pub(super) fn punct_of(physical: keyboard::key::Physical) -> Option<char> {
    use keyboard::key::{Code, Physical};
    match physical {
        Physical::Code(Code::Comma) => Some(','),
        Physical::Code(Code::Backquote) => Some('`'),
        Physical::Code(Code::Backslash) => Some('\\'),
        Physical::Code(Code::BracketLeft) => Some('['),
        Physical::Code(Code::BracketRight) => Some(']'),
        _ => None,
    }
}

pub(super) fn function_key(named: Named) -> Option<u8> {
    Some(match named {
        Named::F1 => 1,
        Named::F2 => 2,
        Named::F3 => 3,
        Named::F4 => 4,
        Named::F5 => 5,
        Named::F6 => 6,
        Named::F7 => 7,
        Named::F8 => 8,
        Named::F9 => 9,
        Named::F10 => 10,
        Named::F11 => 11,
        Named::F12 => 12,
        _ => return None,
    })
}

impl App {
    pub(super) fn on_chord(&mut self, chord: Chord, status: iced::event::Status) -> Task<Message> {
        let shell = |v: &RepoView| v.bottom_keys() || (!self.page_covers() && v.terminal_keys());
        if status == iced::event::Status::Captured
            && self.overlay.is_none()
            && self.selected().is_some_and(shell)
        {
            return Task::none();
        }
        if chord == QUICK_CHORD {
            return self.show_quick(None);
        }
        if let (Some(open), Some(key)) = (&mut self.tab_strip.strip_menu, menu_key(&chord)) {
            let items = strip::items(open.kind);
            return match open.nav.key(key, &items) {
                menu::Outcome::Act(act) => self.strip_pick(act),
                menu::Outcome::Close => {
                    self.tab_strip.strip_menu = None;
                    Task::none()
                }
                menu::Outcome::Stay => Task::none(),
            };
        }
        if self.rail.takes_keys() {
            let plain = !chord.ctrl && !chord.alt && !chord.shift;
            let msg = match (plain, chord.key) {
                (true, Key::Escape) => Some(projects::model::Msg::Escape),
                _ => menu_key(&chord).map(projects::model::Msg::MenuKey),
            };
            if let Some(msg) = msg {
                return self.rail.update(msg.into()).map(Message::Rail);
            }
        }
        let keys = Keys {
            chord: &chord,
            captured: status == iced::event::Status::Captured,
            overlay: self.overlay.is_some(),
        };
        if let Some(msg) = self.pages.chord(self.front_page(), &keys) {
            return self.page_msg(msg);
        }
        if let Some(key) = menu_key(&chord)
            && !self.page_covers()
            && self.overlay.is_none()
            && self.selected().is_some_and(|v| v.model.takes_keys())
        {
            return self.on_selected(|v| v.apply(repo_model::Msg::MenuKey(key)));
        }
        if self.overlay == Some(Overlay::Palette) && !chord.ctrl && !chord.alt {
            match chord.key {
                Key::Up => return self.palette.move_selection(-1),
                Key::Down => return self.palette.move_selection(1),
                Key::Enter => {
                    self.overlay = None;
                    return match self.palette.selected() {
                        Some(action) => self.perform(action),
                        None => Task::none(),
                    };
                }
                _ => {}
            }
        }
        if chord == Chord::ctrl(Key::Enter)
            && !self.page_covers()
            && self
                .selected()
                .is_some_and(|v| v.model.finding.finder().is_some())
        {
            let pick = repo_model::FinderMsg::PickSelected { pin: true };
            return self.on_selected(|v| v.apply(repo_model::Msg::Finder(pick)));
        }
        if self.overlay.is_none()
            && !self.page_covers()
            && self.selected().is_some_and(|v| {
                v.model.tabs.search_shown()
                    && (chord.alt || !v.model.explorer_takes_keys())
                    && !v.model.takes_keys()
                    && v.model.ask.is_none()
            })
            && let Some(msg) = keymap::search_msg(&chord, status == iced::event::Status::Captured)
        {
            return self.on_selected(|v| v.apply(repo_model::Msg::Search(msg)));
        }
        if self.overlay.is_none()
            && !self.page_covers()
            && self.selected().is_some_and(|v| {
                v.model.tabs.history_shown() && !v.model.takes_keys() && v.model.ask.is_none()
            })
            && let Some(key) = history_key(&chord, status)
        {
            let msg = repo_model::Msg::History(repo_model::HistoryMsg::Key(key));
            return self.on_selected(|v| v.apply(msg));
        }
        if let Some(key) = explorer_key(&chord)
            && status == iced::event::Status::Ignored
            && self.overlay.is_none()
            && !self.page_covers()
            && self
                .selected()
                .is_some_and(|v| v.model.explorer_takes_keys())
        {
            return self.on_selected(|v| v.apply(repo_model::Msg::ExplorerKey(key)));
        }
        if let Some(key) = changes_key(&chord)
            && status == iced::event::Status::Ignored
            && self.overlay.is_none()
            && !self.page_covers()
            && self
                .selected()
                .is_some_and(|v| v.model.changes_takes_keys())
        {
            return self.on_selected(|v| v.apply(repo_model::Msg::ChangesKey(key)));
        }
        match keymap::action_for(&chord) {
            Some(action) => self.perform(action),
            None => Task::none(),
        }
    }
}
