//! The app without its window: closed to the tray, the agents keep running, and what they ask
//! comes up in a small window of its own.

use iced::alignment::Vertical;
use iced::widget::{column, container, row, space};
use iced::{Element, Length, Point, Size, Task, keyboard, window};

use super::alerts::{self, CARD_W};
use super::{App, Message, boot};
use crate::kit;
use crate::kit::avatar::State;
use crate::notify::Target;
use crate::notify::delivery::Toast;
use crate::theme::{Look, color};
use crate::tray::{self, Event, Status};

/// Room for one card: its head, the project, a few lines of what is asked and the two buttons.
const CARD_H: f32 = 168.0;
const EDGE: f32 = 16.0;
/// Below a menu bar or a top panel.
const TOP: f32 = 40.0;
/// Tests drive the app without a desktop: the icon and the app's place on it are left alone.
const NATIVE: bool = !cfg!(test);

pub(crate) const DISMISS: &str = "Dismiss";

/// How the window was when it closed to the tray, so it opens that way again. Its position is
/// not kept: iced gives no way to tell, before the window exists, whether a saved one is on a
/// monitor that is still there, and the undecorated window could not be dragged back from
/// off-screen. The system places it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Placement {
    /// The size the window has when it is not maximized.
    pub(super) size: Size,
    pub(super) maximized: bool,
}

#[derive(Debug, Default)]
pub(super) struct Tray {
    /// `None` until the first update tried to put the icon up.
    pub(super) up: Option<bool>,
    shown: Option<Status>,
    /// The requests whose popup was dismissed: it opens again only for another one.
    snoozed: Vec<(Target, String)>,
    placed: Option<Placement>,
    /// The window that is being measured to close: it is still open, and an open request that
    /// comes before it is gone keeps it instead of opening a second one.
    closing: Option<window::Id>,
}

impl Tray {
    /// Whether the icon is there to come back from: asked of the platform each time, since a
    /// Linux panel can go away after the icon was put up.
    pub(super) fn is_up(&self) -> bool {
        self.up == Some(true) && (!NATIVE || tray::available())
    }
}

fn snooze_key(t: &Toast) -> (Target, String) {
    (t.target, t.request_id.clone())
}

fn popup_size(l: Look, cards: usize) -> Size {
    #[allow(
        clippy::cast_precision_loss,
        reason = "at most the three cards the toasts are capped at"
    )]
    let n = cards as f32;
    Size::new(
        CARD_W + kit::block::GAP * 2.0,
        l.ctrl() + n * CARD_H + (n + 2.0) * kit::block::GAP,
    )
}

fn top_right(window: Size, monitor: Size) -> Point {
    Point::new((monitor.width - window.width - EDGE).max(0.0), TOP)
}

fn popup_settings(l: Look, cards: usize) -> window::Settings {
    window::Settings {
        size: popup_size(l, cards),
        position: window::Position::SpecificWith(top_right),
        resizable: false,
        decorations: false,
        level: window::Level::AlwaysOnTop,
        exit_on_close_request: false,
        #[cfg(target_os = "linux")]
        platform_specific: window::settings::PlatformSpecific {
            application_id: "monochrome".into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

impl App {
    pub(super) fn tray_status(&self) -> Status {
        let mut status = Status::default();
        for (_, state) in self.agent_states() {
            match state {
                State::Working => status.working += 1,
                State::Waiting | State::Question => status.asking += 1,
                State::Done | State::Failed | State::Stopped | State::Idle | State::Ended => {}
            }
        }
        status
    }

    pub(super) fn sync_tray(&mut self) -> Task<Message> {
        if self.tray.up.is_none() {
            self.tray.up = Some(NATIVE && tray::start());
        }
        if self.tray.up == Some(true) {
            let now = self.tray_status();
            if self.tray.shown != Some(now) {
                self.tray.shown = Some(now);
                if NATIVE {
                    tray::show(now);
                }
            }
        }
        self.sync_popup()
    }

    /// `Wake` asks for nothing but the update that carries it, which reconciles what changed.
    pub(super) fn tray_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Open => self.show_main(),
            Event::Quit => self.quit_requested(),
            Event::Wake => Task::none(),
            Event::Lost => self.ensure_main(Task::none()),
        }
    }

    /// Closes the window and leaves the app in the tray: sessions, shells and refreshers go on.
    /// The window is measured first, to open again where it was.
    pub(super) fn close_to_tray(&mut self) -> Task<Message> {
        let Some(id) = self.main.take() else {
            return Task::none();
        };
        self.tray.closing = Some(id);
        self.focused = false;
        self.overlay = None;
        self.modifiers = keyboard::Modifiers::default();
        let released = Task::batch([self.workspace_released(), self.rail_released()]);
        if NATIVE {
            tray::foreground(false);
        }
        let measured = window::size(id).then(move |size| {
            window::is_maximized(id)
                .map(move |maximized| Message::Placed(id, Placement { size, maximized }))
        });
        Task::batch([released, measured])
    }

    /// The measurements are in: the window closes, unless it was asked for again meanwhile.
    pub(super) fn placed(&mut self, id: window::Id, now: Placement) -> Task<Message> {
        if self.tray.closing != Some(id) {
            return Task::none();
        }
        self.tray.closing = None;
        // A maximized window reports the screen's size, which is not a size to come back to.
        let size = if now.maximized {
            self.tray
                .placed
                .map_or_else(|| boot::window_settings(false).size, |p| p.size)
        } else {
            now.size
        };
        self.tray.placed = Some(Placement {
            size,
            maximized: now.maximized,
        });
        if NATIVE && self.popup.is_none() {
            tray::hide(true);
        }
        window::close(id)
    }

    /// The window as it was when it closed to the tray, or as it first opens.
    pub(super) fn main_settings(&self) -> window::Settings {
        // The look follows the setting live, so the window comes back as the fills expect it.
        let mut settings = boot::window_settings(self.look.glass);
        if let Some(p) = self.tray.placed {
            settings.size = p.size;
            settings.maximized = p.maximized;
        }
        settings
    }

    /// Opens the window again, or brings the open one to the front.
    pub(super) fn show_main(&mut self) -> Task<Message> {
        self.show_main_then(Task::none())
    }

    /// Like `show_main`; `then` runs once the window is there to take widget operations.
    pub(super) fn show_main_then(&mut self, then: Task<Message>) -> Task<Message> {
        match self.main {
            Some(id) => Task::batch([window::minimize(id, false), window::gain_focus(id), then]),
            None => self.open_main(then),
        }
    }

    /// The window, when something has to be shown in it and it may be closed; `then` runs once
    /// it is there.
    pub(super) fn ensure_main(&mut self, then: Task<Message>) -> Task<Message> {
        if self.main.is_some() {
            then
        } else {
            self.open_main(then)
        }
    }

    /// Widget operations reach only windows that exist, so what lays out or focuses the new
    /// window waits for it to open.
    fn open_main(&mut self, then: Task<Message>) -> Task<Message> {
        self.tray.snoozed.clear();
        if NATIVE {
            tray::foreground(true);
        }
        if let Some(id) = self.tray.closing.take() {
            // Still open, as it was: its measurements are stale and it stays.
            self.main = Some(id);
            return Task::batch([
                window::minimize(id, false),
                window::gain_focus(id),
                self.relayout_selected(),
                then,
            ]);
        }
        let (id, open) = window::open(self.main_settings());
        self.main = Some(id);
        let ready = Task::batch([window::gain_focus(id), self.relayout_selected(), then]);
        open.discard().chain(ready)
    }

    pub(super) fn on_main(&self, f: impl FnOnce(window::Id) -> Task<Message>) -> Task<Message> {
        self.main.map_or_else(Task::none, f)
    }

    pub(super) fn window_closing(&mut self, id: window::Id) -> Task<Message> {
        if self.main == Some(id) {
            self.close_requested()
        } else if self.is_popup(id) {
            self.dismiss_popup()
        } else {
            Task::none()
        }
    }

    /// Closes the popup and keeps it closed for what it showed.
    fn dismiss_popup(&mut self) -> Task<Message> {
        self.tray.snoozed = self.toasts().iter().map(snooze_key).collect();
        self.close_popup()
    }

    /// The cards the popup shows: what the agents ask while the window is closed, unless the
    /// popup was dismissed for every one of them.
    fn popup_cards(&mut self) -> usize {
        if self.main.is_some() || !self.tray.is_up() {
            return 0;
        }
        let toasts = self.toasts();
        let snoozed = &mut self.tray.snoozed;
        snoozed.retain(|s| toasts.iter().any(|t| snooze_key(t) == *s));
        if toasts.iter().all(|t| snoozed.contains(&snooze_key(t))) {
            0
        } else {
            toasts.len()
        }
    }

    /// A popup that resizes keeps its bottom edge on macOS and grows into the menu bar, so a
    /// popup of another size is a new window.
    fn sync_popup(&mut self) -> Task<Message> {
        let cards = self.popup_cards();
        match self.popup {
            Some((_, shown)) if shown == cards => Task::none(),
            None if cards == 0 => Task::none(),
            Some(_) if cards == 0 => self.close_popup(),
            shown => {
                let close = shown.map_or_else(Task::none, |(id, _)| window::close(id));
                if NATIVE {
                    tray::hide(false);
                }
                let (id, open) = window::open(popup_settings(self.look, cards));
                self.popup = Some((id, cards));
                Task::batch([close, open.discard()])
            }
        }
    }

    /// With the window closed too, the app that had the keyboard before gets it back.
    fn close_popup(&mut self) -> Task<Message> {
        let Some((id, _)) = self.popup.take() else {
            return Task::none();
        };
        if NATIVE && self.main.is_none() {
            tray::hide(true);
        }
        window::close(id)
    }

    pub(super) fn is_popup(&self, id: window::Id) -> bool {
        self.popup.is_some_and(|(popup, _)| popup == id)
    }

    pub(super) fn popup_view(&self, id: window::Id) -> Element<'_, Message> {
        let l = self.look;
        let head = row![
            space().width(Length::Fill),
            kit::button::ghost(l, DISMISS, Some(Message::Closing(id))),
        ]
        .align_y(Vertical::Center);
        let cards = column(self.toasts().into_iter().map(|t| alerts::toast_card(l, t)))
            .spacing(kit::block::GAP);
        container(column![head, kit::scroll::vertical(cards)].spacing(kit::block::GAP))
            .padding(kit::block::GAP)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(color(l.bg()).into()),
                ..container::Style::default()
            })
            .into()
    }

    pub(super) fn view_of(&self, id: window::Id) -> Element<'_, Message> {
        if self.is_popup(id) {
            self.popup_view(id)
        } else {
            self.view()
        }
    }
}
