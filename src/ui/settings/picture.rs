//! The small picture of the screen on the Layout page: where the dock, the top bar and everything on them are drawn, and
//! where an item dropped on it goes. Pure.

use crate::ui::config::{Config, Edge};
use crate::ui::draw::R;

/// What a tile stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    /// An item: its zone and place there (see `Config::zone`).
    Item(usize, usize),
    Start,
    Apps,
}

#[derive(Clone, Copy, Debug)]
pub struct Tile {
    pub r: R,
    pub part: Part,
}

/// A place an item can be dropped: before the `at`th item of `zone`.
#[derive(Clone, Copy, Debug)]
pub struct Gap {
    pub zone: usize,
    pub at: usize,
    pub x: f32,
    pub y: f32,
}

/// The dock or the top bar.
#[derive(Clone, Debug)]
pub struct Strip {
    pub edge: Edge,
    pub r: R,
    /// The islands (or the one bar) behind its tiles.
    pub pills: Vec<R>,
    pub tiles: Vec<Tile>,
    pub gaps: Vec<Gap>,
    pub tile: f32,
}

#[derive(Clone, Debug)]
pub struct Picture {
    pub frame: R,
    pub dock: Strip,
    pub bar: Strip,
}

const THICK: f32 = 36.0;
const EDGE: f32 = 8.0;
const PAD: f32 = 5.0;
const GAP: f32 = 4.0;

/// A run of tiles: what is on it, with the zones' gaps between them.
enum Bit {
    Gap(usize, usize),
    Tile(Part),
}

fn zone_bits(c: &Config, z: usize) -> Vec<Bit> {
    let n = c.zone(z).len();
    let mut v = Vec::new();
    for i in 0..n {
        v.push(Bit::Gap(z, i));
        v.push(Bit::Tile(Part::Item(z, i)));
    }
    v.push(Bit::Gap(z, n));
    v
}

/// How many tiles wide a part is.
fn units(p: Part) -> f32 {
    if p == Part::Apps { 3.0 } else { 1.0 }
}

fn strip(edge: Edge, r: R, groups: Vec<Vec<Bit>>, align: &str, one_bar: bool) -> Strip {
    let vertical = edge.vertical();
    let len = if vertical { r.h } else { r.w };
    let parts = |g: &Vec<Bit>| g.iter().filter_map(|b| if let Bit::Tile(p) = b { Some(*p) } else { None }).collect::<Vec<_>>();
    let all: Vec<Part> = groups.iter().flat_map(&parts).collect();
    let n: f32 = all.iter().map(|p| units(*p)).sum();
    // As big as fits: every tile, the space between them and between the groups.
    let between = 10.0;
    let full = groups.iter().filter(|g| !parts(g).is_empty()).count() as f32;
    let spare = (all.len() as f32 - full).max(0.0) * GAP + full * 2.0 * PAD + (full - 1.0).max(0.0) * between;
    let tile = ((len - spare) / n.max(1.0)).clamp(8.0, THICK - 2.0 * PAD);
    let size = |g: &Vec<Bit>| {
        let p = parts(g);
        if p.is_empty() { 0.0 } else { p.iter().map(|p| units(*p) * tile).sum::<f32>() + (p.len() - 1) as f32 * GAP + 2.0 * PAD }
    };
    let (a, b, z) = (size(&groups[0]), size(&groups[1]), size(&groups[2]));
    let lo = if a > 0.0 { a + between } else { 0.0 };
    let hi = len - b - if z > 0.0 { z + between } else { 0.0 };
    let mid = match align {
        "start" => lo,
        "end" => hi,
        _ => ((len - b) / 2.0).min(hi).max(lo),
    };
    let mut s = Strip { edge, r, pills: Vec::new(), tiles: Vec::new(), gaps: Vec::new(), tile };
    let cross = (THICK - tile) / 2.0;
    // Along the strip and across it, to the picture.
    let at = |u: f32, l: f32| if vertical { R::new(r.x + cross, r.y + u, tile, l) } else { R::new(r.x + u, r.y + cross, l, tile) };
    if one_bar && n > 0.0 {
        s.pills.push(r);
    }
    for (g, (from, w)) in groups.iter().zip([(0.0, a), (mid, b), (len - z, z)]) {
        if !one_bar && w > 0.0 {
            s.pills.push(if vertical { R::new(r.x, r.y + from, r.w, w) } else { R::new(r.x + from, r.y, w, r.h) });
        }
        let mut u = from + if w > 0.0 { PAD } else { 0.0 };
        let first = u;
        for bit in g {
            match bit {
                Bit::Gap(zone, i) => {
                    let g = (u - if u > first { GAP / 2.0 } else { 2.0 }).clamp(0.0, len);
                    s.gaps.push(Gap { zone: *zone, at: *i, x: if vertical { r.cx() } else { r.x + g }, y: if vertical { r.y + g } else { r.cy() } });
                }
                Bit::Tile(p) => {
                    let l = units(*p) * tile;
                    s.tiles.push(Tile { r: at(u, l), part: *p });
                    u += l + GAP;
                }
            }
        }
    }
    s
}

pub fn picture(c: &Config, frame: R) -> Picture {
    let side = |e: Edge, other: Edge| {
        let f = frame.inset(EDGE);
        match e {
            Edge::Top => R::new(f.x, f.y, f.w, THICK),
            Edge::Bottom => R::new(f.x, f.bottom() - THICK, f.w, THICK),
            // Clear of the other one, when that runs along the top or the bottom.
            Edge::Left | Edge::Right => {
                let top = if other == Edge::Top { THICK + EDGE } else { 0.0 };
                let end = if other == Edge::Bottom { THICK + EDGE } else { 0.0 };
                R::new(if e == Edge::Left { f.x } else { f.right() - THICK }, f.y + top, THICK, f.h - top - end)
            }
        }
    };
    let mut main = zone_bits(c, 3);
    if c.start_button != "none" {
        main.push(Bit::Tile(Part::Start));
    }
    if c.dock_apps {
        main.push(Bit::Tile(Part::Apps));
    }
    main.extend(zone_bits(c, 4));
    Picture {
        frame,
        dock: strip(c.dock_edge, side(c.dock_edge, c.bar_edge), vec![zone_bits(c, 5), main, zone_bits(c, 6)], &c.dock_align, c.dock_is_bar()),
        bar: strip(c.bar_edge, side(c.bar_edge, c.dock_edge), vec![zone_bits(c, 0), zone_bits(c, 1), zone_bits(c, 2)], "center", c.bar_is_bar()),
    }
}

impl Picture {
    /// Where an item let go at `(x, y)` lands: the nearest place on the strip there; None when it is on neither.
    /// `bar_only`: the island, which belongs to the top bar.
    pub fn drop_at(&self, x: f32, y: f32, bar_only: bool) -> Option<Gap> {
        let on = |s: &Strip| s.r.inset(-12.0).contains(x, y);
        let s = if on(&self.bar) {
            &self.bar
        } else if on(&self.dock) && !bar_only {
            &self.dock
        } else {
            return None;
        };
        let d = |g: &Gap| if s.edge.vertical() { (g.y - y).abs() } else { (g.x - x).abs() };
        s.gaps.iter().min_by(|a, b| d(a).total_cmp(&d(b))).copied()
    }
}

/// Puts `item` in a gap. Its own old place is taken out first, so a later gap of the same zone moves down by one. Pure.
pub fn place(c: &mut Config, item: &str, g: Gap) {
    let was = c.zone(g.zone).iter().position(|i| i == item);
    let at = if was.is_some_and(|w| w < g.at) { g.at - 1 } else { g.at };
    c.place_item(item, Some((g.zone, at)));
}

#[cfg(test)]
mod tests {
    use super::*;

    const F: R = R { x: 100.0, y: 50.0, w: 600.0, h: 230.0 };

    #[test]
    fn everything_fits_inside() {
        let mut c = Config::default();
        // Every item on one zone, on each edge in turn.
        for (e, z) in [(Edge::Bottom, 6), (Edge::Left, 4), (Edge::Right, 5), (Edge::Top, 3)] {
            c.set_edge(true, e);
            for i in crate::ui::config::BAR_ITEMS.iter().filter(|i| i.0 != "island") {
                c.place_item(i.0, Some((z, usize::MAX)));
            }
            let p = picture(&c, F);
            assert_eq!(p.dock.tiles.len(), 29, "27 items, the start button and the apps");
            if e.vertical() {
                continue; // Smallest tiles: it may run over, along its edge only.
            }
            for t in &p.dock.tiles {
                assert!(t.r.x >= F.x && t.r.right() <= F.right() + 0.5 && t.r.y >= F.y && t.r.bottom() <= F.bottom(), "{e:?} {:?}", t.r);
            }
        }
    }

    #[test]
    fn dropped_where_it_is_let_go() {
        let mut c = Config::default();
        c.right = vec!["tray".into(), "status".into(), "bell".into()];
        let p = picture(&c, F);
        // Before the first of the right part.
        let first = p.bar.tiles.iter().find(|t| t.part == Part::Item(2, 0)).unwrap().r;
        let g = p.drop_at(first.x + 1.0, first.cy(), false).unwrap();
        assert_eq!((g.zone, g.at), (2, 0));
        // From the first place to after the last: it ends last, the rest keep their order.
        let last = p.bar.tiles.iter().find(|t| t.part == Part::Item(2, 2)).unwrap().r;
        let g = p.drop_at(last.right() - 1.0, last.cy(), false).unwrap();
        place(&mut c, "tray", g);
        assert_eq!(c.right, ["status", "bell", "tray"]);
        // The middle of the screen is neither.
        assert!(p.drop_at(F.cx(), F.cy(), false).is_none());
        // The island stays on the top bar.
        let d = p.dock.r;
        assert!(p.drop_at(d.cx(), d.cy(), true).is_none());
        assert!(p.drop_at(d.cx(), d.cy(), false).is_some());
    }

    #[test]
    fn an_empty_zone_can_be_dropped_on() {
        let mut c = Config::default();
        (c.left, c.center, c.right) = (vec![], vec![], vec![]);
        let p = picture(&c, F);
        assert!(p.bar.tiles.is_empty() && p.bar.pills.is_empty());
        let zones: Vec<usize> = [p.bar.r.x + 5.0, p.bar.r.cx(), p.bar.r.right() - 5.0].iter().map(|x| p.drop_at(*x, p.bar.r.cy(), false).unwrap().zone).collect();
        assert_eq!(zones, [0, 1, 2]);
    }
}
