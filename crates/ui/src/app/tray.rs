use iced::alignment::Vertical;
use iced::widget::{column, container, row, space};
use iced::{Element, Length, Point, Size, Task, keyboard, window};

use super::alerts::{self, CARD_W};
use super::{App, Message, WindowState, boot};
use crate::kit;
use crate::kit::avatar::State;
use crate::notify::Target;
use crate::notify::delivery::Toast;
use crate::theme::{Look, color};
use crate::tray::{self, Event, Status};

const CARD_H: f32 = 168.0;
const EDGE: f32 = 16.0;
const TOP: f32 = 40.0;
const NATIVE: bool = !cfg!(test);

pub(crate) const DISMISS: &str = "Dismiss";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Placement {
    pub(super) size: Size,
    pub(super) maximized: bool,
}

#[derive(Debug, Default)]
pub(super) struct Tray {
    pub(super) up: Option<bool>,
    shown: Option<Status>,
    snoozed: Vec<(Target, String)>,
    placed: Option<Placement>,
    closing: Option<window::Id>,
}

impl Tray {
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
        if self.window_state.tray.up.is_none() {
            self.window_state.tray.up = Some(NATIVE && tray::start());
        }
        if self.window_state.tray.up == Some(true) {
            let now = self.tray_status();
            if self.window_state.tray.shown != Some(now) {
                self.window_state.tray.shown = Some(now);
                if NATIVE {
                    tray::show(now);
                }
            }
        }
        self.sync_popup()
    }

    pub(super) fn tray_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Open => self.show_main(),
            Event::Quit => self.quit_requested(),
            Event::Wake => Task::none(),
            Event::Lost => self.ensure_main(Task::none()),
        }
    }

    pub(super) fn close_to_tray(&mut self) -> Task<Message> {
        let Some(id) = self.window_state.main.take() else {
            return Task::none();
        };
        self.window_state.tray.closing = Some(id);
        self.window_state.focused = false;
        self.overlay = None;
        self.window_state.modifiers = keyboard::Modifiers::default();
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

    pub(super) fn main_settings(&self) -> window::Settings {
        let mut settings = boot::window_settings(self.look.glass);
        if let Some(p) = self.window_state.tray.placed {
            settings.size = p.size;
            settings.maximized = p.maximized;
        }
        settings
    }

    pub(super) fn show_main(&mut self) -> Task<Message> {
        self.show_main_then(Task::none())
    }

    pub(super) fn show_main_then(&mut self, then: Task<Message>) -> Task<Message> {
        match self.window_state.main {
            Some(id) => Task::batch([window::minimize(id, false), window::gain_focus(id), then]),
            None => self.open_main(then),
        }
    }

    pub(super) fn ensure_main(&mut self, then: Task<Message>) -> Task<Message> {
        if self.window_state.main.is_some() {
            then
        } else {
            self.open_main(then)
        }
    }

    fn open_main(&mut self, then: Task<Message>) -> Task<Message> {
        self.window_state.tray.snoozed.clear();
        if NATIVE {
            tray::foreground(true);
        }
        if let Some(id) = self.window_state.tray.closing.take() {
            self.window_state.main = Some(id);
            return Task::batch([
                window::minimize(id, false),
                window::gain_focus(id),
                self.relayout_selected(),
                then,
            ]);
        }
        let (id, open) = window::open(self.main_settings());
        self.window_state.main = Some(id);
        let ready = Task::batch([window::gain_focus(id), self.relayout_selected(), then]);
        open.discard().chain(ready)
    }

    pub(super) fn window_closing(&mut self, id: window::Id) -> Task<Message> {
        if self.window_state.main == Some(id) {
            self.close_requested()
        } else if self.window_state.is_popup(id) {
            self.dismiss_popup()
        } else {
            Task::none()
        }
    }

    fn dismiss_popup(&mut self) -> Task<Message> {
        self.window_state.tray.snoozed = self.toasts().iter().map(snooze_key).collect();
        self.window_state.close_popup()
    }

    fn popup_cards(&mut self) -> usize {
        if self.window_state.main.is_some() || !self.window_state.tray.is_up() {
            return 0;
        }
        let toasts = self.toasts();
        let snoozed = &mut self.window_state.tray.snoozed;
        snoozed.retain(|s| toasts.iter().any(|t| snooze_key(t) == *s));
        if toasts.iter().all(|t| snoozed.contains(&snooze_key(t))) {
            0
        } else {
            toasts.len()
        }
    }

    fn sync_popup(&mut self) -> Task<Message> {
        let cards = self.popup_cards();
        match self.window_state.popup {
            Some((_, shown)) if shown == cards => Task::none(),
            None if cards == 0 => Task::none(),
            Some(_) if cards == 0 => self.window_state.close_popup(),
            shown => {
                let close = shown.map_or_else(Task::none, |(id, _)| window::close(id));
                if NATIVE {
                    tray::hide(false);
                }
                let (id, open) = window::open(popup_settings(self.look, cards));
                self.window_state.popup = Some((id, cards));
                Task::batch([close, open.discard()])
            }
        }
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
        if self.window_state.is_popup(id) {
            self.popup_view(id)
        } else {
            self.view()
        }
    }
}

impl WindowState {
    pub(super) fn placed(&mut self, id: window::Id, now: Placement) -> Task<Message> {
        if self.tray.closing != Some(id) {
            return Task::none();
        }
        self.tray.closing = None;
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

    pub(super) fn on_main(&self, f: impl FnOnce(window::Id) -> Task<Message>) -> Task<Message> {
        self.main.map_or_else(Task::none, f)
    }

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
}
