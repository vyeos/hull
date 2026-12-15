//! Tries the Settings window out, inside Hull.

use super::*;

/// Uses the window as a person would (presses, drags and keys, drawn after each) and says what did not do what it should.
/// Only with a settings file of its own (`--shots <folder> use-settings`, with APPDATA pointing at a folder for tests).
pub fn try_out() -> Vec<String> {
    if !config::path().to_string_lossy().contains("hull-test") {
        return vec!["not run: the settings file is a real one".into()];
    }
    let mut bad = Vec::new();
    let draw = || {
        with_app(view::render);
        with_app(view::render);
    };
    let place = |c: Ctl| with(|s| s.hits.iter().find(|h| h.1 == c).map(|h| (h.0.cx(), h.0.cy()))).flatten();
    let hwnd = with_app(|a| a.settings.hwnd).unwrap_or_default();
    let mut check = |what: &str, ok: bool| {
        if !ok {
            bad.push(what.to_string());
        }
    };
    let click = |c: Ctl| {
        draw();
        let Some((x, y)) = place(c) else { return false };
        press(hwnd, x, y);
        draw();
        release(x, y);
        draw();
        true
    };
    let drag = |c: Ctl, to: (f32, f32)| {
        draw();
        let Some((x, y)) = place(c) else { return false };
        press(hwnd, x, y);
        for i in 1..=4 {
            moved(x + (to.0 - x) * i as f32 / 4.0, y + (to.1 - y) * i as f32 / 4.0);
            draw();
        }
        release(to.0, to.1);
        draw();
        true
    };
    config::update(|c| *c = Config::default());
    crate::ui::apply_config(&config::get(), false);
    with(|s| s.started = model::at_start(&Config::default()));
    open_at("dock");
    let get = config::get;

    check("a switch", click(Ctl::Toggle("dock_auto_hide")) && get().dock_auto_hide);
    check("its row for the delay appears", place(Ctl::Seg("dock_delay", 2)).is_some());
    check("undo", click(Ctl::Undo) && !get().dock_auto_hide && !can_undo());
    check("a choice", click(Ctl::Seg("dock_align", 2)) && get().dock_align == "end");
    check("its mark puts it back", click(Ctl::Reset(What::Setting("dock_align"))) && get().dock_align == "center");
    check("the pointer on an \"i\" explains, a click does nothing", {
        draw();
        let i = Ctl::Info(What::Setting("dock_align"));
        let (x, y) = place(i).unwrap_or_default();
        moved(x, y);
        draw();
        let before = get();
        with(|s| s.hover) == Some(Some(i)) && click(i) && get() == before
    });

    // In the picture: chosen, dragged to the dock, along it, away; added from below.
    with(|s| s.scroll = 0.0);
    check("an item is chosen", click(Ctl::Item("bell")) && with(|s| s.selected) == Some(Some("bell")) && place(Ctl::Host("bell", 0)).is_some());
    let dock_end = with(|s| s.pic.as_ref().map(|p| (p.dock.r.right() - 6.0, p.dock.r.cy()))).flatten().unwrap_or_default();
    check("dragged to the dock's far end", drag(Ctl::Item("bell"), dock_end) && get().dock_far_right == ["bell"]);
    check("and the dock's settings show", with(|s| s.dock) == Some(true));
    let mid = with(|s| s.pic.as_ref().map(|p| (p.frame.cx(), p.frame.cy()))).flatten().unwrap_or_default();
    check("let go in the middle: taken away", drag(Ctl::Item("bell"), mid) && get().zone_of("bell").is_none());
    check("that is undone", click(Ctl::Undo) && get().dock_far_right == ["bell"]);
    check("added with a click", click(Ctl::Add("wifi")) && get().zone_of("wifi") == Some(4));
    check("added by dragging", drag(Ctl::Add("bluetooth"), dock_end) && get().zone_of("bluetooth") == Some(6));
    check("dragged out and let go elsewhere: nothing", drag(Ctl::Add("search"), mid) && get().zone_of("search").is_none());
    let island = get().zone_of("island");
    check("the island does not go to the dock", drag(Ctl::Item("island"), dock_end) && get().zone_of("island") != Some(6));
    if get().zone_of("island") != island {
        undo();
    }

    // Colours.
    open_at("look");
    check("a theme", click(Ctl::Look(1)) && get().accent == LOOKS[1].accent && get().font == LOOKS[1].font);
    with(|s| s.scroll = 300.0);
    check("a picker opens", click(Ctl::Colour("accent")) && place(Ctl::Hue("accent")).is_some());
    let was = get().accent;
    let sv = with(|s| s.hits.iter().find(|h| h.1 == Ctl::Sv("accent")).map(|h| h.0)).flatten().unwrap_or_default();
    check("dragged to the corner: black", drag(Ctl::Sv("accent"), (sv.x - 20.0, sv.bottom() + 20.0)) && get().accent == 0);
    check("one undo for the whole drag", click(Ctl::Undo) && get().accent == was);
    check("a preset", click(Ctl::Preset("accent", 3)) && get().accent == ACCENTS[3]);
    check("a typed colour", {
        let ok = click(Ctl::Field("accent"));
        edit(|v| v.push_str("#b4340f"));
        enter();
        ok && get().accent == 0xb4340f
    });
    check("a typed nothing changes nothing", {
        let ok = click(Ctl::Field("accent"));
        edit(|v| v.push_str("red"));
        enter();
        ok && get().accent == 0xb4340f
    });
    open_at("look");
    with(|s| s.scroll = 300.0);
    let font = || get().font;
    let list = || with(|s| s.list.as_ref().map(|l| (l.sel, l.scroll))).flatten();
    check("the fonts open, at the one in use", click(Ctl::Fonts("font")) && list().is_some_and(|l| l.0 > 0));
    check("a font by its first letters", {
        edit(|v| v.push_str("palatino lin"));
        draw();
        enter();
        draw();
        font() == "Palatino Linotype" && list().is_none()
    });
    check("down and enter take another", {
        click(Ctl::Fonts("font"));
        let n = list().unwrap_or_default().0;
        font_step(1);
        draw();
        let on = list().is_some_and(|l| l.0 == n + 1);
        enter();
        on && font() != "Palatino Linotype"
    });
    check("a click on one takes it", {
        click(Ctl::Fonts("font"));
        edit(|v| v.push_str("cambria"));
        click(Ctl::FontPick(0)) && font() == "Cambria" && list().is_none()
    });
    check("it scrolls, to the end and no further", {
        click(Ctl::Fonts("font"));
        with(|s| s.list.as_mut().map(|l| l.scroll = 1e6));
        draw();
        let (n, shown) = with(|s| (s.fonts.len(), s.hits.iter().any(|h| h.1 == Ctl::FontPick(s.fonts.len())))).unwrap_or_default();
        n > 20 && shown && list().is_some_and(|l| l.1 < n as f32 * 40.0)
    });
    check("the first one is Hull's own", {
        with(|s| s.list.as_mut().map(|l| l.scroll = 0.0));
        click(Ctl::FontPick(0)) && font().is_empty()
    });
    check("a press elsewhere closes it and changes nothing", {
        click(Ctl::Fonts("font"));
        click(Ctl::Fonts("font")) && list().is_none() && font().is_empty()
    });
    check("reset page", click(Ctl::ResetPage) && !model::page_changed(&get(), model::P_LOOK) && place(Ctl::ResetPage).is_none());

    // The search, and the keyboard.
    act(Ctl::Search);
    edit(|v| v.push_str("pop-ups"));
    draw();
    check("the search finds it", place(Ctl::Toggle("take_osd")).is_some());
    enter();
    draw();
    check("enter goes to what it found", with(|s| s.focus) == Some(Some(Ctl::Go(model::P_SYSTEM, None))));
    key(0x28);
    check("down goes to the switch", with(|s| s.focus) == Some(Some(Ctl::Toggle("take_osd"))));
    key(0x20);
    with(|s| s.swallow = false);
    draw();
    check("space turns it off, and a restart is offered", !get().take_osd && place(Ctl::Restart).is_some());
    key(0x2E);
    draw();
    check("delete puts it back, and it is not", get().take_osd && place(Ctl::Restart).is_none());
    key(0x1B);
    draw();
    check("esc leaves the search", with(|s| s.query.is_empty() && s.pres.open) == Some(true));
    open_at("notifications");
    draw();
    focus(Ctl::Seg("note_pos", 0));
    key(0x27);
    check("right takes the next choice", get().note_pos == "top-right" && with(|s| s.focus) == Some(Some(Ctl::Seg("note_pos", 1))));
    // Tab goes through every control of a page and comes round, scrolled to each.
    open_at("dock");
    draw();
    let n = with(|s| s.stops.len()).unwrap_or(0);
    let mut seen = Vec::new();
    for _ in 0..n {
        key(0x09);
        draw();
        let f = with(|s| s.focus).flatten();
        let shown = f.is_some_and(|f| with(|s| s.hits.iter().any(|h| h.1 == f)) == Some(true));
        check(&format!("tab: {f:?} can be seen"), shown);
        seen.push(f);
    }
    check("tab reaches everything once", n > 25 && seen.iter().enumerate().all(|(i, f)| !seen[..i].contains(f)));
    let n = with(|s| s.stops.len()).unwrap_or(0);
    check("controls", {
        open_at("control");
        let i = CONTROLS.iter().position(|c| c.id == "wifi").unwrap_or(0);
        let off = click(Ctl::Control(i)) && !get().controls.iter().any(|c| c.starts_with("wifi"));
        off && click(Ctl::Control(i)) && get().controls.last().is_some_and(|c| c == "wifi")
    });
    check("there were controls", n > 0);

    // Resized, as if the pointer had come from somewhere else: by its right bottom corner, then by its left edge.
    let window = || with_app(|a| (a.settings.s.origin, a.settings.s.size, a.settings.surf.scale)).unwrap_or_default();
    let (origin, size, k) = window();
    let p = pointer();
    resize_to(Sizing { edges: (1, 1), from: (p.0 + (100.0 * k) as i32, p.1 + (60.0 * k) as i32), origin, size });
    let (o, s2, _) = window();
    check("smaller by its corner, in its place", o == origin && (s2.0 - size.0 + 100.0).abs() < 2.0 && (s2.1 - size.1 + 60.0).abs() < 2.0);
    resize_to(Sizing { edges: (-1, 0), from: (p.0 + (40.0 * k) as i32, p.1), origin, size: s2 });
    let (o, s3, _) = window();
    let right = |o: (i32, i32), s: (f32, f32)| o.0 as f32 / k + s.0;
    check("wider by its left edge, the right one stays", s3.0 > s2.0 + 38.0 && (right(o, s3) - right(origin, s2)).abs() < 2.0);

    // What is under the window goes where it goes: moved by Windows (dragged by its title), drawn again, resized, hidden.
    use crate::ui::material::{self, Material};
    material::plain(false);
    for m in [Material::Mica, Material::MicaAlt, Material::Acrylic] {
        config::update(|c| c.material = m);
        crate::ui::apply_config(&config::get(), false);
        draw();
        let together = || material::sheet_of(hwnd).is_some_and(|s| gdi::visible(s) && gdi::window_rect(s) == gdi::window_rect(hwnd));
        check(&format!("{m:?}: it is under the window"), together());
        let r = gdi::window_rect(hwnd);
        for i in 1..=5 {
            unsafe {
                let _ = SetWindowPos(hwnd, None, r.left + i * 31, r.top + i * 17, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
            check(&format!("{m:?}: moved {i}, it came along"), together());
        }
        draw();
        let moved = gdi::window_rect(hwnd);
        check(&format!("{m:?}: drawn where it was moved to"), together() && moved.left == r.left + 155 && moved.top == r.top + 85);
        let (origin, size, _) = window();
        let p = pointer();
        resize_to(Sizing { edges: (1, 1), from: (p.0 + 50, p.1 + 30), origin, size });
        draw();
        check(&format!("{m:?}: resized, it fits"), together() && gdi::window_rect(hwnd).right < moved.right);
        // As Windows does with the windows of another virtual desktop.
        let cloak = |on: bool| {
            let on: windows::core::BOOL = on.into();
            unsafe {
                use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
                let _ = DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, &on as *const _ as *const _, 4);
                let until = std::time::Instant::now() + std::time::Duration::from_millis(300);
                let mut m = MSG::default();
                while std::time::Instant::now() < until {
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&m);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        };
        cloak(true);
        check(&format!("{m:?}: gone with it to another desktop"), material::sheet_of(hwnd).is_some_and(|s| !gdi::visible(s)));
        cloak(false);
        check(&format!("{m:?}: back with it"), together());
    }
    config::update(|c| c.material = Material::Solid);
    crate::ui::apply_config(&config::get(), false);
    draw();
    check("solid has nothing under it", material::sheet_of(hwnd).is_none());
    material::plain(true);
    act(Ctl::Close);
    bad
}
