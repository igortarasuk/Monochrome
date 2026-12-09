use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};

use mono_core::environment::Launch;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::Value;

use super::{Notice, Permission, Target, resolved};

const SERVICE: &str = "org.freedesktop.Notifications";
const OBJECT: &str = "/org/freedesktop/Notifications";
const LAUNCHER: &str = "com.canonical.Unity.LauncherEntry";
const LAUNCHER_OBJECT: &str = "/com/canonical/unity/launcherentry/monochrome";
const DESKTOP_ENTRY: &str = "monochrome";
const DEFAULT_ACTION: &str = "default";
const SHOW: &str = "show";
const NEW_MESSAGE_SOUND: &str = "message-new-instant";
const NO_SERVER: &str = "no notification server on the session bus";
const NOT_ALLOWED: &str = "system notifications are not allowed";
const SETTINGS_APP: &str = "/usr/bin/systemsettings";
const SETTINGS_PAGE: &str = "kcm_notifications";

static CLICKS: Mutex<VecDeque<Target>> = Mutex::new(VecDeque::new());
static SHOWN: Mutex<Option<HashMap<u32, Target>>> = Mutex::new(None);
static BUS: OnceLock<Option<Connection>> = OnceLock::new();
static BRIDGE: OnceLock<Bridge> = OnceLock::new();

/// What `initialize` hands the bridge: the dock badge channel and the Plasma settings file.
struct Bridge {
    badge: Sender<usize>,
    plasma_rc: Option<PathBuf>,
}

fn bus() -> Option<&'static Connection> {
    BUS.get_or_init(|| Connection::session().ok()).as_ref()
}

fn server(bus: &Connection) -> Option<Proxy<'static>> {
    Proxy::new(bus, SERVICE, OBJECT, SERVICE).ok()
}

fn plasma_rc() -> Option<PathBuf> {
    BRIDGE.get()?.plasma_rc.clone()
}

pub(crate) fn popups_off(rc: &str) -> bool {
    let section = format!("[Applications][{DESKTOP_ENTRY}]");
    let mut inside = false;
    for line in rc.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == section;
        } else if inside
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "ShowPopups"
        {
            return value.trim() == "false";
        }
    }
    false
}

fn allowed(rc: Option<&Path>) -> bool {
    let mut text = String::new();
    let read = rc
        .and_then(|p| std::fs::File::open(p).ok())
        .is_some_and(|mut f| f.read_to_string(&mut text).is_ok());
    !(read && popups_off(&text))
}

fn current() -> Permission {
    let reachable = bus()
        .and_then(server)
        .is_some_and(|p| p.call_method("GetServerInformation", &()).is_ok());
    if !reachable {
        Permission::Unsupported
    } else if allowed(plasma_rc().as_deref()) {
        Permission::Granted
    } else {
        Permission::Denied
    }
}

fn listen(bus: &'static Connection) {
    let Some(proxy) = server(bus) else { return };
    let Ok(signals) = proxy.receive_all_signals() else {
        return;
    };
    for message in signals {
        let header = message.header();
        let Some(member) = header.member() else {
            continue;
        };
        match member.as_str() {
            "ActionInvoked" => {
                let Ok((id, action)) = message.body().deserialize::<(u32, String)>() else {
                    continue;
                };
                if action != DEFAULT_ACTION && action != SHOW {
                    continue;
                }
                let target = SHOWN
                    .lock()
                    .ok()
                    .and_then(|mut shown| shown.as_mut()?.remove(&id));
                if let Some(target) = target {
                    super::clicked(target);
                }
            }
            "NotificationClosed" => {
                if let Ok((id, _)) = message.body().deserialize::<(u32, u32)>()
                    && let Ok(mut shown) = SHOWN.lock()
                    && let Some(shown) = shown.as_mut()
                {
                    shown.remove(&id);
                }
            }
            _ => {}
        }
    }
}

fn badge_loop(bus: &'static Connection, counts: &Receiver<usize>) {
    let uri = format!("application://{DESKTOP_ENTRY}.desktop");
    while let Ok(count) = counts.recv() {
        let mut props: HashMap<&str, Value<'_>> = HashMap::new();
        props.insert(
            "count",
            Value::I64(i64::try_from(count).unwrap_or(i64::MAX)),
        );
        props.insert("count-visible", Value::Bool(count > 0));
        let sent = bus.emit_signal(
            None::<()>,
            LAUNCHER_OBJECT,
            LAUNCHER,
            "Update",
            &(uri.as_str(), props),
        );
        if let Err(e) = sent {
            tracing::warn!("dock badge not sent: {e}");
        }
    }
}

pub(crate) fn initialize(launch: &Launch) -> bool {
    if cfg!(test) {
        return false;
    }
    if BRIDGE.get().is_some() {
        return true;
    }
    let plasma_rc = launch
        .home
        .as_deref()
        .filter(|h| !h.is_empty())
        .map(|h| Path::new(h).join(".config/plasmanotifyrc"));
    let (tx, rx) = mpsc::channel();
    let bridge = Bridge {
        badge: tx,
        plasma_rc,
    };
    if BRIDGE.set(bridge).is_err() {
        return true;
    }
    let started = std::thread::Builder::new()
        .name("monochrome-notify".into())
        .spawn(move || {
            let Some(bus) = bus() else { return };
            let badge = std::thread::Builder::new()
                .name("monochrome-badge".into())
                .spawn(move || badge_loop(bus, &rx));
            if let Err(e) = badge {
                tracing::warn!("no dock badge: {:?}", e.kind());
            }
            listen(bus);
        });
    if let Err(e) = started {
        tracing::warn!("no system notifications: {:?}", e.kind());
        return false;
    }
    true
}

pub(crate) fn permission() -> Receiver<Permission> {
    resolved(current())
}

pub(crate) fn request_permission() -> Receiver<Permission> {
    permission()
}

pub(crate) fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn send(notice: Notice) -> Result<u32, String> {
    let proxy = bus().and_then(server).ok_or(NO_SERVER)?;
    if !allowed(plasma_rc().as_deref()) {
        return Err(NOT_ALLOWED.into());
    }
    let markup = proxy
        .call::<_, _, Vec<String>>("GetCapabilities", &())
        .is_ok_and(|caps| caps.iter().any(|c| c == "body-markup"));
    let body = if markup {
        escape_markup(&notice.body)
    } else {
        notice.body
    };
    let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
    hints.insert("desktop-entry", Value::from(DESKTOP_ENTRY));
    if notice.sound {
        hints.insert("sound-name", Value::from(NEW_MESSAGE_SOUND));
    } else {
        hints.insert("suppress-sound", Value::Bool(true));
    }
    let actions = [DEFAULT_ACTION, "Show", SHOW, "Show"];
    proxy
        .call::<_, _, u32>(
            "Notify",
            &(
                "Monochrome",
                0_u32,
                DESKTOP_ENTRY,
                notice.subtitle.as_str(),
                body.as_str(),
                &actions[..],
                hints,
                -1_i32,
            ),
        )
        .map_err(|e| e.to_string())
}

pub(crate) fn show(notice: Notice) -> Receiver<Result<(), String>> {
    let target = Target::from_tag(&notice.tag);
    let result = send(notice).map(|id| {
        if let Some(target) = target
            && let Ok(mut shown) = SHOWN.lock()
        {
            shown.get_or_insert_with(HashMap::new).insert(id, target);
        }
    });
    resolved(result)
}

/// Leaves a click on a notification for the next `drain_clicks`.
pub(crate) fn queue_click(target: Target) {
    if let Ok(mut queue) = CLICKS.lock() {
        queue.push_back(target);
    }
}

pub(crate) fn drain_clicks() -> Vec<Target> {
    CLICKS
        .lock()
        .map(|mut queue| queue.drain(..).collect())
        .unwrap_or_default()
}

pub(crate) fn set_dock_badge(count: usize) {
    if let Some(bridge) = BRIDGE.get() {
        let _ = bridge.badge.send(count);
    }
}

pub(crate) fn open_settings() -> Result<(), String> {
    mono_core::process::spawn_detached(Path::new(SETTINGS_APP), &[SETTINGS_PAGE.to_owned()])
        .map(drop)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
