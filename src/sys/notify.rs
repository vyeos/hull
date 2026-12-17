//! Other programs' notifications (the toasts in Windows' list), read with WinRT `UserNotificationListener`.
//!
//! From RustyFiles' `toasts/mod.rs` (measured on build 26300, unpackaged program): `GetAccessStatus()` and
//! `GetNotificationsAsync(Toast)` work; the `NotificationChanged` event needs package identity and throws, so the list is
//! POLLED. Access is the user's choice in Settings > Privacy > Notifications: Hull only reads it and never calls
//! `RequestAccessAsync` (which shows a prompt).
//!
//! Privacy: notification texts are the user's. They are never logged or written anywhere.

use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds};

#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub body: String,
    /// When it arrived, as Windows' 100-ns ticks since 1601.
    pub when: i64,
    /// The app's logo, when Windows has one for it.
    pub logo: Option<std::sync::Arc<super::image::Image>>,
    /// The app's ID (AppUserModelID), to find its tile on the dock.
    pub app_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Allowed,
    Denied,
    Unspecified,
    /// The API itself failed (older Windows, policy).
    Unavailable,
}

pub fn access() -> Access {
    let Ok(l) = UserNotificationListener::Current() else { return Access::Unavailable };
    match l.GetAccessStatus() {
        Ok(s) if s == UserNotificationListenerAccessStatus::Allowed => Access::Allowed,
        Ok(s) if s == UserNotificationListenerAccessStatus::Denied => Access::Denied,
        Ok(_) => Access::Unspecified,
        Err(_) => Access::Unavailable,
    }
}

/// The current list, newest first. Blocks for a few milliseconds: a worker thread.
pub fn list() -> windows::core::Result<Vec<Toast>> {
    let l = UserNotificationListener::Current()?;
    let items = l.GetNotificationsAsync(NotificationKinds::Toast)?.join()?;
    let mut out = Vec::new();
    for n in items {
        let id = n.Id().unwrap_or(0);
        let when = n.CreationTime().map(|t| t.UniversalTime).unwrap_or(0);
        let info = n.AppInfo().ok();
        let app = info.as_ref().and_then(|a| a.DisplayInfo().ok()).and_then(|d| d.DisplayName().ok()).map(|s| s.to_string()).unwrap_or_default();
        let logo = info.as_ref().and_then(logo_of);
        let app_id = info.as_ref().and_then(|a| a.AppUserModelId().ok()).map(|s| s.to_string()).unwrap_or_default();
        let mut texts: Vec<String> = Vec::new();
        if let Ok(visual) = n.Notification().and_then(|t| t.Visual()) {
            if let Ok(binding) = visual.GetBinding(&KnownNotificationBindings::ToastGeneric()?) {
                if let Ok(elems) = binding.GetTextElements() {
                    for e in elems {
                        if let Ok(t) = e.Text() {
                            texts.push(t.to_string());
                        }
                    }
                }
            }
        }
        let title = texts.first().cloned().unwrap_or_default();
        let body = texts.iter().skip(1).cloned().collect::<Vec<_>>().join("\n");
        out.push(Toast { id, app, title, body, when, logo, app_id });
    }
    out.sort_by(|a, b| b.when.cmp(&a.when));
    Ok(out)
}

thread_local! {
    /// Logos by app ID, read once per app (the watcher thread asks every 3 s).
    static LOGOS: std::cell::RefCell<std::collections::HashMap<String, Option<std::sync::Arc<super::image::Image>>>> = Default::default();
}

fn logo_of(info: &windows::ApplicationModel::AppInfo) -> Option<std::sync::Arc<super::image::Image>> {
    let key = info.AppUserModelId().map(|s| s.to_string()).unwrap_or_default();
    if let Some(l) = LOGOS.with(|m| m.borrow().get(&key).cloned()) {
        return l;
    }
    // The icon Windows shows in its app list, as on the dock. The logo a Store app gives for itself has wide empty
    // margins (Snipping Tool's fills a third of its picture), so it is only for the apps that are not in that list.
    let l = (!key.is_empty()).then(|| super::image::shell_item(&format!("shell:AppsFolder\\{key}"), 96)).flatten().or_else(|| {
        info.DisplayInfo()
            .ok()
            .and_then(|d| d.GetLogo(windows::Foundation::Size { Width: 64.0, Height: 64.0 }).ok())
            .and_then(|r| super::image::read_stream(&r.into()))
            .and_then(|b| super::image::decode(&b, 64))
    });
    LOGOS.with(|m| m.borrow_mut().insert(key, l.clone()));
    l
}

/// The ids in `now` that were not in `before`: what to show a banner for. Pure.
pub fn new_since(before: &[u32], now: &[Toast]) -> Vec<Toast> {
    now.iter().filter(|t| !before.contains(&t.id)).cloned().collect()
}

/// Removes every notification from Windows' list. `ClearNotifications` fails for a program without package identity
/// ("Element not found", 11 Dec 2026), so each one is removed by id when it does. Returns how many were removed.
pub fn clear_all(ids: &[u32]) -> windows::core::Result<usize> {
    let l = UserNotificationListener::Current()?;
    if l.ClearNotifications().is_ok() {
        return Ok(ids.len());
    }
    let mut n = 0;
    let mut last = Ok(());
    for id in ids {
        match l.RemoveNotification(*id) {
            Ok(()) => n += 1,
            Err(e) => last = Err(e),
        }
    }
    if n == 0 { last.map(|_| 0) } else { Ok(n) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_new_ones() {
        let t = |id| Toast { id, app: String::new(), title: String::new(), body: String::new(), when: 0, logo: None, app_id: String::new() };
        let now = vec![t(3), t(2), t(1)];
        let new = new_since(&[1, 2], &now);
        assert_eq!(new.len(), 1);
        assert_eq!(new[0].id, 3);
    }
}
