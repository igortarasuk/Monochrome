//! The tray icon on Linux: a `StatusNotifierItem` with a `com.canonical.dbusmenu` menu, the pair
//! KDE, the GNOME `AppIndicator` extension, Waybar and the other trays read.

#![allow(
    clippy::used_underscore_binding,
    reason = "the interface macro reads the unused D-Bus arguments back by name in its dispatch code"
)]

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use zbus::MatchRule;
use zbus::blocking::{Connection, MessageIterator, connection};
use zbus::message::Type;
use zbus::zvariant::{ObjectPath, Structure, Value};

use super::art::{self, Ink, Mood};
use super::{Event, OPEN, QUIT, Status};

const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const ITEM: &str = "org.kde.StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const BUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// Seconds a call to the bus or a watcher may take before it fails; the UI thread waits on none
/// longer than this.
const CALL_TIMEOUT: Duration = Duration::from_secs(3);
/// Between two frames of the working icon.
const BEAT: Duration = Duration::from_millis(450);
/// A watcher that just took its name may not serve its object yet, or a panel may still be
/// starting: registration is retried after this, doubling up to [`REGISTER_RETRY_MAX`], for as
/// long as a watcher owns the name.
const REGISTER_RETRY: Duration = Duration::from_millis(300);
const REGISTER_RETRY_MAX: Duration = Duration::from_secs(30);
/// How long the tray may be gone before the app is told it stays gone: a panel restart takes
/// a second or two and is not worth a window.
const GRACE: Duration = Duration::from_secs(5);

/// Panels ask for 22 or 24 pixels and scale; twice that stays sharp on a dense screen.
const PIXELS: usize = 48;

const ROOT: i32 = 0;
const OPEN_ID: i32 = 1;
const LINE_ID: i32 = 2;
const RULE_ID: i32 = 3;
const QUIT_ID: i32 = 4;
const ROWS: [i32; 4] = [OPEN_ID, LINE_ID, RULE_ID, QUIT_ID];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shown {
    status: Status,
    /// The frame of the working icon; the beat thread advances it.
    phase: u8,
    revision: u32,
}

impl Shown {
    const START: Self = Self {
        status: Status {
            working: 0,
            asking: 0,
        },
        phase: 0,
        revision: 1,
    };

    fn mood(self) -> Mood {
        self.status.mood(self.phase)
    }
}

/// Where the item stands with the watcher: it is there for the desktop only while it is
/// registered and a host draws what the watcher holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Link {
    registered: bool,
    /// `None` when the watcher does not say (no `IsStatusNotifierHostRegistered` property and no
    /// host signal seen): a registered item is then taken to be shown, since a watcher that
    /// accepts items without ever announcing a host is the usual shape of a minimal one.
    host: Option<bool>,
    /// When the item stopped being up, until the grace period ends or it is up again.
    down_since: Option<Instant>,
}

/// What the grace thread does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Poll {
    /// Nothing is pending.
    Idle,
    /// Look again after this long, or when the link changes.
    Wait(Duration),
    /// The grace period ended with the item still down.
    Lost,
}

impl Link {
    fn up(self) -> bool {
        self.registered && self.host.unwrap_or(true)
    }

    /// Applies a change; `true` when availability turned over. Time is the caller's, so the
    /// grace period can be driven without a clock.
    fn apply(&mut self, now: Instant, change: impl FnOnce(&mut Self)) -> bool {
        let was = self.up();
        change(self);
        let is = self.up();
        if is {
            self.down_since = None;
        } else if was {
            self.down_since = Some(now);
        }
        was != is
    }

    /// The watcher took the item. A host signal heard first is newer than the property read
    /// that may have gone out before it, so the property fills a blank only.
    fn registered_with(&mut self, property: Option<bool>) {
        self.registered = true;
        if self.host.is_none() {
            self.host = property;
        }
    }

    fn host_is(&mut self, host: bool) {
        self.host = Some(host);
    }

    fn watcher_gone(&mut self) {
        self.registered = false;
        self.host = None;
    }

    /// Whether the loss is due, and if not, how long until it is. A loss is reported once.
    fn poll(&mut self, now: Instant) -> Poll {
        let Some(since) = self.down_since else {
            return Poll::Idle;
        };
        let left = (since + GRACE).saturating_duration_since(now);
        if left.is_zero() {
            self.down_since = None;
            Poll::Lost
        } else {
            Poll::Wait(left)
        }
    }
}

/// The pause before registration try `attempt` (counting from 0 for the first retry).
fn backoff(attempt: u32) -> Duration {
    let factor = 1_u32.checked_shl(attempt).unwrap_or(u32::MAX);
    REGISTER_RETRY
        .saturating_mul(factor)
        .min(REGISTER_RETRY_MAX)
}

struct Core {
    shown: Mutex<Shown>,
    /// Wakes the beat thread when the icon starts or stops showing work.
    beat: Condvar,
    link: Mutex<Link>,
    /// Wakes the grace thread when availability changes.
    grace: Condvar,
}

type Shared = Arc<Core>;
type Pixmap = (i32, i32, Vec<u8>);
type Props = HashMap<String, Value<'static>>;
type Layout = (i32, Props, Vec<Value<'static>>);
type Tip = (String, Vec<Pixmap>, String, String);
type Group = Vec<(i32, Props)>;

struct Tray {
    bus: Connection,
    core: Shared,
}

/// The connection that serves the icon, with the state its callbacks and threads share: they run
/// on the bus's own thread and the tray's, threads the UI does not own. It is set once, by the
/// first `start`: with no session bus then, there is no tray for the rest of the run (a bus
/// that comes up later is not looked for).
static TRAY: OnceLock<Option<Tray>> = OnceLock::new();

fn read(core: &Core) -> Shown {
    core.shown.lock().map_or(Shown::START, |s| *s)
}

/// One pixel as the tray wants it: straight (not premultiplied) ARGB32, most significant byte
/// first. The drawing is premultiplied; a transparent pixel has no colour to give back.
fn argb([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    let straight = |c: u8| {
        if a == 0 {
            0
        } else {
            let v = (u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a);
            u8::try_from(v).unwrap_or(u8::MAX)
        }
    };
    [a, straight(r), straight(g), straight(b)]
}

/// The icon as the tray wants it.
fn pixmap(mood: Mood) -> Pixmap {
    let pixels = art::draw(mood, PIXELS, Ink::Tile)
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| argb(*p))
        .collect();
    let side = i32::try_from(PIXELS).unwrap_or(i32::MAX);
    (side, side, pixels)
}

struct Item(Shared);

#[allow(
    clippy::unused_self,
    reason = "D-Bus members take the arguments and the receiver the interface declares, used or not"
)]
#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    #[zbus(property)]
    fn category(&self) -> &'static str {
        "ApplicationStatus"
    }

    #[zbus(property)]
    fn id(&self) -> &'static str {
        "monochrome"
    }

    #[zbus(property)]
    fn title(&self) -> &'static str {
        "Monochrome"
    }

    #[zbus(property)]
    fn status(&self) -> &'static str {
        state(read(&self.0).mood())
    }

    #[zbus(property)]
    fn icon_name(&self) -> &'static str {
        ""
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<Pixmap> {
        vec![pixmap(read(&self.0).mood())]
    }

    #[zbus(property)]
    fn attention_icon_name(&self) -> &'static str {
        ""
    }

    #[zbus(property)]
    fn attention_icon_pixmap(&self) -> Vec<Pixmap> {
        vec![pixmap(Mood::Asking)]
    }

    #[zbus(property)]
    fn tool_tip(&self) -> Tip {
        (
            String::new(),
            Vec::new(),
            "Monochrome".to_owned(),
            read(&self.0).status.line(),
        )
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn menu(&self) -> ObjectPath<'static> {
        ObjectPath::from_static_str_unchecked(MENU_PATH)
    }

    fn activate(&self, _x: i32, _y: i32) {
        super::send(Event::Open);
    }

    fn secondary_activate(&self, _x: i32, _y: i32) {
        super::send(Event::Open);
    }

    fn context_menu(&self, _x: i32, _y: i32) {}

    fn scroll(&self, _delta: i32, _orientation: &str) {}
}

fn row(id: i32, status: Status) -> Props {
    let mut props = Props::new();
    let label = match id {
        OPEN_ID => OPEN.to_owned(),
        LINE_ID => status.line(),
        QUIT_ID => QUIT.to_owned(),
        RULE_ID => {
            props.insert("type".into(), Value::from("separator"));
            return props;
        }
        _ => {
            props.insert("children-display".into(), Value::from("submenu"));
            return props;
        }
    };
    props.insert("label".into(), Value::from(label));
    props.insert("enabled".into(), Value::from(id != LINE_ID));
    props.insert("visible".into(), Value::from(true));
    props
}

fn layout(status: Status) -> Layout {
    let rows = ROWS
        .iter()
        .map(|id| {
            Value::from(Structure::from((
                *id,
                row(*id, status),
                Vec::<Value<'_>>::new(),
            )))
        })
        .collect();
    (ROOT, row(ROOT, status), rows)
}

fn clicked(id: i32, event: &str) {
    if event != "clicked" {
        return;
    }
    match id {
        OPEN_ID => super::send(Event::Open),
        QUIT_ID => super::send(Event::Quit),
        _ => {}
    }
}

struct Menu(Shared);

#[allow(
    clippy::unused_self,
    reason = "D-Bus members take the arguments and the receiver the interface declares, used or not"
)]
#[zbus::interface(name = "com.canonical.dbusmenu")]
impl Menu {
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn text_direction(&self) -> &'static str {
        "ltr"
    }

    #[zbus(property)]
    fn status(&self) -> &'static str {
        "normal"
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    fn get_layout(&self, parent: i32, _depth: i32, _names: Vec<String>) -> (u32, Layout) {
        let shown = read(&self.0);
        let tree = if parent == ROOT {
            layout(shown.status)
        } else {
            (parent, row(parent, shown.status), Vec::new())
        };
        (shown.revision, tree)
    }

    fn get_group_properties(&self, ids: Vec<i32>, _names: Vec<String>) -> Group {
        let status = read(&self.0).status;
        let ids = if ids.is_empty() { ROWS.to_vec() } else { ids };
        ids.into_iter().map(|id| (id, row(id, status))).collect()
    }

    fn get_property(&self, id: i32, name: &str) -> Value<'static> {
        row(id, read(&self.0).status)
            .remove(name)
            .unwrap_or_else(|| Value::from(""))
    }

    fn event(&self, id: i32, event: &str, _data: Value<'_>, _timestamp: u32) {
        clicked(id, event);
    }

    fn event_group(&self, events: Vec<(i32, String, Value<'_>, u32)>) -> Vec<i32> {
        for (id, event, _, _) in events {
            clicked(id, &event);
        }
        Vec::new()
    }

    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (Vec::new(), Vec::new())
    }
}

fn state(mood: Mood) -> &'static str {
    match mood {
        Mood::Asking => "NeedsAttention",
        Mood::Idle | Mood::Working(_) => "Active",
    }
}

fn tell<B>(bus: &Connection, path: &str, interface: &str, signal: &str, body: &B)
where
    B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType,
{
    if let Err(e) = bus.emit_signal(None::<()>, path, interface, signal, body) {
        tracing::warn!("tray signal {signal} not sent: {e}");
    }
}

/// Records a change of the link. The app hears at once that availability changed, and, only if
/// the item stays down for [`GRACE`], once that it was lost; the grace thread keeps the time.
fn relink(core: &Core, change: impl FnOnce(&mut Link)) {
    let changed = {
        let Ok(mut link) = core.link.lock() else {
            return;
        };
        link.apply(Instant::now(), change)
    };
    if changed {
        core.grace.notify_all();
        super::wake();
    }
}

/// The one thread that times losses: it sleeps until a link goes down, then until its grace
/// ends, and reports the loss if the link is still down. It holds the lock only to look.
fn mourn(core: &Core) {
    let Ok(mut link) = core.link.lock() else {
        return;
    };
    loop {
        let next = link.poll(Instant::now());
        link = match next {
            Poll::Lost => {
                drop(link);
                super::send(Event::Lost);
                match core.link.lock() {
                    Ok(link) => link,
                    Err(_) => return,
                }
            }
            Poll::Wait(left) => match core.grace.wait_timeout(link, left) {
                Ok((link, _)) => link,
                Err(_) => return,
            },
            Poll::Idle => match core.grace.wait(link) {
                Ok(link) => link,
                Err(_) => return,
            },
        };
    }
}

/// Blocks until the icon shows work and a beat has passed, then moves it to the next frame.
/// `false` when the state is gone.
fn beat(core: &Core) -> bool {
    let Ok(mut shown) = core.shown.lock() else {
        return false;
    };
    loop {
        if matches!(shown.mood(), Mood::Working(_)) {
            let Ok((guard, wait)) = core.beat.wait_timeout(shown, BEAT) else {
                return false;
            };
            shown = guard;
            if wait.timed_out() && matches!(shown.mood(), Mood::Working(_)) {
                shown.phase = (shown.phase + 1) % art::PHASES;
                return true;
            }
        } else {
            let Ok(guard) = core.beat.wait(shown) else {
                return false;
            };
            shown = guard;
        }
    }
}

/// The one thread that animates: it sleeps while the icon shows no work.
fn animate(core: &Core, bus: &Connection) {
    while beat(core) {
        tell(bus, ITEM_PATH, ITEM, "NewIcon", &());
    }
}

fn watcher_has_owner(bus: &Connection) -> bool {
    bus.call_method(Some(BUS), BUS_PATH, Some(BUS), "NameHasOwner", &WATCHER)
        .ok()
        .and_then(|reply| reply.body().deserialize::<bool>().ok())
        .unwrap_or(false)
}

/// `None` when the watcher has no such property.
fn host_registered(bus: &Connection) -> Option<bool> {
    let reply = bus
        .call_method(
            Some(WATCHER),
            WATCHER_PATH,
            Some(PROPERTIES),
            "Get",
            &(WATCHER, "IsStatusNotifierHostRegistered"),
        )
        .ok()?;
    match reply.body().deserialize::<Value<'_>>().ok()? {
        Value::Bool(host) => Some(host),
        _ => None,
    }
}

/// Registers the item with the watcher that is on the bus now, again and again, pausing longer
/// each time, until it takes the item or leaves the bus. The thread that runs it is the
/// watcher's own and never waited for.
fn attach(core: &Core, bus: &Connection, name: &str) {
    for attempt in 0_u32.. {
        if attempt > 0 {
            std::thread::sleep(backoff(attempt - 1));
            if !watcher_has_owner(bus) {
                tracing::debug!("the tray watcher left before it took the item");
                return;
            }
        }
        let sent = bus.call_method(
            Some(WATCHER),
            WATCHER_PATH,
            Some(WATCHER),
            "RegisterStatusNotifierItem",
            &name,
        );
        match sent {
            Ok(_) => {
                let host = host_registered(bus);
                relink(core, |link| link.registered_with(host));
                return;
            }
            Err(e) => tracing::debug!("tray not registered yet: {e}"),
        }
    }
}

fn owner_changes(bus: &Connection) -> zbus::Result<MessageIterator> {
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BUS)
        .and_then(|b| b.interface(BUS))
        .and_then(|b| b.member("NameOwnerChanged"))
        .and_then(|b| b.arg(0, WATCHER))
        .map(zbus::match_rule::Builder::build)?;
    MessageIterator::for_match_rule(rule, bus, None)
}

fn host_signals(bus: &Connection) -> zbus::Result<MessageIterator> {
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(WATCHER)
        .and_then(|b| b.path(WATCHER_PATH))
        .map(zbus::match_rule::Builder::build)?;
    MessageIterator::for_match_rule(rule, bus, None)
}

/// Registers each time a watcher takes its name: a panel that starts after the app, or
/// restarts under it. `changes` was subscribed before this runs, so a watcher that appears
/// while the owner is looked up is heard of by its signal.
fn watch(core: &Core, bus: &Connection, name: &str, changes: MessageIterator) {
    if watcher_has_owner(bus) {
        attach(core, bus, name);
    }
    for message in changes.flatten() {
        let Ok((_, _, owner)) = message.body().deserialize::<(String, String, String)>() else {
            continue;
        };
        if owner.is_empty() {
            relink(core, Link::watcher_gone);
        } else {
            attach(core, bus, name);
        }
    }
}

/// Follows the watcher's host signals, which tell whether anything draws the items.
fn hosts(core: &Core, signals: MessageIterator) {
    for message in signals.flatten() {
        let header = message.header();
        let host = match header.member().map(zbus::names::MemberName::as_str) {
            Some("StatusNotifierHostRegistered") => true,
            Some("StatusNotifierHostUnregistered") => false,
            _ => continue,
        };
        relink(core, |link| link.host_is(host));
    }
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> zbus::Result<()> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(work)
        .map(drop)
        .map_err(zbus::Error::from)
}

fn connect() -> zbus::Result<Tray> {
    let core: Shared = Arc::new(Core {
        shown: Mutex::new(Shown::START),
        beat: Condvar::new(),
        link: Mutex::new(Link::default()),
        grace: Condvar::new(),
    });
    let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    let bus = connection::Builder::session()?
        .method_timeout(CALL_TIMEOUT)
        .name(name.as_str())?
        .serve_at(ITEM_PATH, Item(core.clone()))?
        .serve_at(MENU_PATH, Menu(core.clone()))?
        .build()?;
    // Both subscriptions are in place (the bus has answered each AddMatch) before any thread
    // reads the watcher's state, so no signal can fall between a read and a subscription.
    let hosts_heard = host_signals(&bus)?;
    let owner_heard = owner_changes(&bus)?;
    let c = core.clone();
    spawn("monochrome-tray-grace", move || mourn(&c))?;
    let (c, b) = (core.clone(), bus.clone());
    spawn("monochrome-tray-beat", move || animate(&c, &b))?;
    let c = core.clone();
    spawn("monochrome-tray-hosts", move || hosts(&c, hosts_heard))?;
    let (c, b) = (core.clone(), bus.clone());
    spawn("monochrome-tray-watcher", move || {
        watch(&c, &b, &name, owner_heard);
    })?;
    Ok(Tray { bus, core })
}

/// `false` when there is no session bus (or it refuses the tray's subscriptions): that is
/// decided once, by the first call, and kept for the run, since no bus means no tray. With the
/// bus up the item is served and the threads that register it run, whether or not a watcher is
/// there yet: `available` says when the desktop draws it.
pub(crate) fn start() -> bool {
    TRAY.get_or_init(|| match connect() {
        Ok(tray) => Some(tray),
        Err(e) => {
            tracing::info!("no tray on this desktop, closing the window quits: {e}");
            None
        }
    })
    .is_some()
}

/// Whether the item is registered with a watcher that has a host to draw it.
pub(crate) fn available() -> bool {
    let Some(Some(tray)) = TRAY.get() else {
        return false;
    };
    tray.core.link.lock().is_ok_and(|link| link.up())
}

pub(crate) fn show(status: Status) {
    let Some(Some(tray)) = TRAY.get() else { return };
    let Ok(mut shown) = tray.core.shown.lock() else {
        return;
    };
    let was = *shown;
    if was.status == status {
        return;
    }
    shown.status = status;
    shown.revision = was.revision.wrapping_add(1);
    let now = *shown;
    drop(shown);
    tray.core.beat.notify_all();
    if was.mood() != now.mood() {
        tell(&tray.bus, ITEM_PATH, ITEM, "NewIcon", &());
    }
    if state(was.mood()) != state(now.mood()) {
        tell(
            &tray.bus,
            ITEM_PATH,
            ITEM,
            "NewStatus",
            &(state(now.mood()),),
        );
    }
    tell(&tray.bus, ITEM_PATH, ITEM, "NewToolTip", &());
    tell(
        &tray.bus,
        MENU_PATH,
        MENU,
        "LayoutUpdated",
        &(now.revision, ROOT),
    );
}

/// Linux has no Dock to leave: the window is simply closed and opened.
pub(crate) fn foreground(_: bool) {}

/// The window manager gives the keyboard back when a window closes.
pub(crate) fn hide(_: bool) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pixmap_is_straight_argb_in_network_order() {
        let rgba = art::draw(Mood::Asking, PIXELS, Ink::Tile);
        let (w, h, argb) = pixmap(Mood::Asking);
        assert_eq!((w, h), (48, 48));
        assert_eq!(argb.len(), rgba.len());
        let mut solid = 0;
        for (a, p) in argb.as_chunks::<4>().0.iter().zip(rgba.as_chunks::<4>().0) {
            if p[3] == 255 {
                solid += 1;
                assert_eq!(*a, [255, p[0], p[1], p[2]]);
            }
        }
        assert!(solid > 0, "the tile has opaque pixels");
    }

    #[test]
    fn a_half_transparent_pixel_is_given_back_its_colour() {
        // 50% alpha premultiplied: the colour (128, 64, 0) was halved to (64, 32, 0).
        assert_eq!(argb([64, 32, 0, 128]), [128, 128, 64, 0]);
        assert_eq!(argb([0, 0, 0, 0]), [0, 0, 0, 0]);
        assert_eq!(argb([1, 2, 3, 255]), [255, 1, 2, 3]);
        assert_eq!(
            argb([200, 0, 0, 100]),
            [100, 255, 0, 0],
            "clamped, never wrapped"
        );
    }

    #[test]
    fn the_wire_types_keep_their_signatures() {
        use zbus::zvariant::Type;
        assert_eq!(Vec::<Pixmap>::SIGNATURE.to_string(), "a(iiay)");
        assert_eq!(Tip::SIGNATURE.to_string(), "(sa(iiay)ss)");
        assert_eq!(Layout::SIGNATURE.to_string(), "(ia{sv}av)");
        assert_eq!(Group::SIGNATURE.to_string(), "a(ia{sv})");
    }

    #[test]
    fn an_item_is_up_when_registered_and_a_host_may_draw_it() {
        let link = |registered, host| {
            Link {
                registered,
                host,
                down_since: None,
            }
            .up()
        };
        assert!(!link(false, Some(true)));
        assert!(!link(true, Some(false)));
        assert!(link(true, Some(true)));
        assert!(
            link(true, None),
            "a watcher that does not say is taken to have a host"
        );
    }

    const _: () = assert!(
        GRACE.as_secs() == 5,
        "the tests below count in seconds of a 5 s grace"
    );

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// A link that is up, as of `t0`.
    fn up_link() -> Link {
        let mut link = Link::default();
        let t0 = Instant::now();
        assert!(link.apply(t0, |l| l.registered_with(Some(true))));
        assert!(link.up());
        link
    }

    #[test]
    fn a_tray_back_within_the_grace_is_never_lost() {
        let t0 = Instant::now();
        let mut link = up_link();
        assert!(link.apply(t0, Link::watcher_gone), "down is a change");
        assert_eq!(link.poll(t0 + secs(1)), Poll::Wait(secs(4)));
        assert!(link.apply(t0 + secs(2), |l| l.registered_with(Some(true))));
        assert_eq!(link.poll(t0 + GRACE + secs(10)), Poll::Idle);
    }

    #[test]
    fn a_tray_down_past_the_grace_is_lost_once() {
        let t0 = Instant::now();
        let mut link = up_link();
        link.apply(t0, |l| l.host_is(false));
        assert_eq!(link.poll(t0), Poll::Wait(GRACE));
        assert_eq!(link.poll(t0 + GRACE), Poll::Lost);
        assert_eq!(link.poll(t0 + GRACE + secs(1)), Poll::Idle, "once");
        assert!(!link.apply(t0 + secs(9), Link::watcher_gone), "still down");
        assert_eq!(
            link.poll(t0 + secs(60)),
            Poll::Idle,
            "no new loss while down"
        );
    }

    #[test]
    fn a_second_loss_after_a_return_is_reported_again() {
        let t0 = Instant::now();
        let mut link = up_link();
        link.apply(t0, Link::watcher_gone);
        assert_eq!(link.poll(t0 + GRACE), Poll::Lost);
        link.apply(t0 + secs(8), |l| l.registered_with(Some(true)));
        link.apply(t0 + secs(9), |l| l.host_is(false));
        assert_eq!(link.poll(t0 + secs(9) + GRACE), Poll::Lost);
    }

    #[test]
    fn a_tray_that_never_came_up_is_not_a_loss() {
        let mut link = Link::default();
        let t0 = Instant::now();
        assert!(!link.apply(t0, |l| l.host_is(false)));
        assert_eq!(link.poll(t0 + secs(60)), Poll::Idle);
    }

    #[test]
    fn registered_before_the_host_is_known_is_up() {
        let mut link = Link::default();
        assert!(link.apply(Instant::now(), |l| l.registered_with(None)));
        assert!(link.up());
    }

    #[test]
    fn a_host_signal_after_the_property_read_brings_the_tray_up() {
        let mut link = Link::default();
        let t0 = Instant::now();
        assert!(!link.apply(t0, |l| l.registered_with(Some(false))));
        assert!(link.apply(t0, |l| l.host_is(true)));
        assert!(link.up());
    }

    #[test]
    fn a_host_signal_is_not_undone_by_an_older_property_read() {
        let mut link = Link::default();
        let t0 = Instant::now();
        assert!(!link.apply(t0, |l| l.host_is(true)), "not registered yet");
        assert!(link.apply(t0, |l| l.registered_with(Some(false))));
        assert!(link.up());
    }

    #[test]
    fn a_watcher_that_leaves_forgets_its_host() {
        let mut link = up_link();
        link.apply(Instant::now(), Link::watcher_gone);
        assert_eq!(link.host, None);
        assert!(!link.registered);
    }

    #[test]
    fn registration_retries_back_off_to_a_ceiling() {
        assert_eq!(backoff(0), Duration::from_millis(300));
        assert_eq!(backoff(1), Duration::from_millis(600));
        assert_eq!(backoff(2), Duration::from_millis(1200));
        assert_eq!(backoff(6), Duration::from_millis(19_200));
        assert_eq!(backoff(7), REGISTER_RETRY_MAX);
        assert_eq!(backoff(31), REGISTER_RETRY_MAX);
        assert_eq!(backoff(500), REGISTER_RETRY_MAX);
    }

    #[test]
    fn the_menu_lists_open_status_rule_quit() {
        let (root, props, rows) = layout(Status::default());
        assert_eq!(root, ROOT);
        assert!(props.contains_key("children-display"));
        assert_eq!(rows.len(), ROWS.len());
    }

    #[test]
    fn rows_carry_their_labels_and_state() {
        let status = Status {
            working: 2,
            asking: 0,
        };
        let open = row(OPEN_ID, status);
        assert_eq!(open.get("label"), Some(&Value::from(OPEN)));
        assert_eq!(open.get("enabled"), Some(&Value::from(true)));
        let line = row(LINE_ID, status);
        assert_eq!(line.get("label"), Some(&Value::from("2 agents working")));
        assert_eq!(line.get("enabled"), Some(&Value::from(false)));
        let rule = row(RULE_ID, status);
        assert_eq!(rule.get("type"), Some(&Value::from("separator")));
        assert!(!rule.contains_key("label"));
        assert_eq!(row(QUIT_ID, status).get("label"), Some(&Value::from(QUIT)));
    }
}
