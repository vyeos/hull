//! Moving things with the pointer, as on macOS: an item along the top bar, to the dock's ends and back, or off the bar
//! (dropped well away from it) to take it away; a control out of the control centre onto the bar or the dock (it stays in
//! the control centre too), or one on the bar back into the control centre (it leaves the bar); controls within the control
//! centre to rearrange them. What moves follows the pointer as a small tile (`ghost`); where it would land is marked.
//! Every move is saved to the settings file at once.

use std::cell::{Cell, RefCell};

use super::{config, gdi, with_app};

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// An item of the bar or the dock's ends (its name in the settings).
    Item(String),
    /// A control of the control centre.
    Control(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    None,
    /// A zone of the bar or the dock (see `Config::zone_of`), at a place in it.
    Zone(usize, usize),
    /// The control centre, at a place among its controls.
    Controls(usize),
    /// Off the bar: dropped, the item goes.
    Remove,
}

struct Drag {
    src: Source,
    start: (i32, i32),
    active: bool,
}

thread_local! {
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
    static TARGET: Cell<Target> = const { Cell::new(Target::None) };
}

fn cursor() -> (i32, i32) {
    let mut p = windows::Win32::Foundation::POINT::default();
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

/// The name it has as an item of the bar, when it can be one.
fn as_item(src: &Source) -> Option<String> {
    match src {
        Source::Item(n) => Some(n.clone()),
        Source::Control(c) if c == "awake" || c == "media" || super::topbar::BAR_CONTROLS.contains(&c.as_str()) || super::extras::is_mine(c) => Some(c.clone()),
        Source::Control(_) => None,
    }
}

/// Its id as a control, when it is one.
fn as_control(src: &Source) -> Option<String> {
    let id = match src {
        Source::Item(n) | Source::Control(n) => n,
    };
    config::control(id).map(|_| id.clone())
}

fn label(src: &Source) -> String {
    let id = match src {
        Source::Item(n) | Source::Control(n) => n.as_str(),
    };
    config::control(id).map(|c| c.label.to_string()).or_else(|| config::BAR_ITEMS.iter().find(|b| b.0 == id).map(|b| b.1.to_string())).unwrap_or_else(|| id.to_string())
}

/// A press on something that can be moved: it moves once the pointer has gone a few pixels.
pub fn press(src: Source) {
    DRAG.with(|d| *d.borrow_mut() = Some(Drag { src, start: cursor(), active: false }));
}

/// What is being moved, while it is.
pub fn moving() -> Option<Source> {
    DRAG.with(|d| d.borrow().as_ref().filter(|d| d.active).map(|d| d.src.clone()))
}

/// Where it would land now (the surfaces draw their mark from it).
pub fn target() -> Target {
    TARGET.with(|t| t.get())
}

/// Screenshot mode: something being moved (or nothing), where it would land, and its tile at `at` (screen pixels).
pub fn shot(src: Option<Source>, t: Target, at: (i32, i32)) {
    super::ghost::hide();
    DRAG.with(|d| *d.borrow_mut() = src.clone().map(|src| Drag { src, start: at, active: true }));
    if let Some(src) = src {
        let id = match &src {
            Source::Item(n) | Source::Control(n) => n.clone(),
        };
        super::ghost::show(super::ghost::Look::Glyph(super::topbar::icon_of(&id), label(&src)), at.0, at.1);
        super::ghost::move_to(at.0, at.1, t != Target::None);
        super::autohide::wake();
    }
    set_target(t);
}

/// Forgets a press (the panel it began on closed).
pub fn cancel() {
    let was = DRAG.with(|d| d.borrow_mut().take()).is_some_and(|d| d.active);
    if was {
        super::ghost::hide();
        set_target(Target::None);
    }
}

/// Whether `pt` is near a bar or the dock (dropped there, nothing is taken away).
fn near_bars(pt: (i32, i32)) -> bool {
    let close = |r: windows::Win32::Foundation::RECT, m: i32| pt.0 >= r.left - m && pt.0 < r.right + m && pt.1 >= r.top - m && pt.1 < r.bottom + m;
    with_app(|a| {
        let m = a.topbar.views[0].surf.px(48.0);
        let mut rects = Vec::new();
        for v in &a.topbar.views {
            rects.push(v.rest);
        }
        for v in &a.taskbar.views {
            rects.push(v.rest);
        }
        rects.into_iter().any(|r| close(r, m))
    })
    .unwrap_or(true)
}

fn find_target(src: &Source, pt: (i32, i32)) -> Target {
    if let Some(item) = as_item(src) {
        let slot = super::topbar::drop_slot(pt).or_else(|| super::taskbar::drop_slot(pt));
        if let Some((z, at)) = slot {
            // The island belongs to the bar.
            if !(item == "island" && z >= 3) {
                return Target::Zone(z, at);
            }
        }
    }
    if let Some(at) = super::quick::drop_index(pt) {
        if as_control(src).is_some() {
            return Target::Controls(at);
        }
    }
    if matches!(src, Source::Item(_)) && !near_bars(pt) && super::quick::drop_index(pt).is_none() {
        return Target::Remove;
    }
    Target::None
}

fn set_target(t: Target) {
    if TARGET.with(|x| x.replace(t)) != t {
        with_app(|a| {
            gdi::invalidate(a.topbar.hwnd);
            gdi::invalidate(a.taskbar.hwnd);
            gdi::invalidate(a.quick.hwnd);
        });
    }
}

fn redraw_all() {
    with_app(|a| {
        for v in &a.topbar.views {
            gdi::invalidate(v.hwnd);
        }
        for v in &a.taskbar.views {
            gdi::invalidate(v.hwnd);
        }
        gdi::invalidate(a.quick.hwnd);
    });
}

/// The pointer moved. Returns true while something is being moved (the surface leaves its own hover alone).
pub fn on_move() -> bool {
    let pt = cursor();
    let started = DRAG.with(|d| {
        let mut d = d.borrow_mut();
        let Some(drag) = d.as_mut() else { return None };
        if drag.active {
            return Some(false);
        }
        let need = with_app(|a| a.topbar.views[0].surf.px(6.0)).unwrap_or(6);
        if (pt.0 - drag.start.0).abs().max((pt.1 - drag.start.1).abs()) < need {
            return None;
        }
        drag.active = true;
        Some(true)
    });
    let Some(just_started) = started else { return false };
    let Some(src) = moving() else { return false };
    if just_started {
        let id = match &src {
            Source::Item(n) | Source::Control(n) => n.clone(),
        };
        super::ghost::show(super::ghost::Look::Glyph(super::topbar::icon_of(&id), label(&src)), pt.0, pt.1);
        // The dock and the bar come out (also one with nothing on it), to drop it on.
        super::autohide::wake();
        redraw_all();
    }
    let t = find_target(&src, pt);
    set_target(t);
    super::ghost::move_to(pt.0, pt.1, t != Target::None);
    true
}

/// The button came up. Returns true when something was moved (and dropped): the press is not a click then.
pub fn release() -> bool {
    let Some(drag) = DRAG.with(|d| d.borrow_mut().take()) else { return false };
    if !drag.active {
        return false;
    }
    super::ghost::hide();
    let t = find_target(&drag.src, cursor());
    set_target(Target::None);
    apply(&drag.src, t);
    redraw_all();
    true
}

/// What a drop changes in the settings. Pure.
pub fn dropped(c: &mut config::Config, src: &Source, t: Target) {
    match t {
        Target::None => {}
        Target::Zone(z, at) => {
            let Some(item) = as_item(src) else { return };
            // Moving along its own zone: its own place does not count.
            let at = match c.zone(z).iter().position(|i| *i == item) {
                Some(old) if old < at && at != usize::MAX => at - 1,
                _ => at,
            };
            c.place_item(&item, Some((z, at)));
        }
        Target::Controls(at) => {
            let Some(id) = as_control(src) else { return };
            let old = c.controls.iter().position(|i| config::entry_id(i) == id);
            let at = match old {
                Some(old) if old < at && at != usize::MAX => at - 1,
                _ => at,
            };
            // It keeps the size it had.
            let entry = old.map(|i| c.controls.remove(i)).unwrap_or_else(|| id.clone());
            let at = at.min(c.controls.len());
            c.controls.insert(at, entry);
            config::tidy_pages(&mut c.controls);
            // A control on the bar dragged back in leaves the bar.
            if matches!(src, Source::Item(_)) {
                c.place_item(&id, None);
            }
        }
        Target::Remove => {
            if let Source::Item(item) = src {
                c.place_item(item, None);
            }
        }
    }
}

fn apply(src: &Source, t: Target) {
    if t == Target::None {
        return;
    }
    config::update(|c| dropped(c, src, t));
    crate::log!("moved: {:?} to {:?}", src, t);
    super::apply_layout_change();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_change_the_settings() {
        let mut c = config::Config::default();
        // A control out of the control centre, onto the bar's right part, first: it stays in the control centre too.
        dropped(&mut c, &Source::Control("wifi".into()), Target::Zone(2, 0));
        assert_eq!(c.right[0], "wifi");
        assert!(c.controls.contains(&"wifi:m".to_string()));
        // Along the same part: its own place does not count.
        dropped(&mut c, &Source::Item("wifi".into()), Target::Zone(2, 3));
        assert_eq!(c.right.iter().position(|i| i == "wifi"), Some(2));
        // To the dock's right end.
        dropped(&mut c, &Source::Item("bell".into()), Target::Zone(4, 0));
        assert_eq!(c.dock_right, vec!["bell"]);
        assert_eq!(c.zone_of("bell"), Some(4));
        // Back into the control centre: it leaves the bar.
        dropped(&mut c, &Source::Item("wifi".into()), Target::Controls(0));
        assert_eq!(c.zone_of("wifi"), None);
        assert_eq!(c.controls[0], "wifi:m");
        // Off the bar.
        dropped(&mut c, &Source::Item("bell".into()), Target::Remove);
        assert_eq!(c.zone_of("bell"), None);
        // Controls rearranged: the last one first.
        let last = c.controls.last().cloned().unwrap();
        dropped(&mut c, &Source::Control(last.clone()), Target::Controls(0));
        assert_eq!(c.controls[0], last);
        // Hull settings cannot go on the bar.
        dropped(&mut c, &Source::Control("hullsettings".into()), Target::Zone(0, 0));
        assert_eq!(c.zone_of("hullsettings"), None);
    }
}
