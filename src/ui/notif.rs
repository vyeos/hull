//! Notifications: a panel listing other apps' notifications (from Windows' own list), and new ones shown in the island.
//!
//! The list is polled every 3 s on a worker, because the change event needs package identity (RustyFiles measured it).
//! Island notes: off beside Explorer unless `--banners` (Windows shows its own toasts there), always on in Shell mode, and
//! held back while Do not disturb is on. Tray balloons that programs send to Hull's tray host become notes too.
//!
//! Privacy: texts live in memory only, never in the log.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::anim::{self, Presence};
use super::draw::{self, R, Surface, Text, icon, theme};
use super::{App, Mail, gdi, post_mail, with_app};
use crate::sys::notify::{self, Access, Toast};
use crate::sys::tray::Balloon;
use crate::util;

/// Notes shown so far, and the title of the last one (memory only; read by the self-test).
pub static BANNERS_SHOWN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub static LAST_BANNER: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

const W: f32 = 380.0;
const M: f32 = 28.0;
const PAD: f32 = 14.0;
const HEAD: f32 = 48.0;
const CARD: f32 = 78.0;
const GAP: f32 = 8.0;
/// An app's icon on a notification, here and on the pop-up (DIPs).
pub const ICON: f32 = 42.0;

#[derive(Clone, Debug, Default)]
pub struct Item {
    /// Windows' id for it (0 for tray balloons and samples).
    pub id: u32,
    pub app: String,
    pub title: String,
    pub body: String,
    pub logo: Option<std::sync::Arc<crate::sys::image::Image>>,
    /// The app's ID, to find its tile on the dock ("" when not known).
    pub app_id: String,
    /// When it arrived, as Windows' 100-ns ticks since 1601 (0: not from Windows' list).
    pub when: i64,
}

impl Item {
    fn from_toast(t: &Toast) -> Item {
        Item { id: t.id, app: t.app.clone(), title: t.title.clone(), body: t.body.clone(), logo: t.logo.clone(), app_id: t.app_id.clone(), when: t.when }
    }
}

/// Hull's own icon for the parts of Windows that send notifications without any.
fn own_icon(app_id: &str) -> Option<&'static str> {
    Some(match app_id {
        "Windows.SystemToast.AutoPlay" => icon::PLAY,
        "Windows.SystemToast.Bthprops" => icon::BLUETOOTH,
        "Windows.SystemToast.Usb.Notification" => icon::USB,
        "Windows.SystemToast.HelloFace" => icon::FACE,
        "Hull.timer" => icon::TIMER,
        "Hull.event" => icon::CALENDAR,
        "Hull.agent" => icon::AGENT,
        _ => return None,
    })
}

/// The picture on a notification: its app's logo, else an icon of ours, else the first letter of the app's name.
pub fn tile(c: &mut draw::Canvas, it: &Item, r: R) {
    const CORNER: f32 = 10.0;
    match (&it.logo, own_icon(&it.app_id)) {
        (Some(img), _) => c.logo_tile(img, &it.app, r, CORNER),
        (None, Some(ic)) => c.icon_tile(ic, &it.app, r, CORNER),
        (None, None) => c.letter_tile(&it.app, r, CORNER),
    }
}

pub struct Notif {
    pub panel: HWND,
    pub items: Vec<Item>,
    pub seen: Vec<u32>,
    pub first_poll: bool,
    pub access: Option<Access>,
    pub pres: Presence,
    /// Dismissed here: kept out of the list even when Windows refuses to remove them.
    dismissed: std::collections::HashSet<u32>,
    surf: Surface,
    clear: R,
    clear_hover: bool,
    /// The Do not disturb button.
    dnd: R,
    dnd_hover: bool,
    cards: Vec<(R, R, u32)>,
    hover_card: Option<u32>,
    scroll: f32,
    origin: (i32, i32),
    anchor: super::screens::Anchor,
    /// The list's height and what of it shows (DIPs), for the scroll bar and dragging.
    list: (f32, f32),
    bar: R,
    /// A press on the list: where (pixels y), the scroll then, on the bar's thumb, and whether it has moved enough to scroll.
    drag: Option<(i32, f32, bool, bool)>,
}

impl Notif {
    pub fn create() -> Notif {
        let pc = gdi::register_class("HullNotifPanel", Some(panel_proc));
        let panel = draw::layered_popup(pc, WS_EX_TOPMOST);
        Notif {
            panel,
            items: Vec::new(),
            seen: Vec::new(),
            first_poll: true,
            access: None,
            pres: Presence::new(),
            dismissed: Default::default(),
            surf: Surface::new(panel),
            clear: R::default(),
            clear_hover: false,
            dnd: R::default(),
            dnd_hover: false,
            cards: Vec::new(),
            hover_card: None,
            scroll: 0.0,
            origin: (0, 0),
            anchor: Default::default(),
            list: (0.0, 0.0),
            bar: R::default(),
            drag: None,
        }
    }
}

static LOOK: crate::util::Bell = crate::util::Bell::new();

/// Windows' list may have changed (its own banner showed, the screen came on, the panel opens): it is read now.
pub fn look_now() {
    LOOK.ring();
}

/// How long until the list is read again. Windows does not say when it changes to a program like Hull, but its banner does:
/// once one was heard to come with a notification, the regular look is only for those that come without a banner. While the
/// screen is off nobody sees one, and without access there is only that to look for. Pure.
fn pause(access: Access, screen_off: bool, heard: bool) -> std::time::Duration {
    std::time::Duration::from_secs(match (access, screen_off) {
        (_, true) => 600,
        (Access::Allowed, _) if heard => 10,
        (Access::Allowed, _) => 3,
        _ => 30,
    })
}

/// Follows Windows' notification list, and whether Hull may read it (the user can say so in Windows' settings at any time).
pub fn start_watcher() {
    super::spawn("hull-notify", || {
        let mut access = None;
        let (mut newest, mut rung, mut heard) = (0, false, false);
        loop {
            let now = notify::access();
            if access != Some(now) {
                access = Some(now);
                post_mail(Mail::Log(format!("notifications: access {now:?}")));
                post_mail(Mail::Access(now));
                if now != Access::Allowed {
                    post_mail(Mail::Toasts(Vec::new()));
                }
            }
            let mut news = false;
            if now == Access::Allowed {
                if let Ok(list) = notify::list() {
                    let last = list.iter().map(|t| t.when).max().unwrap_or(0);
                    news = last > newest;
                    heard |= rung && newest > 0 && news;
                    newest = newest.max(last);
                    post_mail(Mail::Toasts(list));
                }
            }
            // The banner can be a moment ahead of the list.
            let again = rung && !news && now == Access::Allowed;
            rung = LOOK.wait(if again { std::time::Duration::from_secs(1) } else { pause(now, super::idle::screen_off(), heard) });
        }
    });
}

pub fn on_access(a: Access) {
    with_app(|x| {
        // What was there before Hull could read it is not news.
        if a == Access::Allowed {
            x.notif.first_poll = true;
        }
        x.notif.access = Some(a);
        gdi::invalidate(x.notif.panel);
    });
}

fn notes_on(a: &App) -> bool {
    (a.opts.banners || a.mode == crate::sys::mode::Mode::Shell) && !a.quick.focus
}

/// Wheel turns the panel received, how far it is scrolled (DIPs), how many items it lists, and where "Clear all" is on
/// screen (pixels): read by the self-test.
pub static SCROLLED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub static SCROLL_Y: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub static ITEM_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub static CLEAR_AT: std::sync::Mutex<(i32, i32)> = std::sync::Mutex::new((0, 0));

/// Fills the panel with `n` sample notifications (self-tests and screenshots: real ones never appear there).
pub fn load_samples(n: usize) {
    SAMPLES.store(true, std::sync::atomic::Ordering::SeqCst);
    with_app(|a| {
        a.notif.items = (0..n)
            .map(|i| Item { id: 9000 + i as u32, app: ["Calendar", "Mail", "Hull"][i % 3].into(), title: format!("Sample notification {}", i + 1), body: "Shown by a self-test.".into(), ..Default::default() })
            .collect();
        gdi::invalidate(a.notif.panel);
    });
}

/// Screenshot mode shows sample notifications: the watcher's real list must not replace them.
pub static SAMPLES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn on_list(list: Vec<Toast>) {
    if SAMPLES.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let (new, on) = with_app(|a| {
        let new = if a.notif.first_poll { Vec::new() } else { notify::new_since(&a.notif.seen, &list) };
        a.notif.first_poll = false;
        let ids: Vec<u32> = list.iter().map(|t| t.id).collect();
        // Polled every few seconds: nothing to draw when the list is the same.
        let changed = a.notif.seen != ids || a.notif.items.is_empty() != list.is_empty();
        a.notif.seen = ids;
        // Newest first, as Windows gives them; minus the ones dismissed here.
        let gone = &a.notif.dismissed;
        a.notif.items = list.iter().filter(|t| !gone.contains(&t.id)).map(Item::from_toast).collect();
        a.taskbar.toast_count = a.notif.items.len();
        if changed {
            super::taskbar::refresh_badges(a);
            gdi::invalidate(a.topbar.hwnd);
            gdi::invalidate(a.notif.panel);
        }
        (new, notes_on(a))
    })
    .unwrap_or_default();
    // A code to type in waits in the island, also while banners are off or held back.
    for t in &new {
        super::extras::on_note(&t.title, &t.body, &t.app);
    }
    if on {
        // A screenshot that waits on its card needs no words beside it.
        let shown = super::capture::just_shown();
        for t in new.into_iter().filter(|t| !(shown && t.app_id.starts_with(SNIPPING_TOOL))) {
            super::island::note(Item::from_toast(&t));
        }
    }
}

pub fn banner_from_balloon(b: Balloon) {
    super::extras::on_note(&b.title, &b.text, &b.app);
    if with_app(|a| notes_on(a)).unwrap_or(false) {
        super::island::note(Item { app: b.app, title: b.title, body: b.text, ..Default::default() });
    }
}

pub fn toggle_panel() {
    super::autohide::wake();
    let Some(open) = with_app(|a| a.notif.pres.open) else { return };
    if open {
        close(true);
        return;
    }
    look_now();
    let hwnd = with_app(|a| a.notif.panel).unwrap_or_default();
    super::close_popups_except(hwnd);
    let at = super::screens::panel_anchor(&["bell"]);
    with_app(|a| {
        let n = &mut a.notif;
        n.scroll = 0.0;
        n.drag = None;
        n.pres.show(true);
        // At the bell (top right, where it sits by default), else where it was opened from.
        n.anchor = at;
        render(a);
    });
    draw::show(hwnd, true, true);
    crate::sys::tasks::activate(hwnd);
    with_app(|a| gdi::invalidate(a.topbar.hwnd));
}

/// Draws it once, unseen (see `warm`).
pub fn warm(a: &mut App) {
    if a.notif.pres.open || !a.notif.pres.gone() {
        return;
    }
    a.notif.pres.show(false);
    render(a);
    a.notif.pres.hide(false);
    render(a);
}

pub fn close(animate: bool) {
    with_app(|a| {
        if !a.notif.pres.open {
            return;
        }
        a.notif.pres.hide(animate);
        gdi::invalidate(a.notif.panel);
        gdi::invalidate(a.topbar.hwnd);
    });
}

/// The list's full height for `n` notifications (DIPs).
fn list_h(n: usize) -> f32 {
    if n == 0 { 130.0 } else { n as f32 * (CARD + GAP) - GAP }
}

/// The panel's height (DIPs): the whole list, up to about two thirds of the screen; beyond that it scrolls.
fn panel_h(n: usize, scale: f32) -> f32 {
    let work = gdi::work_area();
    let max_h = ((work.bottom - work.top) as f32 / scale * 0.68).max(260.0);
    (HEAD + list_h(n) + PAD).min(max_h)
}

fn render(a: &mut App) {
    let quiet = a.quick.focus;
    let n = &mut a.notif;
    let hwnd = n.panel;
    if n.pres.gone() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        if n.surf.w > 0 {
            n.surf.rest();
        }
        return;
    }
    let items = n.items.clone();
    let list_h = list_h(items.len());
    let h = panel_h(items.len(), n.surf.scale);
    let view = h - HEAD - PAD;
    n.scroll = n.scroll.clamp(0.0, (list_h - view).max(0.0));
    n.list = (list_h, view);
    let dragging_bar = n.drag.is_some_and(|d| d.2);
    let mut bar = R::default();
    let scroll = n.scroll;
    let access = n.access;
    let k = n.pres.t.value();
    let hover = n.clear_hover;
    let hover_card = n.hover_card;
    let mut cards = Vec::new();
    let mut clear = R::default();
    let mut dnd = R::default();
    let dnd_hover = n.dnd_hover;
    // Placed each time: shorter or taller as notifications come and go, it keeps its distance from its bar.
    let (px, py) = n.anchor.place(n.surf.px(W), n.surf.px(h), n.surf.px(super::screens::GAP));
    n.origin = (px - n.surf.px(M), py - n.surf.px(M));
    let (ox, oy) = n.anchor.origin(W, h, M);
    let (tx, ty) = n.anchor.toward(4.0 * (1.0 - k));
    n.surf.draw(W + M * 2.0, h + M * 2.0, |c| {
        let sc = 0.96 + 0.04 * k;
        c.with_transform(sc, ox, oy, tx, ty, |c| {
            c.panel(M, M, W, h, 16.0);
            let x0 = M + PAD;
            let inner = W - PAD * 2.0;
            c.text("Notifications", x0, M, 200.0, HEAD, &Text::new(13.5, theme::text()).w(600));
            if !items.is_empty() {
                let t = Text::new(12.0, if hover { theme::text() } else { theme::muted() }).w(500).center();
                let cw = draw::measure("Clear all", &t) + 20.0;
                clear = R::new(M + W - PAD - cw, M + 12.0, cw, 24.0);
                c.rrect(clear.x, clear.y, clear.w, clear.h, 12.0, if hover { theme::fill_hover() } else { theme::fill() });
                c.text("Clear all", clear.x, clear.y, clear.w, clear.h, &t);
            }
            // Do not disturb, beside it: nothing pops up while it is on, and everything still lands here.
            {
                let col = if quiet { theme::accent() } else if dnd_hover { theme::text() } else { theme::muted() };
                let t = Text::new(12.0, col).w(500);
                let tw = draw::measure("Do not disturb", &t);
                let right = if items.is_empty() { M + W - PAD } else { clear.x - 6.0 };
                dnd = R::new(right - tw - 36.0, M + 12.0, tw + 36.0, 24.0);
                let fill = if quiet { theme::accent().alpha(if dnd_hover { 0.24 } else { 0.16 }) } else if dnd_hover { theme::fill_hover() } else { theme::fill() };
                c.rrect(dnd.x, dnd.y, dnd.w, dnd.h, 12.0, fill);
                c.icon(if quiet { icon::DND_F } else { icon::DND }, dnd.x + 15.0, dnd.cy(), 13.0, col, 1.8);
                c.text("Do not disturb", dnd.x + 26.0, dnd.y, tw + 4.0, dnd.h, &t);
            }
            let top = M + HEAD;
            if items.is_empty() {
                let cy = top + 44.0;
                c.circle(M + W / 2.0, cy, 22.0, theme::fill());
                c.icon(icon::BELL, M + W / 2.0, cy, 20.0, theme::faint(), 1.7);
                c.text("No notifications", M, cy + 30.0, W, 20.0, &Text::new(13.0, theme::muted()).w(500).center());
                let sub = match access {
                    Some(Access::Allowed) | None => "You're all caught up.",
                    _ => "Hull can't read notifications: allow it under Settings › Privacy › Notifications.",
                };
                c.text(sub, M + 24.0, cy + 50.0, W - 48.0, 34.0, &Text::new(11.5, theme::faint()).center().wrap());
                return;
            }
            c.with_clip(M, top, W, view, 0.0, 1.0, |c| {
                let mut y = top - scroll;
                for it in &items {
                    if y + CARD >= top && y <= top + view {
                        let r = R::new(x0, y, inner, CARD);
                        c.rrect(r.x, r.y, r.w, r.h, 12.0, theme::fill());
                        c.rrect_line(r.x, r.y, r.w, r.h, 12.0, theme::border(), 1.0);
                        let pic = R::new(r.x + 14.0, r.cy() - ICON / 2.0, ICON, ICON);
                        tile(c, it, pic);
                        // Dismiss (on hover).
                        let x = R::new(r.right() - 30.0, r.y + 8.0, 22.0, 22.0);
                        if hover_card == Some(it.id) {
                            c.circle(x.cx(), x.cy(), 11.0, theme::fill_hover().alpha(1.6));
                            c.icon(icon::CLOSE, x.cx(), x.cy(), 11.0, theme::text_2(), 1.8);
                        }
                        if y >= top - 1.0 {
                            cards.push((r, x, it.id));
                        }
                        let tx = pic.right() + 12.0;
                        let tw = r.right() - tx - 12.0;
                        c.text(&it.app, tx, r.y + 13.0, tw, 16.0, &Text::new(11.0, theme::faint()).w(500));
                        c.text(&it.title, tx, r.y + 29.0, tw, 18.0, &Text::new(13.0, theme::text()).w(600));
                        c.text(&it.body, tx, r.y + 48.0, tw, 28.0, &Text::new(12.0, theme::muted()).wrap());
                    }
                    y += CARD + GAP;
                }
            });
            // A scroll bar when the list is longer than the panel: a thin thumb at the right, wider while held.
            if list_h > view + 0.5 {
                let th = (view * view / list_h).max(28.0);
                let ty = top + (view - th) * (scroll / (list_h - view));
                let w = if dragging_bar { 5.0 } else { 3.0 };
                bar = R::new(M + W - 9.0, ty, 8.0, th);
                c.rrect(M + W - 4.5 - w / 2.0, ty + 2.0, w, th - 4.0, w / 2.0, if dragging_bar { theme::muted() } else { theme::faint() });
            }
        });
    });
    n.clear = clear;
    n.dnd = dnd;
    n.cards = cards;
    n.bar = bar;
    SCROLL_Y.store(n.scroll as u32, std::sync::atomic::Ordering::SeqCst);
    ITEM_COUNT.store(n.items.len(), std::sync::atomic::Ordering::SeqCst);
    if let Ok(mut at) = CLEAR_AT.lock() {
        // `clear` was laid out inside the opening transform; once open that transform is the identity.
        *at = (n.origin.0 + (clear.cx() * n.surf.scale) as i32, n.origin.1 + (clear.cy() * n.surf.scale) as i32);
    }
    n.surf.present(n.origin.0, n.origin.1, k);
    if n.pres.moving() {
        anim::frame(hwnd);
    }
}

/// What a click on a notification brings up. Pure.
#[derive(Debug, PartialEq)]
pub enum Opens {
    /// A window of the app (index into the windows given).
    Window(usize),
    /// An "All apps" entry (index into the index given).
    Entry(usize),
    /// The app by its ID alone, through the shell.
    Id(String),
    Nothing,
}

/// Which window, else which app, a notification from `app_id` / `app` (its display name) belongs to. `windows` gives
/// each open window's program, app ID and the name its app goes by. Pure.
pub fn what_opens(app_id: &str, app: &str, windows: &[(Option<String>, Option<String>, String)], index: &[crate::sys::apps::Entry]) -> Opens {
    use crate::sys::apps::Target;
    if app_id.is_empty() && app.is_empty() {
        return Opens::Nothing;
    }
    if let Some(i) = windows.iter().position(|(exe, id, name)| super::pins::note_is_from(app_id, app, exe.as_deref(), id.as_deref(), name)) {
        return Opens::Window(i);
    }
    let by_id = (!app_id.is_empty())
        .then(|| {
            index.iter().position(|e| {
                e.is_app
                    && match &e.target {
                        Target::Packaged(id) | Target::Shell(id) => id.eq_ignore_ascii_case(app_id),
                        Target::Path(p) => p.eq_ignore_ascii_case(app_id),
                    }
            })
        })
        .flatten();
    if let Some(i) = by_id.or_else(|| (!app.is_empty()).then(|| index.iter().position(|e| e.is_app && e.name.eq_ignore_ascii_case(app))).flatten()) {
        return Opens::Entry(i);
    }
    if !app_id.is_empty() {
        return Opens::Id(app_id.to_string());
    }
    Opens::Nothing
}

/// A notification clicked (a banner, a corner card or the panel's card): its app comes forward (a window of it, else
/// it starts) and the notification is dismissed. For one that no app can be found for, Hull says so and leaves it: returns
/// false.
pub fn open(item: &Item) -> bool {
    // Hull's own.
    match item.app_id.as_str() {
        "Hull.timer" | "Hull.agent" => return true,
        "Hull.event" => {
            super::calendar::open();
            return true;
        }
        _ => {}
    }
    let own = super::pins::own_exe();
    let found = with_app(|a| {
        let windows: Vec<(Option<String>, Option<String>, String)> = a
            .taskbar
            .tasks
            .iter()
            .map(|t| {
                // A window says whose it is only some time after it opens: asked again when it had not.
                let id = a.taskbar.app_ids.get(&(t.hwnd.0 as isize)).cloned().flatten().or_else(|| crate::sys::tasks::app_id(t.hwnd));
                let key = super::pins::key_of(t.exe.as_deref(), id.as_deref(), &own);
                let name = key.as_deref().map(|k| super::pins::name(k, &a.index)).unwrap_or_default();
                (t.exe.clone(), id, name)
            })
            .collect();
        match what_opens(&item.app_id, &item.app, &windows, &a.index) {
            Opens::Window(i) => Some(Ok(a.taskbar.tasks[i].hwnd)),
            Opens::Entry(i) => Some(Err(Some(a.index[i].clone()))),
            Opens::Id(_) => Some(Err(None)),
            Opens::Nothing => None,
        }
    })
    .flatten();
    let ok = match found {
        None => false,
        Some(Ok(h)) => {
            // Of several, the one used last.
            crate::sys::tasks::activate(super::taskbar::latest_of(h));
            true
        }
        Some(Err(Some(entry))) => {
            super::opening::entry(entry);
            true
        }
        Some(Err(None)) => {
            super::opening::target(crate::sys::apps::classify(&item.app_id));
            true
        }
    };
    if ok {
        done(item);
    } else {
        super::island::hint(icon::WARN, "This notification does not say which app it is from");
    }
    ok
}

/// What a notification was about has opened: the panel closes and the notification goes.
fn done(item: &Item) {
    close(false);
    if item.id != 0 {
        dismiss(Some(item.id));
    }
}

/// Windows' Snipping Tool: its notifications are about the screenshot just taken.
const SNIPPING_TOOL: &str = "Microsoft.ScreenSketch_";

/// A right click on a notification. A screenshot's opens the picture in Snipping Tool's editor (Snipping Tool alone when
/// the picture was not saved); others do nothing: returns false.
pub fn edit(item: &Item) -> bool {
    if !item.app_id.starts_with(SNIPPING_TOOL) {
        return false;
    }
    let Some(file) = screenshot_of(item.when) else { return open(item) };
    match crate::sys::apps::open_uri(&editor_address(&file.to_string_lossy())) {
        Ok(()) => {
            done(item);
            true
        }
        Err(e) => {
            crate::log!("notifications: {e}");
            open(item)
        }
    }
}

/// What opens a saved picture in Snipping Tool's editor: the address its own notifications carry, which Windows does not
/// hand on with them. (Opening the file with the app shows an empty window.) Pure.
fn editor_address(file: &str) -> String {
    let path: String = file.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("ms-screensketch:edit?&filePath={path}&isTemporary=false&saved=true&source=Toast")
}

/// The saved screenshots, and when each was taken.
fn screenshots() -> Vec<(std::path::PathBuf, i64)> {
    let dir = crate::sys::apps::known_folder(&windows::Win32::UI::Shell::FOLDERID_Screenshots);
    dir.and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| ["png", "jpg", "jpeg"].iter().any(|k| x.eq_ignore_ascii_case(k))))
        .filter_map(|e| Some((e.path(), ticks(e.metadata().ok()?.created().ok()?))))
        .collect()
}

/// When the latest one was taken (read by the self-test).
pub fn latest_screenshot() -> Option<i64> {
    screenshots().iter().map(|f| f.1).max()
}

/// The saved screenshot a notification that arrived at `when` is about.
fn screenshot_of(when: i64) -> Option<std::path::PathBuf> {
    let files = screenshots();
    nearest(&files.iter().map(|f| f.1).collect::<Vec<_>>(), when).map(|i| files[i].0.clone())
}

/// A time as Windows' 100-ns ticks since 1601.
fn ticks(t: std::time::SystemTime) -> i64 {
    const TO_1970: i64 = 116_444_736_000_000_000;
    t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| TO_1970 + (d.as_nanos() / 100) as i64)
}

/// Which of the files made at these times a notification that arrived at `when` is about: the closest, at most ten seconds
/// apart (None: none of them is). Pure.
fn nearest(made: &[i64], when: i64) -> Option<usize> {
    const APART: u64 = 10 * 10_000_000;
    made.iter().map(|m| m.abs_diff(when)).enumerate().filter(|(_, d)| *d <= APART).min_by_key(|(_, d)| *d).map(|(i, _)| i)
}

/// Clears them all (the command line).
pub fn clear_all() {
    dismiss(None);
}

/// Dismisses one notification (`Some(id)`) or all: gone from the panel at once, and removed from Windows' list where it
/// allows that.
fn dismiss(one: Option<u32>) {
    let ids: Vec<u32> = with_app(|a| {
        let n = &mut a.notif;
        let ids: Vec<u32> = match one {
            Some(id) => vec![id],
            None => n.items.iter().map(|i| i.id).collect(),
        };
        n.dismissed.extend(ids.iter().copied());
        n.items.retain(|i| !ids.contains(&i.id));
        a.taskbar.toast_count = n.items.len();
        gdi::invalidate(n.panel);
        gdi::invalidate(a.topbar.hwnd);
        super::taskbar::refresh_badges(a);
        ids
    })
    .unwrap_or_default();
    if SAMPLES.load(std::sync::atomic::Ordering::SeqCst) {
        return; // sample notifications: Windows' real list is never touched
    }
    super::spawn("hull-notify-clear", move || {
        let r = notify::clear_all(&ids);
        post_mail(Mail::Log(format!("notifications: removed {:?} of {} from Windows' list", r.map_err(|e| e.message()), ids.len())));
    });
}

unsafe extern "system" fn panel_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_NCHITTEST => draw::panel_hit(hwnd, lparam, M),
        WM_MOUSEMOVE => {
            let (x, y) = util::lparam_point(lparam);
            // Held: the list follows the pointer (the thumb, the other way round).
            let dragged = with_app(|a| {
                let n = &mut a.notif;
                let (y0, s0, thumb, moved) = n.drag?;
                let d = (y - y0) as f32 / n.surf.scale;
                if !moved && d.abs() < 5.0 {
                    return Some(false);
                }
                let (list, view) = n.list;
                n.scroll = if thumb { s0 + d * list / view.max(1.0) } else { s0 - d };
                n.drag = Some((y0, s0, thumb, true));
                Some(true)
            })
            .flatten();
            if dragged.is_some() {
                if dragged == Some(true) {
                    gdi::invalidate(hwnd);
                }
                return LRESULT(0);
            }
            let changed = with_app(|a| {
                let (dx, dy) = a.notif.surf.dip(x, y);
                let h = a.notif.clear.contains(dx, dy);
                let card = a.notif.cards.iter().find(|(r, _, _)| r.contains(dx, dy)).map(|(_, _, id)| *id);
                let d = a.notif.dnd.contains(dx, dy);
                let c = h != a.notif.clear_hover || d != a.notif.dnd_hover || card != a.notif.hover_card;
                a.notif.dnd_hover = d;
                a.notif.clear_hover = h;
                a.notif.hover_card = card;
                c
            });
            if changed == Some(true) {
                gdi::invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = util::lparam_point(lparam);
            with_app(|a| {
                let n = &mut a.notif;
                let (dx, dy) = n.surf.dip(x, y);
                let on_bar = n.bar.w > 0.0 && n.bar.x - 4.0 <= dx && dy >= n.bar.y && dy <= n.bar.bottom();
                n.drag = Some((y, n.scroll, on_bar, on_bar));
            });
            unsafe {
                windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
            }
            gdi::invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            unsafe {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
            }
            // A press that scrolled the list is not a click.
            let scrolled = with_app(|a| a.notif.drag.take().is_some_and(|d| d.3)).unwrap_or(false);
            gdi::invalidate(hwnd);
            if scrolled {
                return LRESULT(0);
            }
            let (on_clear, card_x, card) = with_app(|a| {
                let (dx, dy) = a.notif.surf.dip(x, y);
                let x = a.notif.cards.iter().find(|(_, x, _)| x.contains(dx, dy)).map(|(_, _, id)| *id);
                let card = a.notif.cards.iter().find(|(r, _, _)| r.contains(dx, dy)).and_then(|(_, _, id)| a.notif.items.iter().find(|i| i.id == *id).cloned());
                (a.notif.clear.contains(dx, dy), x, card)
            })
            .unwrap_or((false, None, None));
            let on_dnd = with_app(|a| {
                let (dx, dy) = a.notif.surf.dip(x, y);
                a.notif.dnd.contains(dx, dy)
            });
            if on_dnd == Some(true) {
                super::quick::run("dnd");
                gdi::invalidate(hwnd);
                return LRESULT(0);
            }
            if on_clear {
                dismiss(None);
            } else if let Some(id) = card_x {
                dismiss(Some(id));
            } else if let Some(it) = card {
                open(&it);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            let card = with_app(|a| {
                let (dx, dy) = a.notif.surf.dip(x, y);
                let id = a.notif.cards.iter().find(|(r, _, _)| r.contains(dx, dy)).map(|c| c.2)?;
                a.notif.items.iter().find(|i| i.id == id).cloned()
            })
            .flatten();
            if let Some(it) = card {
                edit(&it);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = util::hiword(wparam.0) as i16 as f32;
            with_app(|a| {
                a.notif.scroll -= delta / 120.0 * 72.0;
                SCROLLED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            });
            gdi::invalidate(hwnd);
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if util::loword(wparam.0) as u32 == WA_INACTIVE {
                close(true);
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 == 0x1B => {
            close(false);
            LRESULT(0)
        }
        WM_KEYDOWN if matches!(wparam.0, 0x21..=0x24 | 0x26 | 0x28) => {
            // Page up / down, End, Home, arrows.
            with_app(|a| {
                let n = &mut a.notif;
                let page = (n.list.1 - 40.0).max(40.0);
                n.scroll = match wparam.0 {
                    0x21 => n.scroll - page,
                    0x22 => n.scroll + page,
                    0x23 => f32::MAX / 4.0,
                    0x24 => 0.0,
                    0x26 => n.scroll - (CARD + GAP),
                    _ => n.scroll + (CARD + GAP),
                };
            });
            gdi::invalidate(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            super::request_quit();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::apps::{Entry, Target};

    #[test]
    fn the_list_is_read_less_often_when_windows_tells() {
        let s = |a, off, heard| pause(a, off, heard).as_secs();
        assert!(s(Access::Allowed, false, false) < s(Access::Allowed, false, true));
        assert!(s(Access::Allowed, true, false) > 60 && s(Access::Denied, true, false) > 60, "nobody is looking");
        for a in [Access::Denied, Access::Unspecified, Access::Unavailable] {
            assert!(s(a, false, true) <= 60, "access given later is noticed");
        }
    }

    fn entry(name: &str, target: Target) -> Entry {
        Entry { name: name.into(), target, is_app: true, link: None }
    }

    #[test]
    fn a_screenshot_is_found_by_when_it_was_taken() {
        const S: i64 = 10_000_000;
        assert_eq!(nearest(&[100 * S, 160 * S, 163 * S], 164 * S), Some(2), "the closest");
        assert_eq!(nearest(&[100 * S, 160 * S], 101 * S), Some(0), "an older notification: its own");
        assert_eq!(nearest(&[100 * S], 130 * S), None, "not saved");
        assert_eq!(nearest(&[], 0), None);
        assert_eq!(editor_address(r"C:\Bilder\Bild ü&1.png"), "ms-screensketch:edit?&filePath=C%3A%5CBilder%5CBild%20%C3%BC%261.png&isTemporary=false&saved=true&source=Toast");
        let day = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1);
        assert_eq!(ticks(day), 116_444_736_010_000_000);
    }

    #[test]
    fn a_click_finds_the_window_then_the_app() {
        let wins = vec![
            (Some(r"C:\Apps\Discord\Discord.exe".to_string()), Some("com.squirrel.Discord.Discord".to_string()), "Discord".to_string()),
            (Some(r"C:\Windows\notepad.exe".to_string()), None, "Notepad".to_string()),
        ];
        let index = vec![entry("Mail", Target::Packaged("microsoft.windowscommunicationsapps_8wekyb3d8bbwe!microsoft.windowslive.mail".into())), entry("Slack", Target::Shell("com.squirrel.slack.slack".into()))];
        assert_eq!(what_opens("com.squirrel.Discord.Discord", "Discord", &wins, &index), Opens::Window(0), "a window of it");
        assert_eq!(what_opens("", "Notepad", &wins, &index), Opens::Window(1), "by name");
        assert_eq!(what_opens("com.squirrel.slack.slack", "Slack", &wins, &index), Opens::Entry(1), "not running: started");
        assert_eq!(what_opens("", "Mail", &wins, &index), Opens::Entry(0));
        assert_eq!(what_opens("Some.Other.App", "Other", &wins, &index), Opens::Id("Some.Other.App".into()), "through the shell");
        assert_eq!(what_opens("", "", &wins, &index), Opens::Nothing, "no app: nothing");
        assert_eq!(what_opens("", "Unknown", &wins, &index), Opens::Nothing);
    }
}
