use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{AnyThread, MainThreadMarker, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBitmapImageRep, NSDeviceRGBColorSpace, NSImage,
    NSMenu, NSMenuItem, NSStatusBar, NSStatusItem,
};
use objc2_foundation::{
    NSAppleEventManager, NSRunLoop, NSRunLoopCommonModes, NSSize, NSString, NSTimer,
};

use super::art::{self, Ink, Mood};
use super::{Event, OPEN, QUIT, Status};

/// The menu bar is 22 points high; the icon is drawn at twice its point size for Retina.
const POINTS: f64 = 18.0;
const PIXELS: usize = 36;
const VARIABLE_LENGTH: f64 = -1.0;
/// Seconds between two frames of the working icon.
const BEAT: f64 = 0.45;
/// `kCoreEventClass` and `kAEReopenApplication`: the app is launched again while it runs, from
/// the Dock, Finder or Spotlight.
const CORE_EVENTS: u32 = u32::from_be_bytes(*b"aevt");
const REOPEN: u32 = u32::from_be_bytes(*b"rapp");

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "MonochromeTrayTarget"]
    struct Target;

    unsafe impl NSObjectProtocol for Target {}

    impl Target {
        #[unsafe(method(open:))]
        fn open(&self, _sender: Option<&AnyObject>) {
            super::send(Event::Open);
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: Option<&AnyObject>) {
            super::send(Event::Quit);
        }

        #[unsafe(method(reopen:withReply:))]
        fn reopen(&self, _event: Option<&AnyObject>, _reply: Option<&AnyObject>) {
            super::send(Event::Open);
        }

        #[unsafe(method(beat:))]
        fn beat(&self, _timer: Option<&AnyObject>) {
            beat();
        }
    }
);

struct Tray {
    item: Retained<NSStatusItem>,
    line: Retained<NSMenuItem>,
    /// The menu items and the Apple Event manager keep a weak reference to their target.
    target: Retained<Target>,
    shown: Option<(Mood, Status)>,
    /// Every mood drawn once: the timer only swaps them.
    frames: Vec<(Mood, Retained<NSImage>)>,
    /// Runs while the icon shows work, and advances `phase`.
    timer: Option<Retained<NSTimer>>,
    phase: u8,
}

impl Tray {
    fn frame(&mut self, mood: Mood) -> Option<Retained<NSImage>> {
        if let Some((_, image)) = self.frames.iter().find(|(m, _)| *m == mood) {
            return Some(image.clone());
        }
        let drawn = image(mood)?;
        self.frames.push((mood, drawn.clone()));
        Some(drawn)
    }

    fn paint(&mut self, main: MainThreadMarker, mood: Mood) {
        if self.shown.map(|(m, _)| m) == Some(mood) {
            return;
        }
        let image = self.frame(mood);
        if let Some(button) = self.item.button(main) {
            button.setImage(image.as_deref());
        }
    }

    /// Starts the timer while an agent works and stops it otherwise.
    fn pace(&mut self, working: bool) {
        match (&self.timer, working) {
            (None, true) => {
                // The common modes, not the default one alone: an open status menu runs the loop
                // in tracking mode, and the icon would freeze while it is open.
                let timer = unsafe {
                    let timer = NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                        BEAT,
                        &self.target,
                        sel!(beat:),
                        None,
                        true,
                    );
                    NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
                    timer
                };
                self.timer = Some(timer);
            }
            (Some(timer), false) => {
                timer.invalidate();
                self.timer = None;
            }
            _ => {}
        }
    }
}

thread_local! {
    /// The status item belongs to the main thread, the only one AppKit lets touch it.
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

fn image(mood: Mood) -> Option<Retained<NSImage>> {
    let pixels = art::draw(mood, PIXELS, Ink::Template);
    let side = isize::try_from(PIXELS).ok()?;
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            side,
            side,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            side * 4,
            32,
        )
    }?;
    let data = rep.bitmapData();
    if data.is_null() {
        return None;
    }
    // The representation was allocated just above with PIXELS * PIXELS * 4 bytes.
    unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr(), data, pixels.len()) };
    let points = NSSize::new(POINTS, POINTS);
    rep.setSize(points);
    let image = NSImage::initWithSize(NSImage::alloc(), points);
    image.addRepresentation(&rep);
    image.setTemplate(true);
    Some(image)
}

fn item(
    main: MainThreadMarker,
    title: &str,
    action: Option<objc2::runtime::Sel>,
    target: Option<&Target>,
) -> Retained<NSMenuItem> {
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            main.alloc(),
            &NSString::from_str(title),
            action,
            &NSString::new(),
        )
    };
    unsafe { item.setTarget(target.map(|t| -> &AnyObject { t })) };
    item.setEnabled(action.is_some());
    item
}

pub(crate) fn start() -> bool {
    let Some(main) = MainThreadMarker::new() else {
        return false;
    };
    TRAY.with(|slot| {
        if slot.borrow().is_some() {
            return true;
        }
        let target: Retained<Target> = unsafe { msg_send![Target::alloc(), init] };
        let menu = NSMenu::new(main);
        menu.setAutoenablesItems(false);
        let line = item(main, &Status::default().line(), None, None);
        menu.addItem(&item(main, OPEN, Some(sel!(open:)), Some(&target)));
        menu.addItem(&line);
        menu.addItem(&NSMenuItem::separatorItem(main));
        menu.addItem(&item(main, QUIT, Some(sel!(quit:)), Some(&target)));
        let status = NSStatusBar::systemStatusBar().statusItemWithLength(VARIABLE_LENGTH);
        status.setMenu(Some(&menu));
        listen_for_reopen(&target);
        *slot.borrow_mut() = Some(Tray {
            item: status,
            line,
            target,
            shown: None,
            frames: Vec::new(),
            timer: None,
            phase: 0,
        });
        true
    })
}

/// `NSApplication` installs its own reopen handler while it launches and winit does not pass
/// that one on; this runs after launch, from the first update, and takes its place.
fn listen_for_reopen(target: &Target) {
    let events = NSAppleEventManager::sharedAppleEventManager();
    let handler: &AnyObject = target;
    unsafe {
        let () = msg_send![
            &events,
            setEventHandler: handler,
            andSelector: sel!(reopen:withReply:),
            forEventClass: CORE_EVENTS,
            andEventID: REOPEN
        ];
    }
}

pub(crate) fn available() -> bool {
    TRAY.with(|slot| slot.try_borrow().is_ok_and(|tray| tray.is_some()))
}

fn beat() {
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    TRAY.with(|slot| {
        let Ok(mut slot) = slot.try_borrow_mut() else {
            return;
        };
        let Some(tray) = slot.as_mut() else { return };
        let Some((Mood::Working(_), status)) = tray.shown else {
            return;
        };
        tray.phase = (tray.phase + 1) % art::PHASES;
        let mood = status.mood(tray.phase);
        tray.paint(main, mood);
        tray.shown = Some((mood, status));
    });
}

pub(crate) fn show(status: Status) {
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    TRAY.with(|slot| {
        let Ok(mut slot) = slot.try_borrow_mut() else {
            return;
        };
        let Some(tray) = slot.as_mut() else { return };
        if tray.shown.map(|(_, s)| s) == Some(status) {
            return;
        }
        let mood = status.mood(tray.phase);
        tray.paint(main, mood);
        tray.pace(matches!(mood, Mood::Working(_)));
        tray.line.setTitle(&NSString::from_str(&status.line()));
        tray.shown = Some((mood, status));
    });
}

/// With its window closed the app leaves the Dock and the app switcher and stays in the menu
/// bar; it comes back to both, and to the front, when the window opens again.
pub(crate) fn foreground(on: bool) {
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(main);
    if on {
        app.unhideWithoutActivation();
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        #[allow(
            deprecated,
            reason = "`activate` needs macOS 14; this one works on every supported release"
        )]
        app.activateIgnoringOtherApps(true);
    } else {
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    }
}

/// With no window left, an app that stays active keeps the keyboard from the one used before;
/// hiding it hands the keyboard back. A hidden app shows no window, so it is shown again first.
pub(crate) fn hide(on: bool) {
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(main);
    if !on {
        app.unhideWithoutActivation();
    } else if app.isActive() {
        app.hide(None);
    }
}
