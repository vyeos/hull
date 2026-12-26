//! Draws Settings: the sidebar with the search, the page's rows with their controls, and the bar that offers a restart.
//! What can be clicked, and what Tab goes through, is noted as it is drawn.

use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};

use super::model::{self, HOSTS, Kind, P_LOOK, Row, Set, TRAY_OPTS, What};
use super::picture::{self, Part, Picture, Strip};
use super::{Ctl, HEAD, M, PAGES, SIDE, Settings, State, colour, what_of};
use crate::ui::anim::{self, Curve, Tween};
use crate::ui::commands::{self, COMMANDS};
use crate::ui::config::{self, BAR_ITEMS, CONTROLS, Config, GESTURES};
use crate::ui::draw::{self, Canvas, Color, R, Text, hex, icon, theme};
use crate::ui::looks::{self, BACKDROPS, LOOKS};
use crate::ui::{App, gdi, topbar};

const WARN: Color = hex(0xf5a524, 1.0);
const ROW: f32 = 46.0;
const SLIDER_W: f32 = 180.0;
/// The bar along the bottom that offers a restart.
const FOOT: f32 = 50.0;

pub fn render(a: &mut App) {
    let cfg = config::get();
    let pins: Vec<String> = cfg.dock_pinned.iter().map(|p| crate::ui::pins::name(p, &a.index)).collect();
    a.settings.s.copies = crate::ui::clipboard::counts(a);
    let Settings { hwnd, surf, s } = &mut a.settings;
    let hwnd = *hwnd;
    if s.pres.gone() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        if surf.w > 0 {
            surf.release();
            s.fonts.clear();
            crate::ui::idle::trim_soon();
        }
        return;
    }
    let finding = !s.query.trim().is_empty();
    if (s.page == P_LOOK || finding) && s.fonts.is_empty() {
        s.fonts = draw::installed_fonts();
    }
    let list = if finding { model::find(&s.query, &cfg, s, &pins) } else { model::rows(s.page, s.dock, &cfg, s, &pins) };
    let k = s.pres.t.value();
    let mut moving = s.pres.moving();
    for r in &list {
        if let Row::Set(Set { key, kind: Kind::Toggle, .. }) = r {
            let target = if model::toggle_value(&cfg, key, s.sign_in) { 1.0 } else { 0.0 };
            let t = s.knobs.entry(key).or_insert_with(|| Tween::new(target));
            if (t.target() - target).abs() > f32::EPSILON {
                t.to(target, 160, Curve::Out);
            }
            moving |= !t.done();
        }
    }
    let (w, h) = s.size;
    let restart = model::at_start(&cfg) != s.started;
    let view = R::new(M + SIDE + 1.0, M + HEAD, w - SIDE - 2.0, h - HEAD - 1.0 - if restart { FOOT } else { 0.0 });
    s.view = view;
    s.scroll = s.scroll.clamp(0.0, s.furthest());
    if s.glide.target() != s.scroll {
        if std::mem::take(&mut s.glides) { s.glide.to(s.scroll, 160, Curve::Out) } else { s.glide.set(s.scroll) }
    }
    moving |= !s.glide.done();
    // Whole pixels, so the text is as sharp as when it rests.
    let scroll = (s.glide.value() * surf.scale).round() / surf.scale;
    let mut out = None;
    surf.draw(w + M * 2.0, h + M * 2.0, |c| {
        c.with_transform(0.97 + 0.03 * k, M + w / 2.0, M + h / 2.0, 0.0, 0.0, |c| {
            c.panel(M, M, w, h, 16.0);
            c.with_clip(M, M, SIDE, h, 16.0, 1.0, |c| c.rect(M, M, SIDE, h, theme::stage().alpha(0.5)));
            let cx = view.x + 28.0;
            let mut p = Page { cfg: &cfg, s, cx, cw: (view.w - 56.0).min(900.0), hits: Vec::new(), stops: Vec::new(), pic: None, jump: None, tip: None, list: None };
            p.side(c, h);
            p.header(c, w, finding);
            if restart {
                p.foot(c, R::new(view.x, view.bottom(), view.w, FOOT));
            }
            // The page, scrolled and clipped to the view; only what is inside the view can be clicked.
            let fixed = p.hits.len();
            let mut end = 0.0;
            c.with_clip(view.x, view.y, view.w, view.h, 0.0, 1.0, |c| {
                let top = view.y + 4.0 - scroll;
                end = p.rows(c, &list, top) - top;
                p.ring(c, true);
            });
            let page = p.hits.split_off(fixed);
            p.hits.extend(page.into_iter().filter(|(r, _)| r.cy() > view.y && r.cy() < view.bottom()));
            p.ring(c, false);
            p.dragged(c);
            // A thin scroll indicator.
            if end > view.h {
                let total = end + 28.0;
                let th = (view.h * view.h / total).max(30.0);
                let ty = view.y + (view.h - th) * (scroll / (total - view.h).max(1.0)).clamp(0.0, 1.0);
                c.rrect(view.right() - 7.0, ty + 4.0, 3.0, th - 8.0, 1.5, theme::fill_hover().alpha(2.0));
            }
            // Over everything else.
            let window = R::new(M, M, w, h);
            p.fonts(c, window);
            p.tooltip(c, window);
            out = Some((p.hits, p.stops, p.pic, p.jump.map(|y| y - view.y - 8.0 + scroll), end, p.list));
        });
    });
    if let Some((hits, stops, pic, jump, end, at)) = out {
        if let (Some(l), Some(y)) = (&mut s.list, at) {
            (l.scroll, l.follow) = (y, false);
        }
        // Not measured until now, or a heading to go to: drawn again with the scroll held inside the page.
        let again = s.content_h > 1e5 || jump.is_some();
        (s.hits, s.stops, s.pic, s.content_h, s.jump) = (hits, stops, pic, end, None);
        if let Some(y) = jump {
            s.scroll = y;
        }
        if again {
            gdi::invalidate(hwnd);
        }
    }
    surf.present(s.origin.0, s.origin.1, k);
    if moving {
        anim::frame(hwnd);
    }
}

/// What a page is drawn with, and what was noted while drawing it.
struct Page<'a> {
    cfg: &'a Config,
    s: &'a State,
    cx: f32,
    cw: f32,
    hits: Vec<(R, Ctl)>,
    stops: Vec<(R, Ctl)>,
    pic: Option<Picture>,
    jump: Option<f32>,
    /// The explanation that shows, and its "i".
    tip: Option<(R, String)>,
    /// How far the list of fonts is scrolled.
    list: Option<f32>,
}

fn chip_text() -> Text {
    Text::new(12.5, theme::text()).w(500)
}

fn seg_text() -> Text {
    Text::new(12.0, theme::text()).w(600)
}

fn seg_width(opts: &[&str]) -> f32 {
    opts.iter().map(|o| draw::measure(o, &seg_text()) + 20.0).sum::<f32>() + 6.0
}

fn button_width(label: &str) -> f32 {
    draw::measure(label, &chip_text()) + 28.0
}

/// How many lines `text` takes in `w`.
fn lines(text: &str, t: &Text, w: f32) -> f32 {
    // A little less than the width: words do not break at its end.
    (draw::measure(text, t) / (w * 0.94).max(1.0)).ceil().max(1.0)
}

impl Page<'_> {
    fn hot(&self, c: Ctl) -> bool {
        self.s.hover == Some(c)
    }

    fn down(&self, c: Ctl) -> bool {
        self.s.pressed == Some(c)
    }

    /// Something to click that Tab stops at too.
    fn add(&mut self, r: R, c: Ctl) {
        self.hits.push((r, c));
        self.stops.push((r, c));
    }

    // ----------------------------------------------------------------------------------------------- around the page

    fn side(&mut self, c: &mut Canvas, h: f32) {
        let r = R::new(M + 12.0, M + 14.0, SIDE - 24.0, 34.0);
        let typing = self.s.editing.as_ref().is_some_and(|e| e.0 == "search");
        let value = if typing { self.s.editing.as_ref().map(|e| e.1.clone()).unwrap_or_default() } else { self.s.query.clone() };
        if !value.is_empty() {
            let x = R::new(r.right() - 30.0, r.y, 30.0, r.h);
            c.icon(icon::CLOSE, x.cx(), x.cy(), 10.0, if self.hot(Ctl::SearchClear) { theme::text() } else { theme::muted() }, 1.8);
            self.hits.push((x, Ctl::SearchClear));
        }
        self.field_box(c, r, typing, self.hot(Ctl::Search));
        c.icon(icon::SEARCH, r.x + 17.0, r.cy(), 14.0, theme::muted(), 1.7);
        self.field_text(c, R::new(r.x + 32.0, r.y, r.w - 60.0, r.h), &value, "Search settings", typing, false);
        self.add(r, Ctl::Search);
        let finding = !self.s.query.trim().is_empty();
        let mut y = M + 62.0;
        for (i, (_, name, ic)) in PAGES.iter().enumerate() {
            let r = R::new(M + 10.0, y, SIDE - 20.0, 36.0);
            let on = i == self.s.page && !finding;
            if on {
                c.rrect(r.x, r.y, r.w, r.h, 9.0, theme::fill_sel());
            } else if self.hot(Ctl::Section(i)) {
                c.rrect(r.x, r.y, r.w, r.h, 9.0, theme::fill_hover());
            }
            c.icon(ic, r.x + 20.0, r.cy(), 15.0, if on { theme::accent().lerp(theme::text(), 0.25) } else { theme::muted() }, 1.7);
            c.text(name, r.x + 38.0, r.y, r.w - 44.0, r.h, &Text::new(13.0, if on { theme::text() } else { theme::text_2() }).w(if on { 600 } else { 400 }));
            self.add(r, Ctl::Section(i));
            y += 39.0;
        }
        if h > 420.0 {
            let y = M + h - 40.0;
            c.app_mark(R::new(M + 20.0, y, 20.0, 20.0));
            c.text(&format!("Hull {}", env!("CARGO_PKG_VERSION")), M + 48.0, y, 120.0, 20.0, &Text::new(12.0, theme::muted()));
        }
    }

    fn header(&mut self, c: &mut Canvas, w: f32, finding: bool) {
        let cr = R::new(M + w - 44.0, M + 14.0, 30.0, 30.0);
        if self.hot(Ctl::Close) {
            c.rrect(cr.x, cr.y, cr.w, cr.h, 9.0, theme::fill_hover().alpha(1.5));
        }
        c.icon(icon::CLOSE, cr.cx(), cr.cy(), 13.0, theme::text_2(), 1.8);
        let mut right = cr.x - 8.0;
        // What can be done now, and nothing else: undo after a change, reset on a page that has changes.
        let mut quiet = |p: &mut Self, label: &str, ic: &'static str, ctl: Ctl| {
            let hot = p.hot(ctl);
            let t = Text::new(12.5, if hot { theme::text() } else { theme::text_2() }).w(500);
            let bw = draw::measure(label, &t) + 40.0;
            let r = R::new(right - bw, cr.y, bw, 30.0);
            if hot {
                c.rrect(r.x, r.y, r.w, r.h, 9.0, theme::fill_hover().alpha(if p.down(ctl) { 2.2 } else { 1.5 }));
            }
            c.icon(ic, r.x + 16.0, r.cy(), 13.0, t.color, 1.7);
            c.text(label, r.x + 28.0, r.y, r.w - 30.0, r.h, &t);
            p.add(r, ctl);
            right = r.x - 2.0;
        };
        if super::can_undo() {
            quiet(self, "Undo", icon::UNDO, Ctl::Undo);
        }
        if !finding && model::page_changed(self.cfg, self.s.page) {
            quiet(self, "Reset page", icon::RESET, Ctl::ResetPage);
        }
        self.add(cr, Ctl::Close);
        let title = if finding { "Search" } else { PAGES[self.s.page].1 };
        c.text(title, self.cx, M + 14.0, (right - self.cx - 8.0).max(40.0), 30.0, &Text::new(20.0, theme::text()).w(600));
    }

    fn foot(&mut self, c: &mut Canvas, r: R) {
        c.with_clip(r.x, r.y - 20.0, r.w, r.h + 20.0, 16.0, 1.0, |c| c.rect(r.x, r.y, r.w, r.h, theme::fill_sel()));
        c.rect(r.x, r.y, r.w, 1.0, theme::border());
        let bw = button_width("Restart now");
        c.text("Restart Hull to apply your changes.", self.cx, r.y, r.w - bw - 80.0, r.h, &Text::new(13.0, theme::text()));
        self.button(c, R::new(r.right() - 28.0 - bw, r.cy() - 15.0, bw, 30.0), "Restart now", Ctl::Restart, true);
    }

    /// The ring around the control that has the keyboard.
    fn ring(&self, c: &mut Canvas, page: bool) {
        let Some(f) = self.s.focus else { return };
        let Some((r, _)) = self.stops.iter().find(|s| s.1 == f) else { return };
        // The page's are drawn inside its clip, the rest over everything.
        if (r.x > self.s.view.x && r.y > self.s.view.y - 4.0) == page {
            let o = r.inset(-3.0);
            c.rrect_line(o.x, o.y, o.w, o.h, 10.0, theme::text().alpha(0.9), 1.5);
        }
    }

    // ------------------------------------------------------------------------------------------------------- controls

    fn button(&mut self, c: &mut Canvas, r: R, label: &str, ctl: Ctl, strong: bool) {
        let (hot, down) = (self.hot(ctl), self.down(ctl));
        let t = chip_text().center().color(if strong { theme::on_accent() } else { theme::text() });
        c.with_transform(if down { 0.97 } else { 1.0 }, r.cx(), r.cy(), 0.0, 0.0, |c| {
            if strong {
                c.rrect(r.x, r.y, r.w, r.h, 9.0, if hot { theme::accent().lerp(theme::text(), 0.12) } else { theme::accent() });
            } else {
                c.rrect(r.x, r.y, r.w, r.h, 9.0, if hot { theme::fill_hover().alpha(1.6) } else { theme::fill().alpha(1.4) });
                c.rrect_line(r.x, r.y, r.w, r.h, 9.0, theme::border(), 1.0);
            }
            c.text(label, r.x, r.y, r.w, r.h, &t);
        });
        self.add(r, ctl);
    }

    /// A segmented control from `x`; `sel` is the choice that is on, and the only one Tab stops at.
    fn segmented(&mut self, c: &mut Canvas, x: f32, cy: f32, opts: &[&str], sel: usize, ctl: impl Fn(usize) -> Ctl) {
        let r = R::new(x, cy - 15.0, seg_width(opts), 30.0);
        c.rrect(r.x, r.y, r.w, r.h, 9.0, theme::fill());
        c.rrect_line(r.x, r.y, r.w, r.h, 9.0, theme::border(), 1.0);
        let mut x = r.x + 3.0;
        for (j, o) in opts.iter().enumerate() {
            let on = sel == j;
            let ow = draw::measure(o, &seg_text()) + 20.0;
            let sr = R::new(x, r.y + 3.0, ow, r.h - 6.0);
            if on {
                c.rrect(sr.x, sr.y, sr.w, sr.h, 7.0, theme::fill_sel().alpha(1.7));
            } else if self.hot(ctl(j)) {
                c.rrect(sr.x, sr.y, sr.w, sr.h, 7.0, theme::fill_hover());
            }
            c.text(o, sr.x, sr.y, sr.w, sr.h, &Text::new(12.0, if on { theme::text() } else { theme::text_2() }).w(if on { 600 } else { 500 }).center());
            self.hits.push((sr, ctl(j)));
            if on {
                self.stops.push((sr, ctl(j)));
            }
            x += ow;
        }
    }

    fn field_box(&self, c: &mut Canvas, r: R, typing: bool, hot: bool) {
        c.rrect(r.x, r.y, r.w, r.h, 9.0, if hot || typing { theme::fill_hover() } else { theme::fill().alpha(1.3) });
        c.rrect_line(r.x, r.y, r.w, r.h, 9.0, if typing { theme::accent() } else { theme::border() }, if typing { 1.5 } else { 1.0 });
    }

    /// What a field holds, or `empty`; while typing, its end stays in sight, with the caret after it.
    fn field_text(&self, c: &mut Canvas, r: R, value: &str, empty: &str, typing: bool, mono: bool) {
        let t = |col: Color| if mono { Text::new(12.5, col).mono() } else { Text::new(13.0, col) };
        c.push_clip(r);
        let w = if value.is_empty() { 0.0 } else { draw::measure(value, &t(theme::text())) };
        let x = if typing { r.x - (w + 4.0 - r.w).max(0.0) } else { r.x };
        if value.is_empty() {
            // Clear of the caret.
            c.text(empty, r.x + if typing { 5.0 } else { 0.0 }, r.y, r.w, r.h, &t(theme::muted()));
        } else {
            if typing && self.s.whole {
                c.rect(x - 1.0, r.cy() - 9.0, w + 2.0, 18.0, theme::accent().alpha(0.45));
            }
            c.text(value, x, r.y, if typing { w + 40.0 } else { r.w }, r.h, &t(theme::text()));
        }
        if typing {
            c.rect(x + w + 1.0, r.cy() - 8.0, 1.5, 16.0, theme::text());
        }
        c.pop_clip();
    }

    /// Chips that wrap, from `y`: their place, what they say, an icon and what they do. Returns the bottom. At most
    /// `most` lines, the last chip then showing the rest.
    fn chips(&mut self, c: &mut Canvas, items: &[(String, &'static str, Ctl)], y: f32, most: Option<usize>, after: bool) -> f32 {
        const H: f32 = 30.0;
        let wide = |label: &str| draw::measure(label, &chip_text()) + 38.0;
        let more = |n: usize| wide(&format!("{n} more")) - 14.0;
        let mut at: Vec<R> = Vec::new();
        let (mut x, mut line) = (self.cx, 0usize);
        for (i, (label, ..)) in items.iter().enumerate() {
            let w = wide(label);
            if x + w > self.cx + self.cw && x > self.cx {
                (x, line) = (self.cx, line + 1);
            }
            if most.is_some_and(|m| line >= m) {
                // Room for "n more" at the end of the last line.
                while at.last().is_some_and(|l| l.right() + 6.0 + more(items.len() - at.len()) > self.cx + self.cw) {
                    at.pop();
                }
                let _ = i;
                break;
            }
            at.push(R::new(x, y + line as f32 * (H + 6.0), w, H));
            x += w + 6.0;
        }
        for (r, (label, ic, ctl)) in at.iter().zip(items) {
            let hot = self.hot(*ctl);
            c.rrect(r.x, r.y, r.w, r.h, 9.0, if hot { theme::fill_hover().alpha(1.6) } else { theme::fill().alpha(1.4) });
            c.rrect_line(r.x, r.y, r.w, r.h, 9.0, theme::border(), 1.0);
            let col = if hot { theme::text() } else { theme::muted() };
            if after {
                c.text(label, r.x + 12.0, r.y, r.w - 34.0, r.h, &chip_text());
                c.icon(ic, r.right() - 15.0, r.cy(), 10.0, col, 1.8);
            } else {
                c.icon(ic, r.x + 16.0, r.cy(), 14.0, col, 1.7);
                c.text(label, r.x + 29.0, r.y, r.w - 34.0, r.h, &chip_text());
            }
            self.add(*r, *ctl);
        }
        let rest = items.len() - at.len();
        let last = at.last().copied().unwrap_or(R::new(self.cx - 6.0, y, 0.0, H));
        let mut bottom = last.bottom();
        if rest > 0 || (most.is_none() && self.s.more && !after) {
            let label = if rest > 0 { format!("{rest} more") } else { "Show fewer".into() };
            let w = wide(&label) - 14.0;
            let mut r = R::new(last.right() + 6.0, last.y, w, H);
            if r.right() > self.cx + self.cw {
                r = R::new(self.cx, last.bottom() + 6.0, w, H);
                bottom = r.bottom();
            }
            let col = if self.hot(Ctl::More) { theme::text() } else { theme::text_2() };
            c.text(&label, r.x, r.y, r.w, r.h, &chip_text().center().color(col));
            self.add(r, Ctl::More);
        }
        bottom
    }

    // ----------------------------------------------------------------------------------------------------------- rows

    /// Draws the rows from `y` and returns where they end.
    fn rows(&mut self, c: &mut Canvas, list: &[Row], top: f32) -> f32 {
        let mut y = top;
        // A line between two settings, none beside a heading.
        let mut after_row = false;
        if list.is_empty() {
            let t = Text::new(13.5, theme::text_2()).wrap();
            c.text("No setting matches. Try another word, such as “hide”, “corners” or “trackpad”.", self.cx, y + 6.0, self.cw, 44.0, &t);
            return y + 50.0;
        }
        for row in list {
            let is_row = matches!(row, Row::Set(_) | Row::Key(_));
            if is_row && after_row {
                c.rect(self.cx, y, self.cw, 1.0, theme::border().alpha(0.7));
            }
            after_row = is_row;
            y = match row {
                Row::Head(t) => {
                    y += if y > top { 22.0 } else { 0.0 };
                    if self.s.jump == Some(*t) {
                        self.jump = Some(y);
                    }
                    c.text(t, self.cx, y, self.cw, 24.0, &Text::new(13.0, theme::text_2()).w(600));
                    y + 28.0
                }
                Row::From(t, page, dock) => {
                    y += if y > top { 22.0 } else { 0.0 };
                    let ctl = Ctl::Go(*page, *dock);
                    let col = if self.hot(ctl) { theme::text() } else { theme::text_2() };
                    let tw = draw::measure(t, &Text::new(13.0, col).w(600));
                    c.text(t, self.cx, y, self.cw, 24.0, &Text::new(13.0, col).w(600));
                    c.icon(icon::CHEVRON_RIGHT, self.cx + tw + 11.0, y + 12.5, 10.0, col, 1.8);
                    self.add(R::new(self.cx - 4.0, y, tw + 26.0, 24.0), ctl);
                    y + 28.0
                }
                Row::Warn(t, label, key) => self.warn(c, t, label, key, y),
                Row::Note(t) => {
                    let f = Text::new(12.5, theme::muted()).wrap();
                    let h = lines(t, &f, self.cw) * 18.0;
                    c.text(t, self.cx, y, self.cw, h + 2.0, &f);
                    y + h + 8.0
                }
                Row::Looks => self.looks(c, y),
                Row::Screen => self.screen(c, y),
                Row::Adder => self.adder(c, y),
                Row::Tabs => {
                    y += 26.0;
                    let dock = self.s.dock;
                    self.segmented(c, self.cx, y + 15.0, &["Dock", "Top bar"], usize::from(!dock), |j| Ctl::Part(j == 0));
                    y + 38.0
                }
                Row::Controls => self.controls(c, y),
                Row::Set(s) => self.set(c, s, y),
                Row::Key(i) => self.key(c, *i, y),
            };
        }
        y
    }

    fn warn(&mut self, c: &mut Canvas, t: &str, label: &str, key: &'static str, y: f32) -> f32 {
        let f = Text::new(12.5, theme::text()).wrap();
        let bw = button_width(label);
        let tw = self.cw - 62.0 - bw;
        let h = (lines(t, &f, tw) * 18.0 + 20.0).max(46.0);
        let r = R::new(self.cx, y + 2.0, self.cw, h);
        c.rrect(r.x, r.y, r.w, r.h, 10.0, WARN.alpha(0.12));
        c.rrect_line(r.x, r.y, r.w, r.h, 10.0, WARN.alpha(0.35), 1.0);
        c.icon(icon::WARN, r.x + 20.0, r.cy(), 16.0, WARN, 1.8);
        let th = lines(t, &f, tw) * 18.0;
        c.text(t, r.x + 38.0, r.cy() - th / 2.0, tw, th + 2.0, &f);
        self.button(c, R::new(r.right() - 10.0 - bw, r.cy() - 15.0, bw, 30.0), label, Ctl::Button(key), false);
        r.bottom() + 14.0
    }

    /// Each theme in its own colours, letters and corners: a little screen with its bar and its dock.
    fn looks(&mut self, c: &mut Canvas, y: f32) -> f32 {
        let on = looks::current(self.cfg).map(|l| l.id);
        let n = if self.cw > 560.0 { 5 } else { 4 };
        let (gw, gh) = ((self.cw - 10.0 * (n - 1) as f32) / n as f32, 84.0);
        for (i, l) in LOOKS.iter().enumerate() {
            let r = R::new(self.cx + (i % n) as f32 * (gw + 10.0), y + (i / n) as f32 * (gh + 10.0), gw, gh);
            let (bg, fg, ac) = looks::colours(l);
            let (bg, fg, ac) = (hex(bg, 1.0), hex(fg, 1.0), hex(ac, 1.0));
            let k = looks::corner_scale(l.corners) / looks::corner_scale(&self.cfg.corners);
            let (chosen, hot) = (on == Some(l.id), self.hot(Ctl::Look(i)));
            c.with_transform(if self.down(Ctl::Look(i)) { 0.98 } else { 1.0 }, r.cx(), r.cy(), 0.0, 0.0, |c| {
                c.rrect(r.x, r.y, r.w, r.h, 12.0 * k, bg);
                // Something of its accent behind what is frosted.
                if l.glass > 0 {
                    let g = l.glass as f32 / 100.0;
                    c.rrect_hgrad(r.x, r.y, r.w, r.h, 12.0 * k, &[(0.0, bg), (1.0, bg.lerp(ac, g))]);
                }
                let line = if chosen { theme::accent() } else if hot { theme::text().alpha(0.45) } else { theme::border().alpha(1.6) };
                c.rrect_line(r.x, r.y, r.w, r.h, 12.0 * k, line, if chosen { 2.0 } else { 1.0 });
                let font = if l.font.is_empty() { "Segoe UI Variable Text" } else { l.font };
                c.text_in(font, l.name, r.x + 12.0, r.y + 20.0, r.w - 34.0, 13.0, 600, fg);
                // Its dock: a tile that is on, others, and the dot of one that runs.
                let d = R::new(r.x + 12.0, r.bottom() - 34.0, 68.0, 22.0);
                c.rrect(d.x, d.y, d.w, d.h, 7.0 * k, fg.alpha(0.09));
                c.rrect_line(d.x, d.y, d.w, d.h, 7.0 * k, fg.alpha(0.12), 1.0);
                for (j, col) in [ac, fg.alpha(0.55), fg.alpha(0.3)].into_iter().enumerate() {
                    c.rrect(d.x + 5.0 + j as f32 * 20.0, d.y + 4.0, 14.0, 14.0, 4.5 * k, col);
                }
                if chosen {
                    c.icon(icon::CHECK, r.right() - 17.0, r.y + 20.0, 13.0, fg, 2.2);
                }
            });
            self.add(r, Ctl::Look(i));
        }
        let y = y + LOOKS.len().div_ceil(n) as f32 * (gh + 10.0);
        let about = looks::current(self.cfg).map(|l| l.about).unwrap_or("This one is your own mix. A theme sets the colours, fonts and corners together.");
        let t = Text::new(12.5, theme::muted()).wrap();
        let h = lines(about, &t, self.cw) * 18.0;
        c.text(about, self.cx, y + 2.0, self.cw, h + 2.0, &t);
        y + h + 4.0
    }

    /// One setting: its name, its mark and explanation, and its control.
    fn set(&mut self, c: &mut Canvas, s: &Set, y: f32) -> f32 {
        let control = match &s.kind {
            Kind::Toggle => 42.0,
            Kind::Seg => seg_width(model::seg_options(s.key)),
            Kind::Slider => SLIDER_W + 50.0,
            Kind::Colour => 156.0,
            Kind::Font => 220.0,
            Kind::Pick => 168.0,
            Kind::Button(label) => button_width(label),
            Kind::Place => {
                let spots = model::spots_for(self.cfg.zone_of(s.key)).0;
                seg_width(model::hosts_for(s.key)) + if spots.is_empty() { 0.0 } else { seg_width(spots) + 8.0 }
            }
            Kind::Tray(_) => seg_width(&TRAY_OPTS),
            Kind::Pin(_) => button_width("Unpin"),
            Kind::Size => seg_width(&model::size_names(s.key)),
            Kind::Text(_) => 230.0,
            Kind::Calendar(_) => button_width("Remove"),
        };
        let tt = Text::new(13.5, theme::text()).w(500);
        let tw = draw::measure(&s.title, &tt);
        // Not beside its name in a narrow window: under it.
        let under = tw + 58.0 + control > self.cw;
        let cy = y + ROW / 2.0;
        c.text(&s.title, self.cx, y, (self.cw - if under { 60.0 } else { control + 60.0 }).max(tw.min(self.cw - 60.0)) + 2.0, ROW, &tt);
        let mut x = self.cx + tw + 8.0;
        let mut bottom = y + ROW;
        if let Some(what) = s.what() {
            if !s.info.is_empty() {
                let r = R::new(x, cy - 11.0, 22.0, 22.0);
                let lit = self.hot(Ctl::Info(what)) || (self.s.help && self.s.focus.and_then(what_of) == Some(what));
                let col = if lit { theme::text() } else { theme::muted() };
                c.knob(r.cx(), r.cy(), 7.5, if lit { col } else { theme::text().alpha(0.14) }, Some(1.0));
                c.text("i", r.x, r.y, r.w, r.h, &Text::new(10.5, col).w(600).center());
                if lit {
                    self.tip = Some((r, s.info.clone()));
                }
                self.hits.push((r, Ctl::Info(what)));
                x += 24.0;
            }
            if !matches!(s.kind, Kind::Button(_)) && model::changed(self.cfg, what) {
                self.mark(c, x, cy, what);
            }
        }
        let (x, cy) = if under {
            bottom += 34.0;
            (self.cx, y + ROW + 8.0)
        } else {
            (self.cx + self.cw - control, cy)
        };
        self.control(c, s, R::new(x, cy - 16.0, control, 32.0));
        match &s.kind {
            Kind::Colour if self.s.picking == Some(s.key) => self.picker(c, s.key, bottom),
            _ => bottom,
        }
    }

    /// The mark of something changed; under the pointer it offers to put it back.
    fn mark(&mut self, c: &mut Canvas, x: f32, cy: f32, what: What) {
        let ctl = Ctl::Reset(what);
        let r = R::new(x, cy - 11.0, 22.0, 22.0);
        if self.hot(ctl) {
            let t = Text::new(12.0, theme::text()).w(500);
            c.icon(icon::RESET, r.cx(), r.cy(), 12.0, theme::text(), 1.8);
            c.text("Reset", r.right(), r.y, 60.0, r.h, &t);
        } else {
            c.knob(r.cx(), r.cy(), 3.0, theme::accent().lerp(theme::text(), 0.2), None);
        }
        self.hits.push((r, ctl));
    }

    fn control(&mut self, c: &mut Canvas, s: &Set, r: R) {
        let (key, cfg) = (s.key, self.cfg);
        let cy = r.cy();
        match &s.kind {
            Kind::Toggle => {
                let ctl = Ctl::Toggle(key);
                let v = self.s.knobs.get(key).map(|t| t.value()).unwrap_or(0.0);
                let r = R::new(r.right() - 42.0, cy - 12.0, 42.0, 24.0);
                c.with_transform(if self.down(ctl) { 0.95 } else { 1.0 }, r.cx(), r.cy(), 0.0, 0.0, |c| {
                    c.rrect(r.x, r.y, r.w, r.h, 12.0, theme::fill_sel().alpha(1.8).lerp(theme::accent(), v));
                    c.rrect_line(r.x, r.y, r.w, r.h, 12.0, theme::border().lerp(theme::accent(), v), 1.0);
                    c.knob(r.x + 12.0 + v * 18.0, r.cy(), 9.0, hex(0xffffff, 0.95), None);
                });
                self.add(r, ctl);
            }
            Kind::Seg => self.segmented(c, r.x, cy, model::seg_options(key), model::seg_value(cfg, key), |j| Ctl::Seg(key, j)),
            Kind::Slider => {
                let ctl = Ctl::Slider(key);
                let v = model::slider_value(cfg, key);
                let t = R::new(r.right() - SLIDER_W, cy - 12.0, SLIDER_W, 24.0);
                let k = v as f32 / 100.0;
                c.rrect(t.x, cy - 2.0, t.w, 4.0, 2.0, theme::fill_sel().alpha(1.6));
                if v > 0 {
                    c.rrect(t.x, cy - 2.0, t.w * k, 4.0, 2.0, theme::accent());
                }
                let size = if self.hot(ctl) || self.down(ctl) { 9.0 } else { 8.0 };
                c.handle(t.x + t.w * k, cy, size, theme::white_fill(), None);
                c.handle(t.x + t.w * k, cy, size, theme::border(), Some(1.0));
                let label = if v == 0 { "Off".to_string() } else { format!("{v}%") };
                c.text(&label, r.x, t.y, 38.0, t.h, &Text::new(12.0, theme::text_2()).num().right());
                self.add(t, ctl);
            }
            Kind::Colour => {
                let ctl = Ctl::Colour(key);
                let open = self.s.picking == Some(key);
                c.rrect(r.x, r.y, r.w, r.h, 9.0, if self.hot(ctl) || open { theme::fill_hover().alpha(1.6) } else { theme::fill().alpha(1.4) });
                c.rrect_line(r.x, r.y, r.w, r.h, 9.0, theme::border(), 1.0);
                c.rrect(r.x + 8.0, cy - 9.0, 18.0, 18.0, 5.0, hex(model::colour_value(cfg, key), 1.0));
                c.rrect_line(r.x + 8.0, cy - 9.0, 18.0, 18.0, 5.0, theme::border().alpha(2.0), 1.0);
                if key == "icon_color" && cfg.icon_color.is_none() {
                    c.text("The accent", r.x + 36.0, r.y, r.w - 60.0, r.h, &Text::new(12.5, theme::text()));
                } else {
                    c.text(&model::field_value(cfg, key), r.x + 36.0, r.y, r.w - 60.0, r.h, &Text::new(12.5, theme::text()).mono());
                }
                self.chevron(c, r, open);
                self.add(r, ctl);
            }
            Kind::Font => {
                let ctl = Ctl::Fonts(key);
                let open = self.s.list.as_ref().is_some_and(|l| l.key == key);
                c.rrect(r.x, r.y, r.w, r.h, 9.0, if self.hot(ctl) || open { theme::fill_hover().alpha(1.6) } else { theme::fill().alpha(1.4) });
                c.rrect_line(r.x, r.y, r.w, r.h, 9.0, theme::border(), 1.0);
                let name = model::field_value(cfg, key);
                let name = if name.is_empty() { draw::own_font(key != "font").to_string() } else { name };
                c.text_in(&name, &name, r.x + 13.0, r.cy(), r.w - 44.0, 13.5, 400, theme::text());
                self.chevron(c, r, open);
                self.add(r, ctl);
            }
            Kind::Pick => {
                let ctl = Ctl::Pick(key);
                c.rrect(r.x, r.y, r.w, r.h, 9.0, if self.hot(ctl) { theme::fill_hover().alpha(1.6) } else { theme::fill().alpha(1.4) });
                c.rrect_line(r.x, r.y, r.w, r.h, 9.0, theme::border(), 1.0);
                let id = model::pick_value(cfg, key);
                c.text(GESTURES.iter().find(|g| g.0 == id).map(|g| g.1).unwrap_or("Nothing"), r.x + 14.0, r.y, r.w - 40.0, r.h, &chip_text());
                self.chevron(c, r, false);
                self.add(r, ctl);
            }
            Kind::Button(label) => self.button(c, r, label, Ctl::Button(key), false),
            Kind::Place => {
                let z = cfg.zone_of(key);
                let hosts = model::hosts_for(key);
                self.segmented(c, r.x, cy, hosts, model::host_of(z).min(HOSTS.len() - 1), |j| Ctl::Host(key, j));
                let (spots, zones) = model::spots_for(z);
                if !spots.is_empty() {
                    let sel = zones.iter().position(|x| Some(*x) == z).unwrap_or(0);
                    self.segmented(c, r.x + seg_width(hosts) + 8.0, cy, spots, sel, |j| Ctl::Spot(key, j));
                }
            }
            Kind::Tray(i) => {
                let i = *i;
                let p = &self.s.tray_programs[i];
                let sel = if cfg.tray_show.contains(p) { 1 } else if cfg.tray_hide.contains(p) { 2 } else { 0 };
                self.segmented(c, r.x, cy, &TRAY_OPTS, sel, |j| Ctl::Tray(i, j));
            }
            Kind::Pin(i) => self.button(c, r, "Unpin", Ctl::Unpin(*i), false),
            Kind::Size => {
                let sel = crate::ui::config::sizes_offered(key).iter().position(|x| *x == cfg.item_size(key)).unwrap_or(0);
                self.segmented(c, r.x, cy, &model::size_names(key), sel, |j| Ctl::ItemSize(key, j));
            }
            Kind::Text(empty) => {
                let typed = self.s.editing.as_ref().filter(|e| e.0 == key).map(|e| e.1.clone());
                let typing = typed.is_some();
                self.field_box(c, r, typing, self.hot(Ctl::Field(key)));
                self.field_text(c, R::new(r.x + 12.0, r.y, r.w - 20.0, r.h), &typed.unwrap_or_else(|| model::field_value(cfg, key)), empty, typing, false);
                self.add(r, Ctl::Field(key));
            }
            Kind::Calendar(i) => self.button(c, r, "Remove", Ctl::Uncalendar(*i), false),
        }
    }

    /// The arrow of something that opens, at the right of `r`.
    fn chevron(&self, c: &mut Canvas, r: R, open: bool) {
        let (x, y) = (r.right() - 17.0, r.cy());
        c.with_rotation(if open { 0.0 } else { 180.0 }, x, y, |c| c.icon(icon::CHEVRON_UP, x, y, 12.0, theme::muted(), 1.8));
    }

    /// A colour's picker, under its row.
    fn picker(&mut self, c: &mut Canvas, key: &'static str, y: f32) -> f32 {
        let (h, s, v) = self.s.hsv;
        let sv = R::new(self.cx, y, 232.0, 132.0);
        let pure = hex(colour::from_hsv((h, 1.0, 1.0)), 1.0);
        c.rrect_hgrad(sv.x, sv.y, sv.w, sv.h, 2.0, &[(0.0, hex(0xffffff, 1.0)), (1.0, pure)]);
        c.rrect_vgrad(sv.x, sv.y, sv.w, sv.h, 2.0, &[(0.0, hex(0, 0.0)), (1.0, hex(0, 1.0))]);
        let hue = R::new(self.cx, sv.bottom() + 12.0, sv.w, 14.0);
        let stops: Vec<(f32, Color)> = (0..=6).map(|i| (i as f32 / 6.0, hex(colour::from_hsv((i as f32 * 60.0, 1.0, 1.0)), 1.0))).collect();
        c.rrect_hgrad(hue.x, hue.y, hue.w, hue.h, 2.0, &stops);
        // Where it is: a light ring with a dark one around it, to show on any colour.
        let mut at = |x: f32, y: f32, r: f32| {
            c.knob(x, y, r + 1.0, hex(0, 0.6), Some(1.0));
            c.knob(x, y, r, hex(0xffffff, 1.0), Some(2.0));
        };
        at(sv.x + s * sv.w, sv.y + (1.0 - v) * sv.h, 6.0);
        at(hue.x + h / 360.0 * hue.w, hue.cy(), 8.0);
        // Around them too: easier to hit at their ends.
        self.hits.push((sv, Ctl::Sv(key)));
        self.hits.push((hue, Ctl::Hue(key)));

        let x = sv.right() + 22.0;
        let w = self.cx + self.cw - x;
        let typed = self.s.editing.as_ref().filter(|e| e.0 == key).map(|e| e.1.clone());
        let typing = typed.is_some();
        let f = R::new(x, y, 120.0, 32.0);
        self.field_box(c, f, typing, self.hot(Ctl::Field(key)));
        self.field_text(c, R::new(f.x + 12.0, f.y, f.w - 20.0, f.h), &typed.unwrap_or_else(|| model::field_value(self.cfg, key)), "#", typing, true);
        self.add(f, Ctl::Field(key));
        if matches!(key, "background" | "foreground") {
            // The two together, which read well on each other.
            let mut px = x;
            let mut py = y + 46.0;
            for (j, (name, bg, fg)) in BACKDROPS.iter().enumerate() {
                let t = Text::new(12.5, hex(*fg, 1.0)).w(500).center();
                let pw = draw::measure(name, &t) + 24.0;
                if px + pw > x + w && px > x {
                    (px, py) = (x, py + 36.0);
                }
                let r = R::new(px, py, pw, 30.0);
                let on = self.cfg.background == *bg && self.cfg.foreground == *fg;
                c.rrect(r.x, r.y, r.w, r.h, 8.0, hex(*bg, 1.0));
                let line = if on { theme::text() } else if self.hot(Ctl::Backdrop(j)) { theme::text().alpha(0.5) } else { theme::border().alpha(2.0) };
                c.rrect_line(r.x, r.y, r.w, r.h, 8.0, line, if on { 2.0 } else { 1.0 });
                c.text(name, r.x, r.y, r.w, r.h, &t);
                self.add(r, Ctl::Backdrop(j));
                px += pw + 6.0;
            }
            let hard = colour::contrast(self.cfg.background, self.cfg.foreground) < 4.5;
            let (say, col) = if hard { ("Text is hard to read on this background.", WARN) } else { ("Each sets the background and the text together.", theme::muted()) };
            c.text(say, x, py + 36.0, w, 36.0, &Text::new(12.0, col).wrap());
        } else {
            let mut px = x;
            let mut py = y + 46.0;
            for (j, p) in super::presets(key).into_iter().enumerate() {
                let ctl = Ctl::Preset(key, j);
                let col = hex(p.unwrap_or(self.cfg.accent), 1.0);
                let pw = if p.is_none() { draw::measure("The accent", &chip_text()) + 24.0 } else { 28.0 };
                if px + pw > x + w && px > x {
                    (px, py) = (x, py + 34.0);
                }
                let r = R::new(px, py, pw, 28.0);
                let on = if key == "icon_color" { self.cfg.icon_color == p } else { p == Some(model::colour_value(self.cfg, key)) };
                c.rrect(r.x, r.y, r.w, r.h, 8.0, col);
                if on {
                    let o = r.inset(-2.0);
                    c.rrect_line(o.x, o.y, o.w, o.h, 9.0, theme::text(), 1.5);
                } else if self.hot(ctl) {
                    c.rrect_line(r.x, r.y, r.w, r.h, 8.0, theme::text().alpha(0.6), 1.5);
                }
                if p.is_none() {
                    c.text("The accent", r.x, r.y, r.w, r.h, &chip_text().center().color(theme::on_accent()));
                }
                self.add(r, ctl);
                px += pw + 7.0;
            }
        }
        hue.bottom() + 18.0
    }

    /// The list of fonts, under (or over) what opened it: a search, and every font in its own letters. It scrolls.
    fn fonts(&mut self, c: &mut Canvas, window: R) {
        const LINE: f32 = 34.0;
        const FIND: f32 = 42.0;
        let Some(l) = &self.s.list else { return };
        let Some(from) = self.hits.iter().find(|h| h.1 == Ctl::Fonts(l.key)).map(|h| h.0) else { return };
        let typed = self.s.editing.as_ref().map(|e| e.1.clone()).unwrap_or_default();
        let found = super::fonts_for(&self.s.fonts, &typed);
        let w = 300.0f32.min(window.w - 24.0);
        let (below, above) = (window.bottom() - 10.0 - from.bottom() - 4.0, from.y - 4.0 - window.y - 10.0);
        // As tall as the whole list would be, whatever is typed, so it does not jump; on the side with more room.
        let full = FIND + (self.s.fonts.len() + 1) as f32 * LINE + 9.0;
        let h = full.min(370.0).min(below.max(above));
        let y = if below >= h || below >= above { from.bottom() + 4.0 } else { from.y - 4.0 - h };
        let r = R::new((from.right() - w).max(window.x + 12.0), y, w, h);
        c.shadow(r.x, r.y, r.w, r.h, 12.0, 1.0);
        c.rrect(r.x, r.y, r.w, r.h, 12.0, theme::solid());
        c.rrect(r.x, r.y, r.w, r.h, 12.0, theme::fill());
        c.rrect_line(r.x, r.y, r.w, r.h, 12.0, theme::border().alpha(1.5), 1.0);
        c.icon(icon::SEARCH, r.x + 20.0, r.y + FIND / 2.0, 14.0, theme::muted(), 1.7);
        self.field_text(c, R::new(r.x + 36.0, r.y + 1.0, r.w - 48.0, FIND - 1.0), &typed, "Search fonts", true, false);
        c.rect(r.x + 1.0, r.y + FIND, r.w - 2.0, 1.0, theme::border());

        let view = R::new(r.x + 1.0, r.y + FIND + 1.0, r.w - 2.0, r.h - FIND - 2.0);
        let total = found.len() as f32 * LINE + 8.0;
        let mut y = l.scroll;
        if l.follow {
            // The line the keys are on, with one more in sight beyond it.
            let top = l.sel as f32 * LINE;
            y = y.max(top + LINE * 2.0 + 8.0 - view.h).min(top - LINE);
        }
        let y = y.clamp(0.0, (total - view.h).max(0.0));
        self.list = Some(y);
        let mut over: Vec<(R, Ctl)> = Vec::new();
        if found.is_empty() {
            c.text("No installed font has that in its name.", view.x + 14.0, view.y + 8.0, view.w - 28.0, 40.0, &Text::new(12.5, theme::muted()).wrap());
        }
        let now = model::field_value(self.cfg, l.key);
        let sharp = R::new(view.x, view.y, view.w, view.h);
        c.push_clip(sharp);
        let first = (y / LINE) as usize;
        for (n, f) in found.iter().enumerate().skip(first).take((view.h / LINE) as usize + 2) {
            let o = R::new(view.x + 4.0, view.y + 4.0 + n as f32 * LINE - y, view.w - 12.0, LINE);
            if n == l.sel {
                c.rrect(o.x, o.y, o.w, o.h, 8.0, theme::fill_hover().alpha(1.6));
            }
            let name = f.map(|i| self.s.fonts[i].as_str()).unwrap_or(draw::own_font(l.key != "font"));
            let on = if f.is_some() { now.eq_ignore_ascii_case(name) } else { now.is_empty() };
            c.text_in(name, name, o.x + 10.0, o.cy(), o.w - 44.0, 14.5, 400, theme::text());
            if on {
                c.icon(icon::CHECK, o.right() - 16.0, o.cy(), 14.0, theme::text(), 2.0);
            } else if f.is_none() {
                c.text("Hull's own", o.x, o.y, o.w - 10.0, o.h, &Text::new(11.5, theme::muted()).right());
            }
            if o.cy() > view.y && o.cy() < view.bottom() {
                over.push((o, Ctl::FontPick(n)));
            }
        }
        c.pop_clip();
        if total > view.h {
            let th = (view.h * view.h / total).max(28.0);
            let ty = view.y + 2.0 + (view.h - 4.0 - th) * (y / (total - view.h)).clamp(0.0, 1.0);
            c.rrect(view.right() - 6.0, ty, 3.0, th, 1.5, theme::fill_hover().alpha(2.4));
        }
        over.push((r, Ctl::FontList));
        self.hits.splice(0..0, over);
    }

    /// What the "i" under the pointer says, beside it.
    fn tooltip(&self, c: &mut Canvas, window: R) {
        let Some((i, say)) = self.tip.as_ref().filter(|_| self.s.list.is_none()) else { return };
        let t = Text::new(12.5, theme::text()).wrap();
        let most = 300.0;
        let w = (draw::measure(say, &t) + 2.0).min(most);
        let h = lines(say, &t, if w < most { 1e4 } else { most }) * 18.0;
        let (bw, bh) = (w + 24.0, h + 18.0);
        let x = (i.cx() - 24.0).min(window.right() - 12.0 - bw).max(window.x + 12.0);
        let y = if i.bottom() + 4.0 + bh <= window.bottom() - 8.0 { i.bottom() + 4.0 } else { i.y - 4.0 - bh };
        c.shadow(x, y, bw, bh, 9.0, 0.8);
        c.rrect(x, y, bw, bh, 9.0, theme::solid());
        c.rrect(x, y, bw, bh, 9.0, theme::fill_sel());
        c.rrect_line(x, y, bw, bh, 9.0, theme::border().alpha(1.5), 1.0);
        c.text(say, x + 12.0, y + 9.0, w + 2.0, h + 2.0, &t);
    }

    /// A command and its shortcut.
    fn key(&mut self, c: &mut Canvas, i: usize, y: f32) -> f32 {
        let cmd = &COMMANDS[i];
        let cy = y + 20.0;
        let tt = Text::new(13.5, theme::text());
        c.text(cmd.label, self.cx, y, self.cw - 220.0, 40.0, &tt);
        if model::changed(self.cfg, What::Key(i)) {
            self.mark(c, self.cx + draw::measure(cmd.label, &tt) + 6.0, cy, What::Key(i));
        }
        let r = R::new(self.cx + self.cw - 210.0, cy - 15.0, 210.0, 30.0);
        let ctl = Ctl::Key(i);
        let listening = self.s.recording == Some(cmd.id);
        let hot = self.hot(ctl);
        let note = self.s.key_note.as_ref().filter(|n| n.0 == cmd.id).map(|n| n.1.as_str());
        if listening {
            c.rrect(r.x, r.y, r.w, r.h, 9.0, theme::accent().alpha(0.16));
            c.rrect_line(r.x, r.y, r.w, r.h, 9.0, theme::accent(), 1.5);
            c.text(note.unwrap_or("Press the keys…"), r.x + 10.0, r.y, r.w - 20.0, r.h, &Text::new(12.0, theme::text()).w(500).right());
        } else {
            if hot {
                c.rrect(r.x, r.y, r.w, r.h, 9.0, theme::fill_hover());
            }
            let keys = commands::keys_of(self.cfg, cmd);
            if keys.is_empty() {
                let (say, col) = if hot { ("Add a shortcut", theme::text()) } else { ("None", theme::faint()) };
                c.text(note.unwrap_or(say), r.x, r.y, r.w - 10.0, r.h, &Text::new(12.0, col).right());
            }
            let mut x = r.right() - 8.0;
            for (n, k) in keys.iter().rev().enumerate() {
                if n > 0 {
                    x -= 10.0;
                }
                for part in commands::chord_parts(*k).iter().rev() {
                    x -= (draw::measure(part, &Text::new(11.0, theme::muted()).mono()) + 10.0).max(20.0);
                    c.kbd(part, x, cy);
                    x -= 3.0;
                }
            }
        }
        self.add(r, ctl);
        y + 40.0
    }

    /// What the control centre shows, page by page, and what it does not.
    fn controls(&mut self, c: &mut Canvas, y: f32) -> f32 {
        let chip = |id: &str, ic: &'static str| CONTROLS.iter().position(|k| k.id == id).map(|i| (CONTROLS[i].label.to_string(), ic, Ctl::Control(i)));
        let pages: Vec<&[String]> = self.cfg.controls.split(|e| e == config::PAGE).collect();
        let off: Vec<_> = CONTROLS.iter().filter(|k| !self.cfg.controls.iter().any(|e| config::entry_id(e) == k.id)).filter_map(|k| chip(k.id, icon::PLUS)).collect();
        let mut y = y;
        let many = pages.len() > 1;
        for (n, p) in pages.iter().enumerate() {
            let t = if many { format!("Page {}", n + 1) } else { "Shown".into() };
            y = self.group(c, &t, p.iter().filter_map(|e| chip(config::entry_id(e), icon::CLOSE)).collect(), y);
        }
        if !off.is_empty() {
            y = self.group(c, "Not shown", off, y);
        }
        y
    }

    fn group(&mut self, c: &mut Canvas, title: &str, chips: Vec<(String, &'static str, Ctl)>, y: f32) -> f32 {
        c.text(title, self.cx, y, self.cw, 24.0, &Text::new(13.0, theme::text_2()).w(600));
        self.chips(c, &chips, y + 28.0, None, true) + 20.0
    }

    // ------------------------------------------------------------------------------------------ the picture of the screen

    /// What can be added to the one that is chosen.
    fn adder(&mut self, c: &mut Canvas, y: f32) -> f32 {
        let to = if self.s.dock { "Add to the dock" } else { "Add to the top bar" };
        let off: Vec<_> = BAR_ITEMS.iter().filter(|b| self.cfg.zone_of(b.0).is_none()).map(|(id, label)| (label.to_string(), topbar::icon_of(id), Ctl::Add(id))).collect();
        let y = y + 12.0;
        if off.is_empty() {
            c.text("Everything is on the dock or the top bar.", self.cx, y, self.cw, 24.0, &Text::new(12.5, theme::muted()));
            return y + 26.0;
        }
        c.text(to, self.cx, y, self.cw, 24.0, &Text::new(13.0, theme::text_2()).w(600));
        self.chips(c, &off, y + 28.0, (!self.s.more).then_some(2), false)
    }

    fn screen(&mut self, c: &mut Canvas, y: f32) -> f32 {
        let side = self.cfg.dock_edge.vertical() || self.cfg.bar_edge.vertical();
        // Taller when one of them stands at a side.
        let h = if side { 300.0 } else { (self.cw * 0.34).clamp(184.0, 250.0) };
        let frame = R::new(self.cx, y, self.cw, h);
        let p = picture::picture(self.cfg, frame);
        c.rrect(frame.x, frame.y, frame.w, frame.h, 10.0, theme::stage().lerp(theme::accent(), 0.07));
        c.rrect_line(frame.x, frame.y, frame.w, frame.h, 10.0, theme::border().alpha(1.6), 1.0);
        self.strip(c, &p.bar, false);
        self.strip(c, &p.dock, true);
        // In the middle: what is under the pointer, or what to do.
        let drag = self.s.drag.as_ref().filter(|d| d.on);
        let say = match (drag, self.s.hover) {
            (Some(d), _) => match p.drop_at(d.at.0, d.at.1, d.item == "island") {
                Some(_) => model::item_label(d.item).to_string(),
                None if d.added => "Let go on the dock or the top bar".into(),
                None if frame.contains(d.at.0, d.at.1) => format!("Let go to take {} away", model::item_label(d.item)),
                None => "Let go to leave it where it was".into(),
            },
            (_, Some(Ctl::Item(id))) => model::item_label(id).into(),
            (_, Some(Ctl::Start)) => "Start button".into(),
            (_, Some(Ctl::Apps)) => "Your apps".into(),
            (_, Some(Ctl::Strip(true))) => "Dock".into(),
            (_, Some(Ctl::Strip(false))) => "Top bar".into(),
            _ => "Click an item to change it, or drag it somewhere else".into(),
        };
        c.text(&say, frame.x + 60.0, frame.cy() - 20.0, frame.w - 120.0, 40.0, &Text::new(13.0, theme::text_2()).center());
        // Where it would land.
        if let Some(g) = drag.and_then(|d| p.drop_at(d.at.0, d.at.1, d.item == "island")) {
            let upright = !(if g.zone > 2 { &p.dock } else { &p.bar }).edge.vertical();
            let r = if upright { R::new(g.x - 1.5, g.y - 15.0, 3.0, 30.0) } else { R::new(g.x - 15.0, g.y - 1.5, 30.0, 3.0) };
            c.rrect(r.x, r.y, r.w, r.h, 1.5, theme::accent().lerp(theme::text(), 0.2));
        }
        self.pic = Some(p);
        frame.bottom() + 4.0
    }

    fn strip(&mut self, c: &mut Canvas, s: &Strip, dock: bool) {
        let chosen = self.s.dock == dock;
        let hot = self.hot(Ctl::Strip(dock));
        let o = s.r.inset(-3.0);
        if s.tiles.is_empty() {
            c.rrect(s.r.x, s.r.y, s.r.w, s.r.h, 10.0, theme::fill());
            if !s.edge.vertical() {
                let t = if dock { "The dock is empty, so it is hidden" } else { "The top bar is empty, so it is hidden" };
                c.text(t, s.r.x, s.r.y, s.r.w, s.r.h, &Text::new(12.0, theme::muted()).center());
            }
        }
        if chosen || hot {
            c.rrect_line(o.x, o.y, o.w, o.h, 12.0, if chosen { theme::accent() } else { theme::text().alpha(0.35) }, if chosen { 1.5 } else { 1.0 });
        }
        for p in &s.pills {
            c.rrect(p.x, p.y, p.w, p.h, 10.0, theme::solid());
            c.rrect_line(p.x, p.y, p.w, p.h, 10.0, theme::border().alpha(1.4), 1.0);
        }
        for t in &s.tiles {
            let r = t.r;
            match t.part {
                Part::Item(z, i) => {
                    let Some(id) = BAR_ITEMS.iter().find(|b| b.0 == self.cfg.zone(z)[i]).map(|b| b.0) else { continue };
                    let on = self.s.selected == Some(id);
                    let away = self.s.drag.as_ref().is_some_and(|d| d.on && d.item == id);
                    let back = if on { theme::accent() } else if self.hot(Ctl::Item(id)) { theme::fill_hover().alpha(1.8) } else { theme::fill().alpha(1.5) };
                    let col = if on { theme::on_accent() } else { theme::text_2() };
                    let fade = if away { 0.3 } else { 1.0 };
                    c.rrect(r.x, r.y, r.w, r.h, 7.0, back.alpha(fade));
                    c.icon(topbar::icon_of(id), r.cx(), r.cy(), r.w * 0.56, col.alpha(fade), 1.6);
                    self.add(r, Ctl::Item(id));
                }
                Part::Start => {
                    if self.hot(Ctl::Start) {
                        c.rrect(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0, 8.0, theme::fill_hover().alpha(1.8));
                    }
                    match self.cfg.start_button.as_str() {
                        "hull" => c.app_mark(r),
                        "search" => c.icon(icon::SEARCH, r.cx(), r.cy(), r.w * 0.6, theme::text(), 1.8),
                        "image" => c.icon(icon::PERSON, r.cx(), r.cy(), r.w * 0.6, theme::text(), 1.8),
                        _ => c.icon(icon::WINDOWS, r.cx(), r.cy(), r.w * 0.6, theme::text(), 1.8),
                    }
                    self.add(r, Ctl::Start);
                }
                Part::Apps => {
                    if self.hot(Ctl::Apps) {
                        c.rrect(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0, 8.0, theme::fill_hover().alpha(1.8));
                    }
                    // Some apps: plain tiles, along the dock.
                    let k = s.tile;
                    for n in 0..3 {
                        let d = n as f32 * k + k * 0.5;
                        let (x, y) = if s.edge.vertical() { (r.cx(), r.y + d) } else { (r.x + d, r.cy()) };
                        let h = k * 0.36;
                        c.rrect(x - h, y - h, h * 2.0, h * 2.0, 5.0, theme::text_2().alpha(0.55));
                    }
                    self.add(r, Ctl::Apps);
                }
            }
        }
        self.hits.push((s.r, Ctl::Strip(dock)));
    }

    /// The item under the pointer while it is dragged.
    fn dragged(&self, c: &mut Canvas) {
        let Some(d) = self.s.drag.as_ref().filter(|d| d.on) else { return };
        let r = R::new(d.at.0 - 17.0, d.at.1 - 17.0, 34.0, 34.0);
        c.shadow(r.x, r.y, r.w, r.h, 9.0, 0.6);
        c.rrect(r.x, r.y, r.w, r.h, 9.0, theme::accent());
        c.icon(topbar::icon_of(d.item), r.cx(), r.cy(), 18.0, theme::on_accent(), 1.7);
    }
}
