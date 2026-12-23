//! Notifications on Windows: toasts, through the WinRT notification API.
//!
//! A program that wasn't installed as a package (a `gay run` or a bundle)
//! names itself with an AppUserModelID, the game's `app-id`, registered under
//! the current user's `Software\Classes\AppUserModelId` with the game's title
//! as its display name, so the toast shows that title. `in` is a scheduled
//! toast (`ScheduledToastNotification`): Windows keeps it and shows it at its
//! time even after the game has closed (`schedule: system`), but drops it
//! when the computer was off more than about 5 minutes past that time.
//! Each toast is tagged with a hash of its id in the group `gay`, so showing,
//! scheduling or cancelling the same id finds it again, in a later run too.
//!
//! The AppUserModelID registration and the toast's XML follow gpui
//! (crates/gpui_platform_windows/src/system_notifications.rs, commit 8ed7a64,
//! https://github.com/zed-industries/gpui), Copyright 2022 - 2025 Zed
//! Industries, Inc., licensed under the Apache License, Version 2.0
//! (licenses/Apache-2.0.txt). Modified: written against the `windows`
//! crate's registry functions instead of `windows-registry`, with this
//! module's own tags, groups, scheduling, no actions, a sound (gpui's are
//! silent), a hidden first toast that makes Windows know the app, and a
//! toast that falls back to the game's name for its title and leaves out
//! empty lines.

use super::{App, Backend, Note, Status};
use std::collections::HashSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::DateTime;
use windows::UI::Notifications::{NotificationSetting, ScheduledToastNotification, ToastNotification, ToastNotificationManager, ToastNotifier};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows::core::{HSTRING, h};

/// The group of every toast the engine makes.
const GROUP: &str = "gay";
/// Windows wants a scheduled toast's time a little in the future; a shorter
/// `in` waits in the engine.
const SOONEST: f64 = 3.0;

#[derive(Default)]
pub struct Toasts {
    /// The notifier for an app-id, made once.
    notifier: Option<(String, ToastNotifier)>,
    /// App-ids registered in this process.
    registered: HashSet<String>,
}

/// A toast's tag: Windows takes at most 64 characters, so an id becomes a
/// hash of it (FNV-1a, the same in every run, so a later run finds it).
fn tag(id: &str) -> HSTRING {
    HSTRING::from(format!("{:016x}", crate::notify::fnv(id)))
}

/// A program that isn't a package can't read its notification setting or
/// schedule a toast before it has shown one, so the first use shows one that
/// doesn't pop up and takes it out of the action center at once (as the
/// Windows Community Toolkit's `ToastNotificationManagerCompat` does).
fn introduce(notifier: &ToastNotifier, app: &App) -> windows::core::Result<()> {
    let doc = XmlDocument::new()?;
    doc.LoadXml(h!("<toast><visual><binding template=\"ToastGeneric\"><text>.</text></binding></visual></toast>"))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    toast.SetSuppressPopup(true)?;
    toast.SetTag(h!("hello"))?;
    toast.SetGroup(h!("gay-hello"))?;
    notifier.Show(&toast)?;
    ToastNotificationManager::History()?.RemoveGroupedTagWithId(h!("hello"), h!("gay-hello"), &HSTRING::from(app.id.as_str()))
}

/// Registers the AppUserModelID so toasts show the game's name for a program
/// with no Start menu shortcut (after gpui's `register_app_user_model_id`).
fn register(app: &App) -> Result<(), String> {
    let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{}", app.id));
    let name: Vec<u16> = app.name.encode_utf16().chain(std::iter::once(0)).collect();
    // RegSetKeyValueW makes the key when it isn't there.
    let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, h!("DisplayName"), REG_SZ.0, Some(name.as_ptr().cast()), (name.len() * 2) as u32) };
    if r.is_ok() { Ok(()) } else { Err(format!("can't register {} for notifications: {r:?}", app.id)) }
}

/// The toast's XML: its title and body (after gpui's `toast_document`).
fn document(n: &Note) -> windows::core::Result<XmlDocument> {
    let doc = XmlDocument::new()?;
    let toast = doc.CreateElement(h!("toast"))?;
    doc.AppendChild(&toast)?;
    let visual = doc.CreateElement(h!("visual"))?;
    toast.AppendChild(&visual)?;
    let binding = doc.CreateElement(h!("binding"))?;
    binding.SetAttribute(h!("template"), h!("ToastGeneric"))?;
    visual.AppendChild(&binding)?;
    let title = if n.title.is_empty() { &n.app.name } else { &n.title };
    for text in [title, &n.body].into_iter().filter(|t| !t.is_empty()) {
        let e = doc.CreateElement(h!("text"))?;
        e.SetInnerText(&HSTRING::from(text.as_str()))?;
        binding.AppendChild(&e)?;
    }
    Ok(doc)
}

impl Toasts {
    fn notifier(&mut self, app: &App) -> Result<ToastNotifier, String> {
        if let Some((id, n)) = &self.notifier
            && *id == app.id
        {
            return Ok(n.clone());
        }
        if self.registered.insert(app.id.clone())
            && let Err(e) = register(app)
        {
            gay_formats::note!("[notify] {e}");
        }
        let n = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app.id.as_str())).map_err(|e| format!("no notifier for {}: {e}", app.id))?;
        if let Err(e) = introduce(&n, app) {
            gay_formats::note!("[notify] {}: {e}", app.id);
        }
        self.notifier = Some((app.id.clone(), n.clone()));
        Ok(n)
    }

    /// Take the scheduled toasts with this tag (all of the group's for None)
    /// off the schedule.
    fn unschedule(notifier: &ToastNotifier, tag: Option<&HSTRING>) -> windows::core::Result<()> {
        for t in notifier.GetScheduledToastNotifications()? {
            if t.Group()? == GROUP && tag.is_none_or(|tag| t.Tag().is_ok_and(|x| x == *tag)) {
                notifier.RemoveFromSchedule(&t)?;
            }
        }
        Ok(())
    }
}

impl Backend for Toasts {
    fn status(&mut self, app: &App) -> Status {
        let notifier = match self.notifier(app) {
            Ok(n) => n,
            Err(e) => {
                gay_formats::note!("[notify] {e}");
                return Status::NONE;
            }
        };
        match notifier.Setting() {
            Ok(NotificationSetting::Enabled) => Status { allowed: true, schedule: "system" },
            Ok(_) => Status::NONE,
            // Unknown: Windows shows them unless the player turned them off,
            // so say so rather than turn the game's notifications off.
            Err(e) => {
                gay_formats::note!("[notify] can't read the notification setting: {e}");
                Status { allowed: true, schedule: "system" }
            }
        }
    }

    fn show(&mut self, n: &Note) -> Result<(), String> {
        let notifier = self.notifier(&n.app)?;
        let tag = tag(&n.id);
        let shown = || -> windows::core::Result<()> {
            Self::unschedule(&notifier, Some(&tag))?;
            let toast = ToastNotification::CreateToastNotification(&document(n)?)?;
            toast.SetTag(&tag)?;
            toast.SetGroup(h!("gay"))?;
            // A toast with the same tag and group replaces the one shown.
            notifier.Show(&toast)
        };
        shown().map_err(|e| format!("{} not shown: {e}", n.id))
    }

    fn schedule(&mut self, n: &Note, secs: f64) -> Option<Result<(), String>> {
        let notifier = match self.notifier(&n.app) {
            Ok(x) => x,
            Err(e) => return Some(Err(e)),
        };
        if secs < SOONEST {
            // It waits in the engine: take back one scheduled with its id,
            // or that one would still show after the game closed.
            if let Err(e) = Self::unschedule(&notifier, Some(&tag(&n.id))) {
                gay_formats::note!("[notify] {}: {e}", n.id);
            }
            return None;
        }
        let at = SystemTime::now() + Duration::from_secs_f64(secs);
        // DateTime counts 100 ns from 1601-01-01.
        let ticks = at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() / 100) as i64 + 11_644_473_600 * 10_000_000;
        let tag = tag(&n.id);
        let scheduled = || -> windows::core::Result<()> {
            Self::unschedule(&notifier, Some(&tag))?;
            let t = ScheduledToastNotification::CreateScheduledToastNotification(&document(n)?, DateTime { UniversalTime: ticks })?;
            t.SetTag(&tag)?;
            t.SetGroup(h!("gay"))?;
            notifier.AddToSchedule(&t)
        };
        Some(scheduled().map_err(|e| format!("{} not scheduled: {e}", n.id)))
    }

    fn close(&mut self, id: Option<&str>, app: &App) {
        let notifier = match self.notifier(app) {
            Ok(x) => x,
            Err(e) => return gay_formats::note!("[notify] {e}"),
        };
        let tag = id.map(tag);
        if let Err(e) = Self::unschedule(&notifier, tag.as_ref()) {
            gay_formats::note!("[notify] cancel: {e}");
        }
        // The ones in the action center, from this run or an earlier one.
        let aumid = HSTRING::from(app.id.as_str());
        let r = ToastNotificationManager::History().and_then(|h| match &tag {
            Some(tag) => h.RemoveGroupedTagWithId(tag, h!("gay"), &aumid),
            None => h.RemoveGroupWithId(h!("gay"), &aumid),
        });
        if let Err(e) = r {
            gay_formats::note!("[notify] cancel: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tags_are_short_and_stable() {
        assert_eq!(super::tag("crops").len(), 16);
        assert_eq!(super::tag("crops"), super::tag("crops"));
        assert_ne!(super::tag("crops"), super::tag("crop"));
    }
}
