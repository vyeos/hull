//! Going from one control of a panel to the next with the keyboard: Tab in reading order, the arrows to what is nearest that
//! way. Works on the places a panel drew its controls at. Pure.

use super::draw::R;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Go {
    First,
    Last,
    Next,
    Prev,
    Left,
    Right,
    Up,
    Down,
}

impl Go {
    /// What a key asks for (a virtual key code).
    pub fn of(vk: u32, shift: bool) -> Option<Go> {
        Some(match vk {
            0x09 if shift => Go::Prev,
            0x09 => Go::Next,
            0x24 => Go::First,
            0x23 => Go::Last,
            0x25 => Go::Left,
            0x26 => Go::Up,
            0x27 => Go::Right,
            0x28 => Go::Down,
            _ => return None,
        })
    }
}

/// The controls in reading order, each once. (A switch inside a tile is on one line with it.)
fn in_order<T: Copy + PartialEq>(hits: &[(R, T)]) -> Vec<(R, T)> {
    let mut v: Vec<(R, T)> = Vec::new();
    for h in hits {
        if !v.iter().any(|x| x.1 == h.1) {
            v.push(*h);
        }
    }
    v.sort_by_key(|(r, _)| ((r.cy() / 24.0) as i32, r.x as i32));
    v
}

/// The control after `now` (None, or one that is no longer there: none yet). Tab goes round; an arrow with nothing that way
/// gives None.
pub fn step<T: Copy + PartialEq>(hits: &[(R, T)], now: Option<T>, go: Go) -> Option<T> {
    let all = in_order(hits);
    let at = now.and_then(|n| all.iter().position(|h| h.1 == n));
    let Some(at) = at else {
        return if matches!(go, Go::Last | Go::Prev | Go::Up) { all.last() } else { all.first() }.map(|h| h.1);
    };
    let r = all[at].0;
    // How far apart two stretches are (0: they overlap).
    let apart = |a: (f32, f32), b: (f32, f32)| (b.0 - a.1).max(a.0 - b.1).max(0.0);
    let nearest = |sideways: bool, sign: f32| {
        let along = |x: R| if sideways { (x.x, x.right()) } else { (x.y, x.bottom()) };
        let across = |x: R| if sideways { (x.y, x.bottom()) } else { (x.x, x.right()) };
        let mid = |s: (f32, f32)| (s.0 + s.1) / 2.0;
        all.iter()
            .enumerate()
            .filter(|(i, h)| *i != at && (mid(along(h.0)) - mid(along(r))) * sign > 4.0)
            // Left and right stay on the line.
            .filter(|(_, h)| !sideways || apart(across(r), across(h.0)) == 0.0)
            .map(|(_, h)| (apart(along(r), along(h.0)) + apart(across(r), across(h.0)) * 3.0 + (mid(along(h.0)) - mid(along(r))).abs() * 0.1 + (mid(across(h.0)) - mid(across(r))).abs() * 0.2, h.1))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|h| h.1)
    };
    match go {
        Go::First => all.first().map(|h| h.1),
        Go::Last => all.last().map(|h| h.1),
        Go::Next => Some(all[(at + 1) % all.len()].1),
        Go::Prev => Some(all[(at + all.len() - 1) % all.len()].1),
        Go::Left => nearest(true, -1.0),
        Go::Right => nearest(true, 1.0),
        Go::Up => nearest(false, -1.0),
        Go::Down => nearest(false, 1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two tiles beside each other (the first with a switch in it), a slider below, two buttons at the foot's right.
    fn panel() -> Vec<(R, &'static str)> {
        vec![
            (R::new(9.0, 10.0, 34.0, 34.0), "switch"),
            (R::new(0.0, 0.0, 150.0, 54.0), "wifi"),
            (R::new(158.0, 0.0, 150.0, 54.0), "bluetooth"),
            (R::new(0.0, 62.0, 308.0, 40.0), "volume"),
            (R::new(240.0, 120.0, 32.0, 32.0), "settings"),
            (R::new(276.0, 120.0, 32.0, 32.0), "power"),
            (R::new(276.0, 120.0, 32.0, 32.0), "power"),
        ]
    }

    #[test]
    fn tab_reaches_everything_once_and_goes_round() {
        let p = panel();
        let mut now = None;
        let mut seen = Vec::new();
        for _ in 0..6 {
            now = step(&p, now, Go::Next);
            seen.push(now.unwrap());
        }
        assert_eq!(seen, ["wifi", "switch", "bluetooth", "volume", "settings", "power"]);
        assert_eq!(step(&p, now, Go::Next), Some("wifi"));
        assert_eq!(step(&p, Some("wifi"), Go::Prev), Some("power"));
    }

    #[test]
    fn arrows_go_to_what_is_there() {
        let p = panel();
        let go = |from, g| step(&p, Some(from), g);
        assert_eq!(go("wifi", Go::Right), Some("bluetooth"));
        assert_eq!(go("bluetooth", Go::Left), Some("wifi"));
        assert_eq!(go("wifi", Go::Down), Some("volume"));
        assert_eq!(go("volume", Go::Down), Some("settings"));
        assert_eq!(go("power", Go::Up), Some("volume"));
        assert_eq!(go("bluetooth", Go::Right), None, "the end of the line");
        assert_eq!(go("power", Go::Down), None);
        assert_eq!(go("settings", Go::Left), None, "not up to another line");
        // One that is gone: from the start.
        assert_eq!(go("hotspot", Go::Down), Some("wifi"));
        assert_eq!(step::<&str>(&[], None, Go::Next), None);
    }
}
