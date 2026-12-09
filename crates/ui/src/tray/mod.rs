//! The tray icon: where the app lives while its window is closed.
//!
//! The platform half owns the icon and its menu; this half is what the app sees: start it once,
//! tell it what the agents do, and listen for what its menu and the desktop ask.

pub(crate) mod art;

use std::sync::Mutex;

use iced::futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use iced::futures::{Stream, StreamExt, stream};

use art::Mood;

/// What the agents of every open project do, as the icon shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Status {
    pub(crate) working: usize,
    pub(crate) asking: usize,
}

impl Status {
    /// An answer is owed before work is shown: the first is the one that needs the engineer.
    pub(crate) fn mood(self, tick: u8) -> Mood {
        if self.asking > 0 {
            Mood::Asking
        } else if self.working > 0 {
            Mood::Working(tick % art::PHASES)
        } else {
            Mood::Idle
        }
    }

    pub(crate) fn line(self) -> String {
        let agents = |n: usize| if n == 1 { "agent" } else { "agents" };
        match (self.asking, self.working) {
            (0, 0) => "No agents running".to_owned(),
            (0, w) => format!("{w} {} working", agents(w)),
            (a, 0) => format!("{a} {} waiting for you", agents(a)),
            (a, w) => format!("{a} waiting for you, {w} working"),
        }
    }
}

/// What the icon's menu, or the desktop, asks of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    Open,
    Quit,
    /// Something changed outside the app's messages: with no window open nothing else would
    /// run the update that picks it up.
    Wake,
    /// The tray went away and stayed away: a closed window has to come back, or the app is
    /// out of reach.
    #[cfg_attr(
        not(target_os = "linux"),
        allow(dead_code, reason = "only a Linux panel can leave while the app runs")
    )]
    Lost,
}

pub(crate) const OPEN: &str = "Open Monochrome";
pub(crate) const QUIT: &str = "Quit Monochrome";

struct Wire {
    tx: UnboundedSender<Event>,
    rx: Option<UnboundedReceiver<Event>>,
}

impl Wire {
    fn new() -> Self {
        let (tx, rx) = mpsc::unbounded();
        Self { tx, rx: Some(rx) }
    }
}

/// From the menu's callbacks (D-Bus threads on Linux, `AppKit` on macOS) to the subscription.
static WIRE: Mutex<Option<Wire>> = Mutex::new(None);

fn send(event: Event) {
    if let Ok(mut wire) = WIRE.lock() {
        let _ = wire.get_or_insert_with(Wire::new).tx.unbounded_send(event);
    }
}

/// Runs an update from a native callback, such as a click on a notification.
pub(crate) fn wake() {
    send(Event::Wake);
}

/// The receiver on loan to a subscription; it goes back to the wire when the stream is dropped,
/// so a subscription started again still hears the menu.
struct Lease(Option<UnboundedReceiver<Event>>);

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(rx) = self.0.take()
            && let Ok(mut wire) = WIRE.lock()
        {
            wire.get_or_insert_with(Wire::new).rx.get_or_insert(rx);
        }
    }
}

/// The menu's requests; one subscription at a time holds the receiver.
pub(crate) fn events() -> impl Stream<Item = Event> {
    let rx = WIRE
        .lock()
        .ok()
        .and_then(|mut wire| wire.get_or_insert_with(Wire::new).rx.take());
    if rx.is_none() {
        tracing::warn!("the tray menu is already heard by another subscription");
    }
    stream::unfold(Lease(rx), |mut lease| async move {
        let event = lease.0.as_mut()?.next().await?;
        Some((event, lease))
    })
}

#[cfg(target_os = "macos")]
#[allow(
    unsafe_code,
    reason = "the AppKit status item and its menu are Objective-C objects, called through objc2"
)]
mod macos;

#[cfg(target_os = "macos")]
pub(crate) use macos::{available, foreground, hide, show, start};

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
pub(crate) use linux::{available, foreground, hide, show, start};

/// Puts the icon up. `false` when the desktop has no tray: the app then quits with its window.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn start() -> bool {
    false
}

/// Whether the icon is there now; the window is closed to it only then.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn available() -> bool {
    false
}

/// The platform animates the icon itself while an agent works.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn show(_: Status) {}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn foreground(_: bool) {}

/// `true` hands the keyboard back to the app used before once nothing of ours is on screen;
/// `false` undoes that before a window of ours shows.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn hide(_: bool) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_owed_answer_is_shown_before_work() {
        let s = |working, asking| Status { working, asking };
        assert_eq!(s(0, 0).mood(3), Mood::Idle);
        assert_eq!(s(2, 0).mood(1), Mood::Working(1));
        assert_eq!(s(2, 0).mood(art::PHASES + 1), Mood::Working(1));
        assert_eq!(s(2, 1).mood(1), Mood::Asking);
    }

    #[test]
    fn the_menu_line_counts_agents() {
        let s = |working, asking| Status { working, asking }.line();
        assert_eq!(s(0, 0), "No agents running");
        assert_eq!(s(1, 0), "1 agent working");
        assert_eq!(s(3, 0), "3 agents working");
        assert_eq!(s(0, 1), "1 agent waiting for you");
        assert_eq!(s(2, 2), "2 waiting for you, 2 working");
    }

    #[test]
    fn a_stream_started_again_hears_the_menu() {
        use iced::futures::executor::block_on;
        drop(Box::pin(events()));
        let mut again = Box::pin(events());
        send(Event::Wake);
        assert_eq!(block_on(again.next()), Some(Event::Wake));
    }
}
