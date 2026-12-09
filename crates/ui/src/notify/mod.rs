pub(crate) mod delivery;
pub(crate) mod sound;

use std::sync::mpsc::{self, Receiver};

pub(crate) use delivery::{Event, Permission, Target};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Notice {
    pub(crate) tag: String,
    pub(crate) subtitle: String,
    pub(crate) body: String,
    pub(crate) sound: bool,
}

#[cfg(target_os = "macos")]
#[allow(
    unsafe_code,
    reason = "the UserNotifications and AppKit calls are Objective-C"
)]
mod macos;

#[cfg(target_os = "macos")]
pub(crate) use macos::{
    drain_clicks, initialize, open_settings, permission, queue_click, request_permission,
    set_dock_badge, show,
};

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
pub(crate) use linux::{
    drain_clicks, initialize, open_settings, permission, queue_click, request_permission,
    set_dock_badge, show,
};

/// A click on a notification, from a native callback: left for the next update, which the wake
/// runs, since with the window closed nothing else would.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn clicked(target: Target) {
    queue_click(target);
    crate::tray::wake();
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn initialize(_: &mono_core::environment::Launch) -> bool {
    false
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn permission() -> Receiver<Permission> {
    resolved(Permission::Unsupported)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn request_permission() -> Receiver<Permission> {
    permission()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn show(_: Notice) -> Receiver<Result<(), String>> {
    resolved(Err("system notifications are macOS and Linux only".into()))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn drain_clicks() -> Vec<Target> {
    Vec::new()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn set_dock_badge(_: usize) {}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn open_settings() -> Result<(), String> {
    Err("notification settings are macOS and Linux only".into())
}

fn resolved<T>(value: T) -> Receiver<T> {
    let (tx, rx) = mpsc::channel();
    let _ = tx.send(value);
    rx
}
