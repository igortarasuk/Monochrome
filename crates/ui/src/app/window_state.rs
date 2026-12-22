use super::{keyboard, tray};

pub(super) struct WindowState {
    pub(super) main: Option<iced::window::Id>,
    pub(super) popup: Option<(iced::window::Id, usize)>,
    pub(super) tray: tray::Tray,
    pub(super) focused: bool,
    pub(super) modifiers: keyboard::Modifiers,
    pub(super) quit: Option<bool>,
}
