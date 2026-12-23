//! Clipboard history (Win+V): what was copied, texts and pictures, in two panes: the list on the left (pinned ones first,
//! then newest first), and all of the chosen one on the right. Type to search. Click an entry, or Enter, and it is pasted
//! into the window you were typing in, with its formatting; Shift pastes the text alone, Ctrl+C only copies it. Arrows
//! choose (with Ctrl they scroll the right pane), Ctrl+P pins, Delete removes after asking, Esc closes.
//!
//! What a text is (a colour, a link, code) and what of it shows is worked out in `look`; the entries and their files are
//! `sys::clip_store`. The list is the UI thread's; pictures are read and prepared on a thread of their own.

pub mod look;

use std::sync::Arc;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::anim::{self, Curve, Tween};
use super::draw::{self, Block, Canvas, Color, R, Surface, Text, hex, icon, theme};
use super::{App, config, gdi, with_app};
use crate::sys::clip;
use crate::sys::clip_store::{self as store, Body, Entry, Rich};
use crate::sys::image::{self, Image};
use crate::util;
use look::Kind;

/// As big as it gets; smaller on a small screen.
const W: f32 = 820.0;
const H: f32 = 580.0;
/// The left pane, as a part of the width.
const LIST: f32 = 0.39;
const HEAD: f32 = 52.0;
const FOOT: f32 = 38.0;
const ROW: f32 = 40.0;
/// A heading in the list.
const TITLE: f32 = 26.0;
const PAD: f32 = 8.0;
/// Below the right pane: what the entry is.
const ABOUT: f32 = 40.0;
const M: f32 = 28.0;
const TIMER_PASTE: usize = 1;
const TIMER_CARET: usize = 2;
/// Big pictures kept ready while the panel is open.
const PICTURES: usize = 6;

/// A small button's colours: its icon, the same under the pointer, and what is behind it then.
struct Ink {
    rest: Color,
    hot: Color,
    under: Color,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Row(u64),
    Pin(u64),
    Delete(u64),
    Clear,
    Link,
    Yes,
    No,
    /// Around the question.
    Veil,
    /// The panel where nothing can be clicked.
    Panel,
}

/// What is asked before it is done.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Ask {
    Delete(u64),
    Clear,
}

/// The right pane's text, laid out.
struct Shown {
    id: u64,
    query: String,
    blocks: Vec<Block>,
    h: f32,
}

pub struct Clip {
    pub hwnd: HWND,
    pub open: bool,
    surf: Surface,
    t: Tween,
    /// Newest first.
    items: Vec<Entry>,
    /// What was saved is here: from now on the files follow the list.
    loaded: bool,
    query: String,
    /// What shows, as places in `items`: the pinned ones first, `pins` of them.
    view: Vec<usize>,
    pins: usize,
    sel: Option<u64>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    hits: Vec<(R, Hit)>,
    ask: Option<Ask>,
    /// How far the list and the right pane are scrolled, in DIPs.
    scroll: Tween,
    text_scroll: Tween,
    caret: bool,
    /// Where the pointer was: a window that opens under it is told of a move that was none.
    pointer: (i32, i32),
    size: (f32, f32),
    origin: (i32, i32),
    /// The window to paste into: the one in front when Win+V was pressed.
    target: HWND,
    shown: Option<Shown>,
    pictures: Vec<(u64, Arc<Image>)>,
    /// The picture being read.
    reading: Option<u64>,
}

impl Clip {
    pub fn create() -> Clip {
        let class = gdi::register_class("HullClipboard", Some(proc_));
        let hwnd = draw::layered_popup(class, WS_EX_TOPMOST | WS_EX_TOOLWINDOW);
        Clip {
            hwnd,
            open: false,
            surf: Surface::new(hwnd),
            t: Tween::new(0.0),
            items: Vec::new(),
            loaded: false,
            query: String::new(),
            view: Vec::new(),
            pins: 0,
            sel: None,
            hover: None,
            pressed: None,
            hits: Vec::new(),
            ask: None,
            scroll: Tween::new(0.0),
            text_scroll: Tween::new(0.0),
            caret: true,
            pointer: (0, 0),
            size: (W, H),
            origin: (0, 0),
            target: HWND::default(),
            shown: None,
            pictures: Vec::new(),
            reading: None,
        }
    }

    /// The entry the right pane shows and the keys are for.
    fn chosen(&self) -> Option<&Entry> {
        let id = self.sel.filter(|_| config::get().clipboard_history)?;
        self.items.iter().find(|e| e.id == id)
    }

    /// The room the list and the right pane's text have.
    fn list_h(&self) -> f32 {
        self.size.1 - HEAD - FOOT
    }
    fn text_h(&self) -> f32 {
        self.list_h() - ABOUT
    }
    /// How far the list and the text can be scrolled.
    fn list_most(&self) -> f32 {
        (rows_height(self.view.len(), self.pins) - self.list_h()).max(0.0)
    }
    fn text_most(&self) -> f32 {
        self.shown.as_ref().map_or(0.0, |s| (s.h + PAD * 4.0 - self.text_h()).max(0.0))
    }

    /// Looks again for what shows: the entries or the search changed. What was chosen stays, if it still shows.
    fn refresh(&mut self) {
        (self.view, self.pins) = view(&self.items, &self.query);
        if self.sel.is_none_or(|s| !self.view.iter().any(|i| self.items[*i].id == s)) {
            self.sel = self.view.first().map(|i| self.items[*i].id);
            self.text_scroll.set(0.0);
        }
        let most = self.list_most();
        if self.scroll.target() > most {
            self.scroll.set(most);
        }
    }

    fn choose(&mut self, id: u64) {
        if self.sel != Some(id) {
            self.sel = Some(id);
            self.text_scroll.set(0.0);
            gdi::invalidate(self.hwnd);
        }
    }

    /// Scrolls the list to where the chosen entry shows.
    fn follow(&mut self) {
        let Some(k) = self.sel.and_then(|s| self.view.iter().position(|i| self.items[*i].id == s)) else { return };
        let (y, room) = (row_y(k, self.pins), self.list_h());
        // With its heading, when it is the first one under it.
        let top = if k == 0 { 0.0 } else if k == self.pins { y - TITLE - PAD } else { y - PAD };
        if top < self.scroll.target() {
            self.scroll.set(top.max(0.0));
        } else if y + ROW + PAD > self.scroll.target() + room {
            self.scroll.set(y + ROW + PAD - room);
        }
    }

    /// The entries over the limits go, with their files.
    fn tidy(&mut self) {
        let c = config::get();
        if self.loaded {
            store::forget(store::trim(&mut self.items, c.clipboard_items as usize, c.clipboard_days, store::now()));
        }
    }

    /// Writes the entry at the front, once what was saved is here.
    fn keep_front(&self) {
        if let Some(e) = self.items.first().filter(|_| self.loaded) {
            store::keep(e);
        }
    }

    /// An entry was used: it is the newest again (a pinned one stays where it shows).
    fn touch(&mut self, id: u64) {
        let Some(i) = self.items.iter().position(|e| e.id == id) else { return };
        let mut e = self.items.remove(i);
        e.at = store::now();
        self.items.insert(0, e);
        self.keep_front();
        self.refresh();
    }
}

/// What shows for a search, as places in `items`: the pinned entries, by when they were first copied (they hold still), then
/// the others, newest first; and how many are pinned. Pure.
fn view(items: &[Entry], query: &str) -> (Vec<usize>, usize) {
    let q = look::lower(query.trim());
    let (mut all, rest): (Vec<usize>, Vec<usize>) = (0..items.len()).filter(|i| look::matches(&items[*i], &q)).partition(|i| items[*i].pinned);
    all.sort_by_key(|i| std::cmp::Reverse(items[*i].id));
    let pins = all.len();
    all.extend(rest);
    (all, pins)
}

/// Where row `k` of the list begins. With pinned entries both parts have a heading. Pure.
fn row_y(k: usize, pins: usize) -> f32 {
    PAD + k as f32 * ROW + if pins == 0 { 0.0 } else if k < pins { TITLE } else { TITLE * 2.0 + PAD }
}

fn rows_height(n: usize, pins: usize) -> f32 {
    if n == 0 { 0.0 } else { row_y(n - 1, pins) + ROW + PAD }
}

// --------------------------------------------------------------------------------------------------------------- entries

/// Hull starts: what was saved is loaded (`on_disk`; not for a self-test or pictures of Hull), and copies are heard.
pub fn start(on_disk: bool) {
    let saved = |id: u64| {
        with_app(|a| {
            // It is in its file now: not in memory as well.
            if let Some(e) = a.clip.items.iter_mut().find(|e| e.id == id) {
                e.body.filed();
            }
        });
    };
    store::start(
        on_disk,
        store::Told { copied: Box::new(|b| super::ui_call(move || add(b))), loaded: Box::new(|v| super::ui_call(move || loaded(v))), saved: Box::new(move |id| super::ui_call(move || saved(id))) },
    );
}

fn loaded(saved: Vec<Entry>) {
    with_app(|a| {
        let c = &mut a.clip;
        // What was copied while it was on its way comes after it.
        let fresh = std::mem::replace(&mut c.items, saved);
        c.loaded = true;
        for e in fresh.into_iter().rev() {
            store::remember(&mut c.items, e);
            c.keep_front();
        }
        c.tidy();
        c.refresh();
        redraw(a);
    });
}

/// The clipboard changed: what is on it is read (when history is on, and it was not Hull that put an entry there).
pub fn on_update() {
    let mine = with_app(|a| a.clip.hwnd).is_some_and(clip::is_from);
    if config::get().clipboard_history && !mine {
        store::changed();
    }
}

fn add(b: Body) {
    if !config::get().clipboard_history {
        return;
    }
    with_app(|a| {
        let c = &mut a.clip;
        store::remember(&mut c.items, store::entry(b));
        c.keep_front();
        c.tidy();
        c.refresh();
        redraw(a);
    });
}

fn redraw(a: &App) {
    if a.clip.open {
        gdi::invalidate(a.clip.hwnd);
    }
}

/// What a search finds, for the search palette: pinned first, then newest first.
pub fn find(query: &str) -> Vec<Entry> {
    if !config::get().clipboard_history {
        return Vec::new();
    }
    with_app(|a| {
        let c = &mut a.clip;
        c.tidy();
        c.refresh();
        view(&c.items, query).0.into_iter().map(|i| c.items[i].clone()).collect()
    })
    .unwrap_or_default()
}

/// How many entries are kept, and how many of them are pinned.
pub fn counts(a: &App) -> (usize, usize) {
    (a.clip.items.len(), a.clip.items.iter().filter(|e| e.pinned).count())
}

/// Deletes every entry, pinned ones too (Settings, after asking).
pub fn delete_all() {
    with_app(|a| {
        store::forget(a.clip.items.drain(..).map(|e| e.id).collect());
        a.clip.refresh();
        redraw(a);
    });
}

fn delete(id: u64) {
    with_app(|a| {
        let c = &mut a.clip;
        // The one below takes its place, or the last one.
        let k = c.view.iter().position(|i| c.items[*i].id == id).unwrap_or(0);
        c.items.retain(|e| e.id != id);
        store::forget(vec![id]);
        c.refresh();
        if let Some(i) = c.view.get(k.min(c.view.len().saturating_sub(1))) {
            c.sel = Some(c.items[*i].id);
        }
        c.text_scroll.set(0.0);
        c.follow();
        redraw(a);
    });
}

fn clear() {
    with_app(|a| {
        let c = &mut a.clip;
        store::forget(c.items.iter().filter(|e| !e.pinned).map(|e| e.id).collect());
        c.items.retain(|e| e.pinned);
        c.refresh();
        c.follow();
        redraw(a);
    });
}

fn toggle_pin(id: u64) {
    with_app(|a| {
        let c = &mut a.clip;
        let Some(e) = c.items.iter_mut().find(|e| e.id == id) else { return };
        e.pinned = !e.pinned;
        if c.loaded {
            store::keep(e);
        }
        c.refresh();
        c.follow();
        redraw(a);
    });
}

// ------------------------------------------------------------------------------------------------------- copy and paste

/// Puts an entry on the clipboard, then runs `then`. `plain`: the text alone. A picture takes a moment, on another thread.
fn put(e: &Entry, plain: bool, then: impl FnOnce() + Send + 'static) {
    let Some(hwnd) = with_app(|a| {
        a.clip.touch(e.id);
        a.clip.hwnd
    }) else {
        return;
    };
    let done = move |ok: bool| {
        if ok {
            then();
        } else {
            crate::log!("clipboard: could not put the entry on the clipboard");
            super::island::hint(icon::WARN, "The clipboard is busy. Try again");
        }
    };
    match &e.body {
        Body::Text { text, .. } if plain => done(clip::write(hwnd, text)),
        Body::Text { text, rich: Rich::None } => done(clip::write(hwnd, text)),
        Body::Text { text, rich: Rich::Here(f) } => done(clip::write_rich(hwnd, text, f.html.as_deref(), f.rtf.as_deref())),
        Body::Text { text, rich: Rich::Filed } => {
            let (e, text, h) = (e.clone(), text.clone(), hwnd.0 as isize);
            super::spawn("hull-clip-rich", move || {
                let f = store::rich_of(&e).unwrap_or_default();
                super::ui_call(move || done(clip::write_rich(HWND(h as *mut _), &text, f.html.as_deref(), f.rtf.as_deref())));
            });
        }
        Body::Picture { .. } => {
            let (e, h) = (e.clone(), hwnd.0 as isize);
            super::spawn("hull-clip-picture", move || {
                let made = store::png_of(&e).and_then(|png| image::decode(&png, 16_384).map(|i| (clip::dib_of(&i), png)));
                super::ui_call(move || match made {
                    Some((dib, png)) => done(clip::write_picture(HWND(h as *mut _), &png, &dib)),
                    None => super::island::hint(icon::WARN, "This picture could not be read"),
                });
            });
        }
    }
}

/// Puts an entry on the clipboard and pastes it into a window. `plain`: without its formatting.
pub fn paste_into(target: HWND, e: &Entry, plain: bool) {
    let to = target.0 as isize;
    put(e, plain, move || {
        let target = HWND(to as *mut _);
        let Some(hwnd) = with_app(|a| a.clip.hwnd).filter(|_| !target.is_invalid()) else { return };
        crate::sys::tasks::activate(target);
        // A moment for the window to take the keyboard back.
        unsafe {
            let _ = SetTimer(Some(hwnd), TIMER_PASTE, 70, None);
        }
    });
}

/// Puts an entry on the clipboard and leaves it there.
pub fn copy(e: &Entry) {
    let say = if e.body.text().is_some() { "Copied" } else { "Picture copied" };
    put(e, false, move || super::island::hint(icon::CLIPBOARD, say));
}

fn send_ctrl_v() {
    let key = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: 0 } },
    };
    let mut inputs = Vec::new();
    // Shift may still be down from Shift+Enter, and Ctrl+Shift+V is something else.
    for shift in [0xA0, 0xA1] {
        if unsafe { GetAsyncKeyState(shift as i32) } < 0 {
            inputs.push(key(shift, true));
        }
    }
    inputs.extend([key(0x11, false), key(0x56, false), key(0x56, true), key(0x11, true)]);
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Pastes the chosen entry into the window the panel was opened over.
fn paste_chosen(plain: bool) {
    let Some((target, e)) = with_app(|a| a.clip.chosen().cloned().map(|e| (a.clip.target, e))).flatten() else { return };
    close();
    paste_into(target, &e, plain);
}

fn copy_chosen() {
    let Some(e) = with_app(|a| a.clip.chosen().cloned()).flatten() else { return };
    close();
    copy(&e);
}

fn open_link() {
    let Some(url) = with_app(|a| a.clip.chosen().and_then(|e| look::link(e.body.text()?).map(str::to_string))).flatten() else { return };
    close();
    super::opening::uri(url);
}

// ------------------------------------------------------------------------------------------------------ open and close

pub fn toggle() {
    if with_app(|a| a.clip.open).unwrap_or(false) {
        close();
    } else {
        open();
    }
}

pub fn open() {
    let target = unsafe { GetForegroundWindow() };
    let Some(hwnd) = with_app(|a| a.clip.hwnd) else { return };
    super::close_popups_except(hwnd);
    with_app(|a| {
        let c = &mut a.clip;
        c.open = true;
        c.target = target;
        c.query.clear();
        (c.hover, c.pressed, c.ask, c.caret) = (None, None, None, true);
        c.pointer = pointer();
        // In the middle, as the search palette: beside the text cursor it would cover what is typed.
        let s = super::screens::panel_screen();
        let (sw, sh) = ((s.right - s.left) as f32 / c.surf.scale, (s.bottom - s.top) as f32 / c.surf.scale);
        c.size = (W.min(sw - 40.0), H.min(sh - 40.0));
        let top = (sh * 0.18).min((sh - c.size.1) / 2.0);
        c.origin = ((s.left + s.right - c.surf.px(c.size.0 + M * 2.0)) / 2, s.top + c.surf.px(top - M));
        c.tidy();
        // What was copied last, wherever it is in the list: Win+V, Enter pastes it.
        c.sel = c.items.first().map(|e| e.id);
        c.scroll.set(0.0);
        c.text_scroll.set(0.0);
        c.refresh();
        c.follow();
        c.t.set(0.0);
        c.t.to(1.0, if anim::reduced() { 120 } else { 170 }, Curve::Out);
        render(a);
    });
    draw::show(hwnd, true, true);
    crate::sys::tasks::activate(hwnd);
    unsafe {
        let _ = SetTimer(Some(hwnd), TIMER_CARET, 530, None);
    }
}

/// Draws it once, unseen (see `warm`).
pub fn warm(a: &mut App) {
    if a.clip.open || !a.clip.t.done() {
        return;
    }
    a.clip.open = true;
    a.clip.t.set(1.0);
    render(a);
    a.clip.open = false;
    a.clip.t.set(0.0);
    render(a);
}

pub fn close() {
    with_app(|a| {
        if a.clip.open {
            a.clip.open = false;
            a.clip.t.to(0.0, 110, Curve::Out);
            unsafe {
                let _ = KillTimer(Some(a.clip.hwnd), TIMER_CARET);
            }
            gdi::invalidate(a.clip.hwnd);
        }
    });
}

// ----------------------------------------------------------------------------------------------------------- right pane

/// Reads the chosen picture in the size it shows, one at a time: going fast through many reads only some.
fn read_picture(c: &mut Clip) {
    let Some(e) = c.chosen().filter(|e| matches!(e.body, Body::Picture { .. })).cloned() else { return };
    if c.reading.is_some() || c.pictures.iter().any(|p| p.0 == e.id) {
        return;
    }
    let most = c.surf.px(c.size.0 * (1.0 - LIST)).max(c.surf.px(c.text_h())) as u32;
    c.reading = Some(e.id);
    super::spawn("hull-clip-preview", move || {
        let big = store::png_of(&e).and_then(|b| image::decode(&b, most));
        super::ui_call(move || {
            with_app(|a| got_picture(&mut a.clip, e, big));
        });
    });
}

fn got_picture(c: &mut Clip, e: Entry, big: Option<Arc<Image>>) {
    c.reading = None;
    let Body::Picture { thumb, .. } = e.body else { return };
    if !c.open {
        return;
    }
    // One that cannot be read stays the small one.
    c.pictures.push((e.id, big.unwrap_or(thumb)));
    if c.pictures.len() > PICTURES {
        let (_, old) = c.pictures.remove(0);
        c.surf.forget_image(&old);
    }
    gdi::invalidate(c.hwnd);
}

/// Lays the chosen text out for the right pane, `w` wide, once for each entry and search.
fn lay_out(c: &mut Clip, w: f32) {
    let Some((id, text, kind)) = c.chosen().and_then(|e| Some((e.id, e.body.text()?.clone(), look::kind(&e.body)))) else {
        c.shown = None;
        return;
    };
    if c.shown.as_ref().is_some_and(|s| s.id == id && s.query == c.query) {
        return;
    }
    let q = look::lower(c.query.trim());
    let t = if kind == Kind::Code { Text::new(12.5, theme::text()).mono() } else { Text::new(13.5, theme::text()) };
    let blocks: Vec<Block> = look::pieces(&text).into_iter().filter_map(|p| draw::block(p, &t, w, &look::found(p, &q))).collect();
    // The first place the search found, to go to.
    let (mut h, mut first) = (0.0, None);
    for b in &blocks {
        first = first.or(b.first_mark().map(|m| h + m));
        h += b.h;
    }
    c.shown = Some(Shown { id, query: c.query.clone(), blocks, h });
    let most = c.text_most();
    c.text_scroll.set(first.map_or(0.0, |f: f32| (f - 80.0).clamp(0.0, most)));
}

/// A picture of an entry for a list, in `b`: the picture itself, the colour, or a sign of what it is.
pub fn tile(c: &mut Canvas, b: R, e: &Entry) {
    let k = look::kind(&e.body);
    c.rrect(b.x, b.y, b.w, b.h, 7.0, if let Kind::Colour(v) = k { hex(v, 1.0) } else { theme::fill() });
    let sign = match k {
        Kind::Link => Some(icon::LINK),
        Kind::Code => Some(icon::CODE),
        Kind::Text => Some(icon::TEXT),
        Kind::Colour(_) | Kind::Picture => None,
    };
    if let Body::Picture { thumb, .. } = &e.body {
        c.image(thumb, b, 7.0, 1.0);
    } else if let Some(s) = sign {
        c.icon(s, b.cx(), b.cy(), 15.0, theme::text_2(), 1.7);
    }
    c.rrect_line(b.x, b.y, b.w, b.h, 7.0, theme::border(), 1.0);
}

/// A thin bar for something taller than its room, where in it one is.
fn scroll_bar(c: &mut Canvas, x: f32, y: f32, room: f32, all: f32, at: f32) {
    if all > room + 1.0 {
        let h = (room * room / all).max(24.0);
        c.rrect(x, y + 2.0 + (room - h) * (at / (all - room)).clamp(0.0, 1.0), 3.0, h - 4.0, 1.5, theme::fill_hover().alpha(2.0));
    }
}

fn button(c: &mut Canvas, label: &str, r: R, hot: bool, danger: bool) {
    let (ground, ink) = match (danger, hot) {
        (true, true) => (theme::DANGER, hex(0x1a0606, 1.0)),
        (true, false) => (theme::DANGER.alpha(0.18), if theme::light() { hex(0xb91c1c, 1.0) } else { theme::DANGER }),
        (false, true) => (theme::fill_hover().alpha(1.6), theme::text()),
        (false, false) => (theme::fill().alpha(1.4), theme::text_2()),
    };
    c.rrect(r.x, r.y, r.w, r.h, 9.0, ground);
    c.text(label, r.x, r.y, r.w, r.h, &Text::new(12.5, ink).w(500).center());
}

// -------------------------------------------------------------------------------------------------------------- drawing

fn render(a: &mut App) {
    let on = config::get().clipboard_history;
    let c = &mut a.clip;
    let t = c.t.value();
    if !c.open && c.t.done() {
        gdi::hide(c.hwnd);
        (c.shown, c.ask) = (None, None);
        c.pictures.clear();
        if c.surf.w > 0 {
            c.surf.rest();
        }
        return;
    }
    let (w, h) = c.size;
    let lw = (w * LIST).round();
    let list = R::new(M, M + HEAD, lw, c.list_h());
    let side = R::new(M + lw + 1.0, M + HEAD, w - lw - 1.0, c.text_h());
    if c.open {
        lay_out(c, side.w - 44.0);
        read_picture(c);
    }
    let reduced = anim::reduced();
    let (sc, tsc) = (c.scroll.value(), c.text_scroll.value());
    let moving = !c.scroll.done() || !c.text_scroll.done();
    let chosen = c.chosen().cloned();
    let (pins, sel, hover, pressed, ask, caret) = (c.pins, c.sel, c.hover, c.pressed, c.ask, c.caret);
    let Clip { surf, items, view, query, shown, pictures, .. } = &mut *c;
    let q = look::lower(query.trim());
    // What is drawn later is on top.
    let mut hits = vec![(R::new(M, M, w, h), Hit::Panel)];
    surf.draw(w + M * 2.0, h + M * 2.0, |cv| {
        let s = if reduced { 1.0 } else { 0.97 + 0.03 * t };
        cv.with_transform(s, M + w / 2.0, M, 0.0, 0.0, |cv| {
            cv.panel(M, M, w, h, 16.0);
            // The list, scrolled by pixels.
            cv.push_clip(list);
            for (k, i) in view.iter().enumerate().filter(|_| on) {
                let y = list.y + row_y(k, pins) - sc;
                if pins > 0 && (k == 0 || k == pins) {
                    cv.text(if k < pins { "Pinned" } else { "Recent" }, list.x + 18.0, y - TITLE, 120.0, TITLE, &Text::new(11.5, theme::muted()).w(600));
                }
                if y + ROW > list.y && y < list.bottom() {
                    let e = &items[*i];
                    let r = R::new(list.x + PAD, y, list.w - PAD * 2.0, ROW);
                    row(cv, r, e, &q, sel == Some(e.id), hover, pressed == Some(Hit::Row(e.id)), &mut hits);
                }
            }
            cv.pop_clip();
            scroll_bar(cv, list.right() - 5.0, list.y, list.h, rows_height(view.len(), pins), sc);
            head(cv, w, query, caret, items.iter().any(|e| !e.pinned), hover, &mut hits);
            cv.rect(M, M + HEAD, w, 1.0, theme::border());
            cv.rect(M + lw, M + HEAD, 1.0, list.h, theme::border());
            match &chosen {
                Some(e) => {
                    preview(cv, side, e, shown.as_ref(), pictures, tsc);
                    about(cv, R::new(side.x, side.bottom(), side.w, ABOUT), e, hover, &mut hits);
                }
                None => {
                    let (say, more) = if !on {
                        ("Clipboard history is off", "Turn it on in Settings, System.")
                    } else if items.is_empty() {
                        ("Nothing copied yet", "Copy some text or a picture and it shows here.")
                    } else {
                        ("Nothing found", "Try other words, or \"picture\" for pictures.")
                    };
                    cv.icon(icon::CLIPBOARD, side.cx(), side.cy() - 34.0, 28.0, theme::dim(), 1.4);
                    cv.text(say, side.x + 20.0, side.cy() - 6.0, side.w - 40.0, 22.0, &Text::new(14.0, theme::text_2()).w(500).center());
                    cv.text(more, side.x + 20.0, side.cy() + 16.0, side.w - 40.0, 20.0, &Text::new(12.5, theme::muted()).center());
                }
            }
            foot(cv, w, h, chosen.as_ref());
            if let Some(ask) = ask {
                question(cv, w, h, ask, items, hover, &mut hits);
            }
        });
    });
    hits.reverse();
    c.hits = hits;
    let dy = if reduced { 0 } else { c.surf.px(-6.0 * (1.0 - t)) };
    c.surf.present(c.origin.0, c.origin.1 + dy, t);
    if !c.t.done() || moving {
        anim::frame(c.hwnd);
    }
}

/// The search, and Clear.
fn head(cv: &mut Canvas, w: f32, query: &str, caret: bool, can_clear: bool, hover: Option<Hit>, hits: &mut Vec<(R, Hit)>) {
    let cy = M + HEAD / 2.0;
    cv.icon(icon::CLIPBOARD, M + 25.0, cy, 18.0, theme::accent(), 1.7);
    let t = Text::new(15.0, theme::text());
    let (tx, tw) = (M + 46.0, w - 150.0);
    if query.is_empty() {
        cv.text("Search what you copied", tx + 5.0, M, tw, HEAD, &t.color(theme::dim()));
    } else {
        cv.text(query, tx, M, tw, HEAD, &t);
    }
    if caret {
        let cx = if query.is_empty() { tx } else { tx + draw::measure(query, &t).min(tw) + 1.0 };
        cv.rrect(cx, cy - 10.0, 2.0, 20.0, 1.0, theme::accent());
    }
    if can_clear {
        let r = R::new(M + w - 74.0, cy - 14.0, 62.0, 28.0);
        let on = hover == Some(Hit::Clear);
        if on {
            cv.rrect(r.x, r.y, r.w, r.h, 9.0, theme::fill_hover());
        }
        cv.text("Clear", r.x, r.y, r.w, r.h, &Text::new(12.5, if on { theme::text() } else { theme::muted() }).center().w(500));
        hits.push((r, Hit::Clear));
    }
}

#[allow(clippy::too_many_arguments)]
fn row(cv: &mut Canvas, r: R, e: &Entry, q: &str, on: bool, hover: Option<Hit>, pressed: bool, hits: &mut Vec<(R, Hit)>) {
    cv.with_transform(if pressed { 0.985 } else { 1.0 }, r.cx(), r.cy(), 0.0, 0.0, |cv| {
        if on {
            cv.rrect(r.x, r.y, r.w, r.h, 10.0, theme::fill_sel());
        }
        let b = R::new(r.x + 8.0, r.cy() - 13.0, 26.0, 26.0);
        tile(cv, b, e);
        let x = b.right() + 10.0;
        let line = look::line(e, q);
        let marks = if e.body.text().is_some() { look::found(&line, q) } else { Vec::new() };
        cv.text_marked(&line, x, r.y, r.right() - x - if on { 70.0 } else { 10.0 }, r.h, &Text::new(13.0, if on { theme::text() } else { theme::text_2() }), &marks);
    });
    hits.push((r, Hit::Row(e.id)));
    if !on {
        return;
    }
    let mut small = |x: f32, hit: Hit, ic: &'static str, ink: Ink| {
        let b = R::new(x, r.cy() - 14.0, 28.0, 28.0);
        let hot = hover == Some(hit);
        if hot {
            cv.rrect(b.x, b.y, b.w, b.h, 8.0, ink.under);
        }
        cv.icon(ic, b.cx(), b.cy(), 15.0, if hot { ink.hot } else { ink.rest }, 1.7);
        hits.push((b, hit));
    };
    let (rest, hot) = if e.pinned { (theme::accent(), theme::accent()) } else { (theme::muted(), theme::text()) };
    small(r.right() - 64.0, Hit::Pin(e.id), if e.pinned && hover == Some(Hit::Pin(e.id)) { icon::UNPIN } else { icon::PIN }, Ink { rest, hot, under: theme::fill_hover() });
    small(r.right() - 34.0, Hit::Delete(e.id), icon::TRASH, Ink { rest: theme::muted(), hot: theme::DANGER, under: theme::DANGER.alpha(0.18) });
}

/// All of the chosen entry.
fn preview(cv: &mut Canvas, side: R, e: &Entry, shown: Option<&Shown>, pictures: &[(u64, Arc<Image>)], sc: f32) {
    cv.push_clip(R::new(side.x, side.y + 1.0, side.w, side.h - 1.0));
    match &e.body {
        Body::Picture { w, h, thumb, .. } => {
            let img = pictures.iter().find(|p| p.0 == e.id).map(|p| &p.1).unwrap_or(thumb);
            // As big as fits, but no bigger than it is.
            let room = side.inset(18.0);
            let k = (room.w / *w as f32).min(room.h / *h as f32).min(1.0 / cv.scale());
            let (pw, ph) = ((*w as f32 * k).max(1.0), (*h as f32 * k).max(1.0));
            let r = R::new(room.cx() - pw / 2.0, room.cy() - ph / 2.0, pw, ph);
            cv.rrect(r.x, r.y, r.w, r.h, 6.0, theme::fill());
            cv.image(img, r, 6.0, 1.0);
            cv.rrect_line(r.x, r.y, r.w, r.h, 6.0, theme::border(), 1.0);
        }
        Body::Text { .. } => {
            let mut y = side.y + PAD * 2.0 - sc;
            if let Kind::Colour(v) = look::kind(&e.body) {
                let r = R::new(side.x + 20.0, y + 4.0, side.w - 40.0, 180.0);
                cv.rrect(r.x, r.y, r.w, r.h, 12.0, hex(v, 1.0));
                cv.rrect_line(r.x, r.y, r.w, r.h, 12.0, theme::border(), 1.0);
                y = r.bottom() + 16.0;
            }
            if let Some(s) = shown.filter(|s| s.id == e.id) {
                for b in &s.blocks {
                    if y + b.h > side.y && y < side.bottom() {
                        cv.block(b, side.x + 20.0, y, theme::text());
                    }
                    y += b.h;
                }
                scroll_bar(cv, side.right() - 6.0, side.y, side.h, s.h + PAD * 4.0, sc);
            }
        }
    }
    cv.pop_clip();
}

/// Under the right pane: what the entry is, and for a link a way to open it.
fn about(cv: &mut Canvas, r: R, e: &Entry, hover: Option<Hit>, hits: &mut Vec<(R, Hit)>) {
    let k = look::kind(&e.body);
    cv.rect(r.x, r.y, r.w, 1.0, theme::border());
    let mut right = r.right() - 16.0;
    if k == Kind::Link {
        let b = R::new(r.right() - 92.0, r.cy() - 14.0, 80.0, 28.0);
        button(cv, "Open link", b, hover == Some(Hit::Link), false);
        hits.push((b, Hit::Link));
        right = b.x - 10.0;
    }
    cv.text(&look::about(e, k), r.x + 20.0, r.y, right - r.x - 20.0, r.h, &Text::new(12.0, theme::muted()).num());
}

/// The keys, for what is chosen.
fn foot(cv: &mut Canvas, w: f32, h: f32, e: Option<&Entry>) {
    let y = M + h - FOOT;
    cv.rect(M, y, w, 1.0, theme::border());
    let mut keys = Vec::new();
    if let Some(e) = e {
        keys.push(("↵", "Paste"));
        if e.body.is_rich() {
            keys.push(("Shift ↵", "Paste as plain text"));
        }
        keys.extend([("Ctrl C", "Copy"), ("Ctrl P", if e.pinned { "Unpin" } else { "Pin" }), ("Del", "Delete")]);
    }
    keys.push(("Esc", "Close"));
    let mut x = M + 16.0;
    for (k, label) in keys {
        x += cv.kbd(k, x, y + FOOT / 2.0) + 6.0;
        let t = Text::new(11.5, theme::faint());
        let tw = draw::measure(label, &t);
        cv.text(label, x, y, tw + 2.0, FOOT, &t);
        x += tw + 16.0;
    }
}

/// What is asked, and what it means. Pure.
fn words(ask: Ask, items: &[Entry]) -> (String, &'static str, &'static str) {
    let pins = items.iter().filter(|e| e.pinned).count();
    match ask {
        Ask::Delete(id) => {
            let pinned = items.iter().any(|e| e.id == id && e.pinned);
            (format!("Delete this {}entry?", if pinned { "pinned " } else { "" }), "It cannot be brought back.", "Delete")
        }
        Ask::Clear => {
            let n = items.len() - pins;
            let title = if n == 1 { "Delete 1 entry?".into() } else { format!("Delete {} entries?", look::thousands(n)) };
            (title, if pins > 0 { "Pinned ones stay. The rest cannot be brought back." } else { "They cannot be brought back." }, "Delete all")
        }
    }
}

/// Asks before anything is deleted, over the panel.
fn question(cv: &mut Canvas, w: f32, h: f32, ask: Ask, items: &[Entry], hover: Option<Hit>, hits: &mut Vec<(R, Hit)>) {
    let (title, say, yes) = words(ask, items);
    cv.rrect(M, M, w, h, 16.0, theme::solid().alpha(0.7));
    hits.push((R::new(M, M, w, h), Hit::Veil));
    let r = R::new(M + w / 2.0 - 170.0, M + h / 2.0 - 72.0, 340.0, 144.0);
    cv.panel(r.x, r.y, r.w, r.h, 14.0);
    cv.text(&title, r.x + 20.0, r.y + 18.0, r.w - 40.0, 24.0, &Text::new(15.0, theme::text()).w(600));
    cv.text(say, r.x + 20.0, r.y + 44.0, r.w - 40.0, 22.0, &Text::new(12.5, theme::muted()));
    let bw = (r.w - 48.0) / 2.0;
    let (no, go) = (R::new(r.x + 20.0, r.bottom() - 52.0, bw, 34.0), R::new(r.x + 28.0 + bw, r.bottom() - 52.0, bw, 34.0));
    button(cv, "Cancel", no, hover == Some(Hit::No), false);
    button(cv, yes, go, hover == Some(Hit::Yes), true);
    hits.push((no, Hit::No));
    hits.push((go, Hit::Yes));
}

// ---------------------------------------------------------------------------------------------------------------- input

fn pointer() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

fn hit_at(x: i32, y: i32) -> Option<Hit> {
    with_app(|a| {
        let c = &a.clip;
        let (dx, dy) = c.surf.dip(x, y);
        // A row half scrolled away ends where the list does.
        let in_list = dy > M + HEAD && dy < M + c.size.1 - FOOT;
        c.hits.iter().filter(|(_, h)| in_list || !matches!(h, Hit::Row(_) | Hit::Pin(_) | Hit::Delete(_))).find(|(r, _)| r.contains(dx, dy)).map(|(_, h)| *h)
    })
    .flatten()
}

/// The entry a place in the list is for.
fn entry_at(h: Option<Hit>) -> Option<u64> {
    if let Some(Hit::Row(id) | Hit::Pin(id) | Hit::Delete(id)) = h { Some(id) } else { None }
}

fn step(d: isize) {
    with_app(|a| {
        let c = &mut a.clip;
        if c.view.is_empty() {
            return;
        }
        let k = c.sel.and_then(|s| c.view.iter().position(|i| c.items[*i].id == s)).unwrap_or(0);
        let k = k.saturating_add_signed(d).min(c.view.len() - 1);
        c.choose(c.items[c.view[k]].id);
        c.follow();
        gdi::invalidate(c.hwnd);
    });
}

fn scroll_text(by: f32) {
    with_app(|a| {
        let c = &mut a.clip;
        let to = (c.text_scroll.target() + by).clamp(0.0, c.text_most());
        c.text_scroll.to(to, 180, Curve::Out);
        gdi::invalidate(c.hwnd);
    });
}

fn scroll_list(by: f32) {
    with_app(|a| {
        let c = &mut a.clip;
        let to = (c.scroll.target() + by).clamp(0.0, c.list_most());
        c.scroll.to(to, 180, Curve::Out);
        gdi::invalidate(c.hwnd);
    });
}

fn edit(f: impl FnOnce(&mut String)) {
    with_app(|a| {
        let c = &mut a.clip;
        f(&mut c.query);
        c.caret = true;
        c.refresh();
        // The first one found; with nothing typed, what was copied last.
        c.sel = if c.query.trim().is_empty() { c.items.first().map(|e| e.id) } else { c.view.first().map(|i| c.items[*i].id) };
        c.scroll.set(0.0);
        c.text_scroll.set(0.0);
        c.follow();
        gdi::invalidate(c.hwnd);
    });
}

fn set_ask(ask: Option<Ask>) {
    with_app(|a| {
        a.clip.ask = ask;
        a.clip.hover = None;
        gdi::invalidate(a.clip.hwnd);
    });
}

fn answer(yes: bool) {
    let ask = with_app(|a| a.clip.ask).flatten();
    set_ask(None);
    match ask.filter(|_| yes) {
        Some(Ask::Delete(id)) => delete(id),
        Some(Ask::Clear) => clear(),
        None => {}
    }
}

fn key(vk: usize) {
    let down = |k: i32| unsafe { GetKeyState(k) } < 0;
    let (ctrl, shift) = (down(0x11), down(0x10));
    let Some((asking, chosen)) = with_app(|a| (a.clip.ask.is_some(), a.clip.chosen().map(|e| e.id))) else { return };
    match vk {
        0x0D if asking => answer(true),
        0x1B if asking => answer(false),
        _ if asking => {}
        0x1B => close(),
        0x26 if ctrl => scroll_text(-60.0),
        0x28 if ctrl => scroll_text(60.0),
        0x26 => step(-1),
        0x28 => step(1),
        0x09 => step(if shift { -1 } else { 1 }),
        0x21 => step(-10),
        0x22 => step(10),
        0x0D => paste_chosen(shift),
        0x43 if ctrl => copy_chosen(),
        0x56 if ctrl => {
            let text = crate::sys::apps::clipboard_text().unwrap_or_default();
            let line: String = text.lines().next().unwrap_or("").chars().take(200).collect();
            edit(|q| q.push_str(&line));
        }
        0x50 if ctrl => {
            if let Some(id) = chosen {
                toggle_pin(id);
            }
        }
        0x2E => {
            if let Some(id) = chosen {
                set_ask(Some(Ask::Delete(id)));
            }
        }
        _ => {}
    }
}

fn typed(ch: u32) {
    if with_app(|a| a.clip.ask.is_some()).unwrap_or(true) {
        return;
    }
    match ch {
        0x08 => edit(|q| {
            q.pop();
        }),
        // Ctrl+Backspace: the last word.
        0x7F => edit(|q| {
            let t = q.trim_end().len();
            q.truncate(t);
            let cut = q.rfind(' ').map(|i| i + 1).unwrap_or(0);
            q.truncate(cut);
        }),
        c if c >= 0x20 => {
            if let Some(c) = char::from_u32(c) {
                edit(|q| q.push(c));
            }
        }
        _ => {}
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        super::WM_HULL_REDRAW => {
            gdi::redraw_taken(hwnd);
            with_app(render);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_PASTE => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_PASTE);
            }
            send_ctrl_v();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_CARET => {
            with_app(|a| a.clip.caret = !a.clip.caret);
            gdi::invalidate(hwnd);
            LRESULT(0)
        }
        WM_NCHITTEST => draw::panel_hit(hwnd, lparam, M),
        WM_MOUSEMOVE => {
            let (x, y) = util::lparam_point(lparam);
            let h = hit_at(x, y);
            let at = pointer();
            let changed = with_app(|a| {
                let c = &mut a.clip;
                // The right pane shows what the pointer is on.
                if std::mem::replace(&mut c.pointer, at) != at {
                    if let Some(id) = entry_at(h) {
                        c.choose(id);
                    }
                }
                std::mem::replace(&mut c.hover, h) != h
            });
            if changed == Some(true) {
                gdi::invalidate(hwnd);
                use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
            }
            LRESULT(0)
        }
        0x02A3 => {
            // WM_MOUSELEAVE
            with_app(|a| a.clip.hover = None);
            gdi::invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = util::lparam_point(lparam);
            let h = hit_at(x, y);
            with_app(|a| {
                if let Some(id) = entry_at(h) {
                    a.clip.choose(id);
                }
                a.clip.pressed = h;
            });
            gdi::invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = util::lparam_point(lparam);
            let pressed = with_app(|a| a.clip.pressed.take()).flatten();
            gdi::invalidate(hwnd);
            match hit_at(x, y).filter(|h| Some(*h) == pressed) {
                Some(Hit::Row(_)) => paste_chosen(unsafe { GetKeyState(0x10) } < 0),
                Some(Hit::Pin(id)) => toggle_pin(id),
                Some(Hit::Delete(id)) => set_ask(Some(Ask::Delete(id))),
                Some(Hit::Clear) => set_ask(Some(Ask::Clear)),
                Some(Hit::Link) => open_link(),
                Some(Hit::Yes) => answer(true),
                Some(Hit::No | Hit::Veil) => answer(false),
                Some(Hit::Panel) | None => {}
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // The pane the pointer is over (a touchpad sends smaller steps than a wheel's 120).
            let by = -(util::hiword(wparam.0) as i16 as f32) / 120.0;
            let right = with_app(|a| {
                let c = &a.clip;
                let x = util::lparam_point(lparam).0 - c.origin.0;
                c.ask.is_none().then(|| c.surf.dip(x, 0).0 > M + c.size.0 * LIST)
            });
            match right.flatten() {
                Some(true) => scroll_text(by * 60.0),
                Some(false) => scroll_list(by * ROW),
                None => {}
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            key(wparam.0);
            LRESULT(0)
        }
        WM_CHAR => {
            typed(wparam.0 as u32);
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if util::loword(wparam.0) as u32 == WA_INACTIVE {
                close();
            }
            LRESULT(0)
        }
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// --------------------------------------------------------------------------------------------------- pictures of Hull

/// Screenshot mode: sample entries (never the real clipboard's).
pub fn shot_items() {
    let text = |t: &str, rich: bool| Body::Text { text: t.into(), rich: Rich::new(rich.then(|| b"<b></b>".to_vec()), None) };
    let long: String = (1..=60).map(|i| format!("{i}. A longer sample, to show how a text wraps in the right pane and scrolls there when it does not fit.\n")).collect();
    let bodies = [
        text("#7c8cff", false),
        text("fn main() {\n    let name = \"Hull\";\n    for i in 0..3 {\n        println!(\"{i}: hello from {name}\");\n    }\n}\n", false),
        text("The pictures are ready. Could you look at the second one before Friday?", true),
        text("https://example.com/hull/releases", false),
        text("cargo build --release && ./target/release/hull.exe", false),
        text(&long, false),
        text("rgb(94, 234, 212)", false),
        text("42 Harbour Street, second floor", false),
        text("Studio is here: a sample entry for the picture.", true),
    ];
    let picture = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "\\docs\\screenshots\\themes.webp")).ok().and_then(store::picture);
    with_app(|a| {
        let items = &mut a.clip.items;
        items.clear();
        for b in bodies.into_iter().chain(picture) {
            store::remember(items, store::entry(b));
        }
        for e in items.iter_mut() {
            e.pinned = e.body.text().is_some_and(|t| t.starts_with("42 ") || t.starts_with("https"));
        }
        a.clip.refresh();
    });
}

/// `--shots <folder> use-clipboard`, with LOCALAPPDATA pointing at a folder for tests: entries are saved there.
pub fn trying_out() -> bool {
    std::env::args().any(|a| a == "use-clipboard") && std::env::var("LOCALAPPDATA").is_ok_and(|d| d.contains("hull-test"))
}

/// Run twice: the first Hull copies, pins and deletes; the second says whether it has what the first one left.
pub fn try_out() {
    if !trying_out() {
        return println!("clipboard not tried out: the entries are real ones");
    }
    let state = || {
        with_app(|a| {
            let l = &a.clip.items;
            let texts: Vec<String> = l.iter().filter_map(|e| e.body.text().map(|t| format!("{}{}{}", if e.pinned { "*" } else { "" }, if e.body.is_rich() { "+" } else { "" }, t))).collect();
            let pictures: Vec<_> = l.iter().filter(|e| e.body.text().is_none()).map(|e| (look::line(e, ""), store::png_of(e).is_some_and(|p| p.starts_with(b"\x89PNG")))).collect();
            (a.clip.loaded, texts, pictures)
        })
    };
    if counts_now() == 0 {
        for t in ["one", "two", "three", "two"] {
            add(Body::Text { text: t.into(), rich: Rich::new((t == "three").then(|| b"<b>three</b>".to_vec()), None) });
        }
        if let Some(b) = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "\\assets\\hull-256.png")).ok().and_then(store::picture) {
            add(b);
        }
        let id = |t: &str| with_app(|a| a.clip.items.iter().find(|e| e.body.text().is_some_and(|x| &**x == t)).map(|e| e.id)).flatten().unwrap_or(0);
        toggle_pin(id("three"));
        delete(id("one"));
    }
    println!("clipboard: {:?}", state());
}

fn counts_now() -> usize {
    with_app(|a| counts(a).0).unwrap_or(0)
}

pub fn shot_open() {
    shot_items();
    open();
}

/// Types a search into the open panel.
pub fn shot_search(q: &str) {
    edit(|x| *x = q.into());
}

/// Chooses the entry that begins with this ("": the picture), and asks whether to delete it.
pub fn shot_choose(starts: &str, ask: bool) {
    with_app(|a| {
        let c = &mut a.clip;
        let Some(id) = c.items.iter().find(|e| e.body.text().map_or(starts.is_empty(), |t| !starts.is_empty() && t.starts_with(starts))).map(|e| e.id) else { return };
        c.choose(id);
        c.follow();
        c.ask = ask.then_some(Ask::Delete(id));
        gdi::invalidate(c.hwnd);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use store::tests::text;

    #[test]
    fn pinned_first_and_they_hold_still() {
        let mut l = vec![text(5, 90, "new"), text(2, 80, "pinned one"), text(4, 70, "old"), text(3, 60, "pinned two")];
        (l[1].pinned, l[3].pinned) = (true, true);
        assert_eq!(view(&l, ""), (vec![3, 1, 0, 2], 2));
        // Pasted again: the newest, in the same place in the panel.
        let e = l.remove(1);
        l.insert(0, e);
        let shown: Vec<u64> = view(&l, "").0.into_iter().map(|i| l[i].id).collect();
        assert_eq!(shown, [3, 2, 5, 4]);
        assert_eq!(view(&l, " ONE "), (vec![0], 1));
        assert_eq!(view(&l, "zzz"), (vec![], 0));
    }

    #[test]
    fn rows_come_one_under_the_other() {
        assert_eq!(row_y(0, 0), PAD);
        assert_eq!(row_y(1, 2) - row_y(0, 2), ROW);
        assert_eq!(row_y(2, 2) - row_y(1, 2), ROW + PAD + TITLE, "a heading between the two parts");
        assert_eq!(rows_height(0, 0), 0.0);
        assert_eq!(rows_height(3, 0), PAD * 2.0 + ROW * 3.0);
        assert_eq!(rows_height(2, 2), row_y(1, 2) + ROW + PAD, "only pinned ones");
    }

    #[test]
    fn the_question_says_what_goes() {
        let mut l = vec![text(1, 1, "a"), text(2, 2, "b"), text(3, 3, "c")];
        assert_eq!(words(Ask::Clear, &l).0, "Delete 3 entries?");
        (l[0].pinned, l[1].pinned) = (true, true);
        let (title, say, _) = words(Ask::Clear, &l);
        assert_eq!(title, "Delete 1 entry?");
        assert!(say.starts_with("Pinned ones stay."));
        assert_eq!(words(Ask::Delete(1), &l).0, "Delete this pinned entry?");
        assert_eq!(words(Ask::Delete(3), &l).0, "Delete this entry?");
    }
}
