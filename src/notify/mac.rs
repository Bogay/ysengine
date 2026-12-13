//! Notifications on macOS.
//!
//! A game started from its `.app` (what `gay bundle` makes for macOS, with
//! the game's `app-id` as its `CFBundleIdentifier`) goes through
//! `UNUserNotificationCenter`: the first notification, or `ask`, asks the
//! player to allow them, and `in` is a request with a time-interval trigger,
//! which macOS keeps and shows at its time even after the game has closed
//! (`schedule: system`). Each request's identifier is the notification's id,
//! so showing, scheduling or cancelling the same id finds it again, in a
//! later run too.
//!
//! The notification center works only for a program in an app bundle (the
//! framework stops any other), so a game run with `gay run` from a terminal
//! shows them with `osascript`'s `display notification` instead: they come
//! from Script Editor, can't be taken back, and `in` waits in the engine
//! (`schedule: running`). So does a bundle that macOS won't let use the
//! notification center (one with no code signature it accepts).
//!
//! The bundle check, the authorization request and the delegate that shows
//! banners while the game is in front follow gpui
//! (crates/gpui_platform_macos/src/system_notifications.rs, commit 8ed7a64,
//! https://github.com/zed-industries/gpui), Copyright 2022 - 2025 Zed
//! Industries, Inc., licensed under the Apache License, Version 2.0
//! (licenses/Apache-2.0.txt). Modified: on this module's own thread, waiting
//! for each answer, with time-interval triggers, cancelling, a sound, no
//! actions or responses, and the `osascript` fallback.

use super::{App, Backend, Note, Status};
use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{AnyThread, define_class, msg_send};
use objc2_foundation::{NSArray, NSBundle, NSError, NSObject, NSObjectProtocol, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationSettings, UNNotificationSound, UNTimeIntervalNotificationTrigger, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};
use std::cell::OnceCell;
use std::ptr::NonNull;
use std::sync::mpsc::channel;
use std::time::Duration;

/// How long to wait for the notification service to answer a call.
const SERVICE: Duration = Duration::from_secs(5);
/// How long to wait for the player to answer the request to allow them:
/// less than the engine waits for an `ask` answer (30 s), with the
/// service calls before and after it, so the answer always arrives in time.
const PLAYER: Duration = Duration::from_secs(20);
/// macOS wants a time-interval trigger's interval above 0; a shorter `in`
/// waits in the engine.
const SOONEST: f64 = 1.0;

/// How this process shows notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// The notification center: an app bundle.
    Center,
    /// `osascript`: not a bundle, or one macOS doesn't let use the center.
    Script,
}

#[derive(Default)]
pub struct Notes {
    way: Option<Way>,
    /// Whether this run has asked the player to allow them.
    requested: bool,
}

thread_local! {
    /// The center's delegate: the center keeps it weakly, so the notify
    /// thread keeps it for as long as it runs (it runs until the game exits).
    static DELEGATE: OnceCell<Retained<Presenter>> = const { OnceCell::new() };
}

define_class!(
    // SAFETY: `NSObject` has no subclassing requirements and `Presenter`
    // does not implement `Drop`.
    #[unsafe(super(NSObject))]
    struct Presenter;

    unsafe impl NSObjectProtocol for Presenter {}

    unsafe impl UNUserNotificationCenterDelegate for Presenter {
        // Without this, macOS shows no banner while the game is in front
        // (after gpui's `will_present_notification`).
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            completion: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            completion.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }
    }
);

impl Presenter {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        // SAFETY: `NSObject`'s `init` is its designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

fn center() -> Retained<UNUserNotificationCenter> {
    UNUserNotificationCenter::currentNotificationCenter()
}

fn ids(id: &str) -> Retained<NSArray<NSString>> {
    NSArray::from_retained_slice(&[NSString::from_str(id)])
}

/// An `NSError`'s description, when the pointer isn't null.
fn error(e: *mut NSError) -> Option<String> {
    // SAFETY: when non-null, it is a valid `NSError` for the callback's duration.
    unsafe { e.as_ref() }.map(|e| e.localizedDescription().to_string())
}

/// What the player allows: None when the service didn't answer in time.
fn authorization() -> Option<UNAuthorizationStatus> {
    let (tx, rx) = channel();
    let done = RcBlock::new(move |s: NonNull<UNNotificationSettings>| {
        // SAFETY: the settings are valid for the callback's duration.
        let _ = tx.send(unsafe { s.as_ref() }.authorizationStatus());
    });
    center().getNotificationSettingsWithCompletionHandler(&done);
    rx.recv_timeout(SERVICE).ok()
}

/// Ask the player to allow them: Ok(granted), Err when macOS refused the
/// request, None when there was no answer in time.
fn request() -> Option<Result<bool, String>> {
    let (tx, rx) = channel();
    let done = RcBlock::new(move |granted: Bool, e: *mut NSError| {
        let _ = tx.send(match error(e) {
            Some(e) => Err(e),
            None => Ok(granted.as_bool()),
        });
    });
    center().requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &done);
    rx.recv_timeout(PLAYER).ok()
}

/// Show `n` with `display notification`, its text as arguments so nothing
/// in it is read as AppleScript. The first argument isn't the game's, so
/// `osascript` never takes the game's text for one of its options.
fn script(n: &Note) -> Result<(), String> {
    let title = if n.title.is_empty() { &n.app.name } else { &n.title };
    let out = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", "on run argv", "-e", "display notification (item 3 of argv) with title (item 2 of argv)", "-e", "end run"])
        .args(["gay", title, &n.body])
        .output()
        .map_err(|e| format!("osascript: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("osascript: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

impl Notes {
    /// The way this process shows them, found on first use.
    fn way(&mut self) -> Way {
        *self.way.get_or_insert_with(|| {
            // UserNotifications stops a program that isn't in a bundle;
            // reading the bundle's identifier doesn't touch the service.
            if NSBundle::mainBundle().bundleIdentifier().is_none() {
                return Way::Script;
            }
            DELEGATE.with(|d| {
                let d = d.get_or_init(Presenter::new);
                center().setDelegate(Some(ProtocolObject::from_ref(&**d)));
            });
            Way::Center
        })
    }

    /// Ask the player once a run, when they haven't answered yet; a bundle
    /// macOS refuses to ask for falls back to `osascript`.
    fn ensure(&mut self) -> Option<UNAuthorizationStatus> {
        let status = authorization();
        if status != Some(UNAuthorizationStatus::NotDetermined) || self.requested {
            return status;
        }
        self.requested = true;
        match request() {
            Some(Err(e)) => {
                eprintln!("[notify] macOS refused the notification center ({e}): showing them with osascript");
                self.way = Some(Way::Script);
                None
            }
            _ => authorization(),
        }
    }

    fn add(&mut self, n: &Note, secs: Option<f64>) -> Result<(), String> {
        let content = UNMutableNotificationContent::new();
        let title = if n.title.is_empty() { &n.app.name } else { &n.title };
        content.setTitle(&NSString::from_str(title));
        content.setBody(&NSString::from_str(&n.body));
        content.setSound(Some(&UNNotificationSound::defaultSound()));
        let trigger = secs.map(|s| UNTimeIntervalNotificationTrigger::triggerWithTimeInterval_repeats(s, false));
        // A request with the id of a waiting or shown one replaces it.
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(&n.id), &content, trigger.as_deref().map(|t| &**t));
        let (tx, rx) = channel();
        let done = RcBlock::new(move |e: *mut NSError| {
            let _ = tx.send(error(e));
        });
        center().addNotificationRequest_withCompletionHandler(&request, Some(&done));
        match rx.recv_timeout(SERVICE) {
            Ok(None) => Ok(()),
            Ok(Some(e)) => Err(format!("{}: {e}", n.id)),
            Err(_) => Err(format!("{}: the notification service didn't answer", n.id)),
        }
    }
}

impl Backend for Notes {
    fn status(&mut self, _app: &App) -> Status {
        autoreleasepool(|_| {
            if self.way() == Way::Center {
                match self.ensure() {
                    Some(UNAuthorizationStatus::Authorized | UNAuthorizationStatus::Provisional | UNAuthorizationStatus::Ephemeral) => {
                        return Status { allowed: true, schedule: "system" };
                    }
                    Some(_) => return Status::NONE,
                    // Fell back to osascript, or no answer.
                    None if self.way == Some(Way::Center) => return Status::NONE,
                    None => {}
                }
            }
            Status { allowed: true, schedule: "running" }
        })
    }

    fn show(&mut self, n: &Note) -> Result<(), String> {
        autoreleasepool(|_| {
            if self.way() == Way::Center {
                self.ensure();
            }
            match self.way() {
                Way::Center => self.add(n, None),
                Way::Script => script(n),
            }
        })
    }

    fn schedule(&mut self, n: &Note, secs: f64) -> Option<Result<(), String>> {
        autoreleasepool(|_| {
            if self.way() == Way::Center {
                self.ensure();
            }
            if self.way() == Way::Script {
                return None;
            }
            if secs < SOONEST {
                // It waits in the engine: take back one scheduled with its
                // id, or that one would still show after the game closed.
                center().removePendingNotificationRequestsWithIdentifiers(&ids(&n.id));
                return None;
            }
            Some(self.add(n, Some(secs)))
        })
    }

    fn close(&mut self, id: Option<&str>, _app: &App) {
        autoreleasepool(|_| {
            // osascript's can't be taken back.
            if self.way() == Way::Script {
                return;
            }
            let c = center();
            match id {
                Some(id) => {
                    let ids = ids(id);
                    c.removePendingNotificationRequestsWithIdentifiers(&ids);
                    c.removeDeliveredNotificationsWithIdentifiers(&ids);
                }
                None => {
                    c.removeAllPendingNotificationRequests();
                    c.removeAllDeliveredNotifications();
                }
            }
        })
    }
}
