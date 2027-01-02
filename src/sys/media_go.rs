//! Shows where something plays: the window of the app Windows names for it, and in a browser the tab with its title (found
//! and chosen as a screen reader would). Call from an MTA worker: it waits on other programs.
//!
//! Privacy: titles are compared and forgotten; they are never logged.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement, IUIAutomationSelectionItemPattern, TreeScope_Descendants, UIA_CONTROLTYPE_ID, UIA_ControlTypePropertyId, UIA_NamePropertyId, UIA_PROPERTY_ID, UIA_SelectionItemPatternId, UIA_TabItemControlTypeId};
use windows::core::Interface;

use super::tasks;
use crate::util;

/// Whether a window is one of the app that plays.
pub fn is_source(window_id: Option<&str>, exe: Option<&str>, source: &str) -> bool {
    let same = |s: &str| s.eq_ignore_ascii_case(source);
    // "Spotify.exe" is a program's name, "Chrome" its name without the ending.
    !source.is_empty() && (window_id.is_some_and(same) || exe.map(util::file_name).is_some_and(|f| same(f) || f.rsplit_once('.').is_some_and(|(stem, _)| same(stem))))
}

/// Whether the name of a window or a tab says what plays.
pub fn names_it(shown: &str, title: &str) -> bool {
    let title = title.trim().to_lowercase();
    !title.is_empty() && shown.to_lowercase().contains(&title)
}

/// What to do with the open windows: `shown` already says what plays; else `tabs` are looked through, front to back.
#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    pub shown: Option<usize>,
    pub tabs: Vec<usize>,
}

/// Each window as (whether it is of the app that plays, its title).
pub fn plan(windows: &[(bool, &str)], title: &str) -> Plan {
    let tabs: Vec<usize> = (0..windows.len()).filter(|&i| windows[i].0).collect();
    // A window of an app Windows names in a way no window does is found by its title alone.
    let shown = windows.iter().position(|w| (w.0 || tabs.is_empty()) && names_it(w.1, title));
    Plan { shown, tabs: if shown.is_some() { Vec::new() } else { tabs } }
}

/// What the windows on the screen say of what plays: how many there are, and what would be done with them.
fn look(source: &str, title: &str) -> (Vec<tasks::Task>, Plan) {
    let windows = tasks::list();
    let seen: Vec<(bool, &str)> = windows.iter().map(|t| (is_source(tasks::app_id(t.hwnd).as_deref(), t.exe.as_deref(), source), t.title.as_str())).collect();
    let plan = plan(&seen, title);
    (windows, plan)
}

/// Brings up where the media plays.
pub fn go() {
    let Some((source, title)) = super::media::source() else { return };
    let (windows, plan) = look(&source, &title);
    if let Some(i) = plan.shown {
        return tasks::activate(windows[i].hwnd);
    }
    if !title.is_empty() && let Some(ua) = automation() {
        for &i in &plan.tabs {
            if select_tab(&ua, windows[i].hwnd, &title) {
                return tasks::activate(windows[i].hwnd);
            }
        }
    }
    match plan.tabs.first() {
        Some(&i) => tasks::activate(windows[i].hwnd),
        // No window: a Store app that sits by the clock comes up when it is opened again.
        None if source.contains('!') => {
            let _ = super::apps::launch(&super::apps::Target::Packaged(source));
        }
        None => {}
    }
}

/// For `hull probe media`: what was found, without a title.
pub fn report() {
    let Some((source, title)) = super::media::source() else { return };
    let (windows, plan) = look(&source, &title);
    println!("played by: {source}");
    println!("a window of it shows the title: {}", plan.shown.is_some());
    println!("other windows of it: {}", plan.tabs.len());
    if let Some(ua) = automation() {
        for &i in plan.shown.iter().chain(&plan.tabs) {
            let tabs = all_of(&ua, windows[i].hwnd, UIA_TabItemControlTypeId, &[UIA_NamePropertyId]);
            let named = tabs.iter().filter(|t| unsafe { t.CachedName() }.is_ok_and(|n| names_it(&String::from_utf16_lossy(&n), &title))).count();
            println!("  window {i}: {} tabs, {named} with the title", tabs.len());
        }
    }
}

fn select_tab(ua: &IUIAutomation, hwnd: HWND, title: &str) -> bool {
    all_of(ua, hwnd, UIA_TabItemControlTypeId, &[UIA_NamePropertyId]).into_iter().any(|tab| unsafe {
        tab.CachedName().is_ok_and(|n| names_it(&String::from_utf16_lossy(&n), title))
            && tab.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).and_then(|p| p.Select()).is_ok()
    })
}

/// What screen readers use to read other programs.
pub(super) fn automation() -> Option<IUIAutomation> {
    unsafe {
        let ua: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
        // A program that does not answer holds up only this worker, and not for long.
        if let Ok(t) = ua.cast::<IUIAutomation2>() {
            let _ = t.SetConnectionTimeout(2000);
            let _ = t.SetTransactionTimeout(4000);
        }
        Some(ua)
    }
}

/// Everything of one kind in a window, with the `cached` properties read along: one call into that program, not one for each.
pub(super) fn all_of(ua: &IUIAutomation, hwnd: HWND, kind: UIA_CONTROLTYPE_ID, cached: &[UIA_PROPERTY_ID]) -> Vec<IUIAutomationElement> {
    let find = || -> windows::core::Result<Vec<IUIAutomationElement>> {
        unsafe {
            let root = ua.ElementFromHandle(hwnd)?;
            let of_kind = ua.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0))?;
            let cache = ua.CreateCacheRequest()?;
            for p in cached {
                cache.AddProperty(*p)?;
            }
            let found = root.FindAllBuildCache(TreeScope_Descendants, &of_kind, &cache)?;
            Ok((0..found.Length()?).filter_map(|i| found.GetElement(i).ok()).collect())
        }
    };
    find().unwrap_or_default()
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_of_the_app_that_plays_is_known() {
        // Browsers name themselves as their window does, or as their program.
        assert!(is_source(Some("MSEdge"), Some(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"), "MSEdge"));
        assert!(is_source(None, Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe"), "Chrome"));
        assert!(is_source(None, Some(r"C:\Users\a\AppData\Roaming\Spotify\Spotify.exe"), "Spotify.exe"));
        // Store apps and Firefox: the window carries the same ID.
        assert!(is_source(Some("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), None, "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
        assert!(is_source(Some("308046B0AF4A39CB"), Some(r"C:\Program Files\Mozilla Firefox\firefox.exe"), "308046B0AF4A39CB"));
        assert!(!is_source(Some("Chrome"), Some(r"C:\x\chrome.exe"), "MSEdge"));
        assert!(!is_source(None, None, "Chrome"));
        assert!(!is_source(None, Some(r"C:\x\chrome.exe"), ""));
    }

    #[test]
    fn a_title_is_found_inside_a_window_name() {
        assert!(names_it("Evening Song - YouTube - Google Chrome", "evening song"));
        assert!(names_it("(3) Été indien - YouTube", "ÉTÉ INDIEN"));
        assert!(!names_it("Inbox - Google Chrome", "Evening song"));
        assert!(!names_it("Inbox - Google Chrome", ""));
        assert!(!names_it("Inbox - Google Chrome", "  "));
    }

    #[test]
    fn the_window_that_shows_it_comes_first() {
        let w = [(true, "Inbox - Google Chrome"), (false, "Evening song.txt - Notepad"), (true, "Evening song - YouTube - Google Chrome")];
        assert_eq!(plan(&w, "Evening song"), Plan { shown: Some(2), tabs: vec![] });
    }

    #[test]
    fn else_the_app_s_windows_are_looked_through() {
        let w = [(true, "Inbox - Google Chrome"), (false, "Evening song.txt - Notepad"), (true, "News - Google Chrome")];
        assert_eq!(plan(&w, "Evening song"), Plan { shown: None, tabs: vec![0, 2] });
        assert_eq!(plan(&w, ""), Plan { shown: None, tabs: vec![0, 2] });
    }

    #[test]
    fn an_app_nobody_knows_is_found_by_its_title() {
        let w = [(false, "Files"), (false, "Evening song - Some Player")];
        assert_eq!(plan(&w, "Evening song"), Plan { shown: Some(1), tabs: vec![] });
        assert_eq!(plan(&w, "Another"), Plan::default());
    }
}
