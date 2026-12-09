use std::cell::RefCell;
use std::collections::VecDeque;
use std::ptr::NonNull;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, MainThreadMarker, define_class};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSArray, NSBundle, NSError, NSSet, NSString};
use objc2_user_notifications::{
    UNAlertStyle, UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent,
    UNNotification, UNNotificationAction, UNNotificationActionOptions, UNNotificationCategory,
    UNNotificationCategoryOptions, UNNotificationDefaultActionIdentifier,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNNotificationSetting, UNNotificationSettings, UNNotificationSound, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};

use super::{Notice, Permission, Target, resolved};

const CATEGORY: &str = "monochrome.session";
const SHOW: &str = "monochrome.session.show";
const NO_BUNDLE: &str = "system notifications need the app bundle";

static CLICKS: Mutex<VecDeque<Target>> = Mutex::new(VecDeque::new());

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "MonochromeNotificationDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            completion: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            completion.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn clicked(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion: &block2::DynBlock<dyn Fn()>,
        ) {
            let action = response.actionIdentifier();
            let opens = action.to_string() == SHOW
                || action.isEqualToString(unsafe { UNNotificationDefaultActionIdentifier });
            let tag = response.notification().request().identifier().to_string();
            if opens && let Some(target) = Target::from_tag(&tag) {
                super::clicked(target);
            }
            completion.call(());
        }
    }
);

thread_local! {
    static DELEGATE: RefCell<Option<Retained<Delegate>>> = const { RefCell::new(None) };
}

fn center() -> Option<Retained<UNUserNotificationCenter>> {
    NSBundle::mainBundle().bundleIdentifier()?;
    Some(UNUserNotificationCenter::currentNotificationCenter())
}

pub(crate) fn initialize(_: &mono_core::environment::Launch) -> bool {
    if MainThreadMarker::new().is_none() {
        return false;
    }
    let Some(center) = center() else {
        return false;
    };
    DELEGATE.with(|slot| {
        if slot.borrow().is_some() {
            return;
        }
        let delegate: Retained<Delegate> = unsafe { objc2::msg_send![Delegate::alloc(), init] };
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        *slot.borrow_mut() = Some(delegate);
        let show = UNNotificationAction::actionWithIdentifier_title_options(
            &NSString::from_str(SHOW),
            &NSString::from_str("Show"),
            UNNotificationActionOptions::Foreground,
        );
        let category =
            UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
                &NSString::from_str(CATEGORY),
                &NSArray::from_retained_slice(&[show]),
                &NSArray::new(),
                UNNotificationCategoryOptions::empty(),
            );
        center.setNotificationCategories(&NSSet::from_retained_slice(&[category]));
    });
    true
}

fn read(settings: &UNNotificationSettings) -> Permission {
    match settings.authorizationStatus() {
        UNAuthorizationStatus::NotDetermined => Permission::Prompt,
        UNAuthorizationStatus::Denied => Permission::Denied,
        _ if settings.alertSetting() == UNNotificationSetting::Disabled
            || settings.alertStyle() == UNAlertStyle::None =>
        {
            Permission::Denied
        }
        _ => Permission::Granted,
    }
}

pub(crate) fn permission() -> Receiver<Permission> {
    let Some(center) = center() else {
        return resolved(Permission::Unsupported);
    };
    let (tx, rx) = mpsc::channel();
    let block = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
        let _ = tx.send(read(unsafe { settings.as_ref() }));
    });
    center.getNotificationSettingsWithCompletionHandler(&block);
    rx
}

pub(crate) fn request_permission() -> Receiver<Permission> {
    let Some(center) = center() else {
        return resolved(Permission::Unsupported);
    };
    let (tx, rx) = mpsc::channel();
    let block = RcBlock::new(move |_granted: Bool, _error: *mut NSError| {
        let Some(center) = self::center() else {
            let _ = tx.send(Permission::Unsupported);
            return;
        };
        let tx = tx.clone();
        let query = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
            let _ = tx.send(read(unsafe { settings.as_ref() }));
        });
        center.getNotificationSettingsWithCompletionHandler(&query);
    });
    center.requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert
            | UNAuthorizationOptions::Sound
            | UNAuthorizationOptions::Badge,
        &block,
    );
    rx
}

pub(crate) fn show(notice: Notice) -> Receiver<Result<(), String>> {
    let Some(center) = center() else {
        return resolved(Err(NO_BUNDLE.into()));
    };
    let (tx, rx) = mpsc::channel();
    let block = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
        if read(unsafe { settings.as_ref() }) != Permission::Granted {
            let _ = tx.send(Err("system notifications are not allowed".into()));
            return;
        }
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str("Monochrome"));
        content.setSubtitle(&NSString::from_str(&notice.subtitle));
        content.setBody(&NSString::from_str(&notice.body));
        content.setCategoryIdentifier(&NSString::from_str(CATEGORY));
        if notice.sound {
            content.setSound(Some(&UNNotificationSound::defaultSound()));
        }
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&notice.tag),
            &content,
            None,
        );
        let tx = tx.clone();
        let done = RcBlock::new(move |error: *mut NSError| {
            let result = unsafe { error.as_ref() }
                .map_or(Ok(()), |e| Err(e.localizedDescription().to_string()));
            let _ = tx.send(result);
        });
        if let Some(center) = self::center() {
            center.addNotificationRequest_withCompletionHandler(&request, Some(&done));
        }
    });
    center.getNotificationSettingsWithCompletionHandler(&block);
    rx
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
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let label = (count > 0).then(|| NSString::from_str(&count.to_string()));
    NSApplication::sharedApplication(main)
        .dockTile()
        .setBadgeLabel(label.as_deref());
}

pub(crate) fn open_settings() -> Result<(), String> {
    let id = NSBundle::mainBundle().bundleIdentifier().ok_or(NO_BUNDLE)?;
    let url =
        format!("x-apple.systempreferences:com.apple.Notifications-Settings.extension?id={id}");
    mono_core::process::spawn_detached(std::path::Path::new("/usr/bin/open"), &[url])
        .map(drop)
        .map_err(|e| e.to_string())
}
