//! Themes: whole looks, ten of them. Each sets the backdrop (background and foreground), the accent, the fonts, how round
//! corners are and how much of the wallpaper shows through, together. Anything can be changed afterwards; nothing remembers
//! which theme it was, a theme is "on" when everything it sets is as it sets it.
//!
//! How they are made, so that a new one fits: greys, borders and fills are mixed from the backdrop's two colours, so each
//! has a little of the theme's own colour in it and none is a pure grey; one accent, calm enough to be on screen all day; a
//! face of its own only where that is what the theme is about.
//!
//! Fonts are ones Windows 11 comes with; one that is missing falls back to the usual one (`draw::own_font`).

use super::config::Config;

pub struct Look {
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    pub background: u32,
    pub foreground: u32,
    pub accent: u32,
    pub font: &'static str,
    pub mono: &'static str,
    /// "sharp", "soft" or "round".
    pub corners: &'static str,
    /// How much of the wallpaper shows through (0 to 100).
    pub glass: u32,
    /// Its colours are the wallpaper's; those above are for when there is none.
    pub wallpaper: bool,
}

/// Its colours, fonts, corners and glass, in the order they are listed.
const fn look(id: &'static str, name: &'static str, about: &'static str, colours: [u32; 3], fonts: [&'static str; 2], corners: &'static str, glass: u32) -> Look {
    let [background, foreground, accent] = colours;
    let [font, mono] = fonts;
    Look { id, name, about, background, foreground, accent, font, mono, corners, glass, wallpaper: false }
}

pub const LOOKS: [Look; 10] = [
    look("studio", "Studio", "Hull as it comes: graphite and indigo, quiet.", [0x141417, 0xfafafa, 0x7c8cff], ["", ""], "soft", 0),
    Look {
        wallpaper: true,
        ..look("wallpaper", "Wallpaper", "The colours of your wallpaper, behind frosted glass. Change the picture and Hull follows.", [0x141417, 0xfafafa, 0x7c8cff], ["", ""], "round", 45)
    },
    look("harbour", "Harbour", "Deep water before dawn, with a cold light on it.", [0x0c1821, 0xdfebf1, 0x62c6e3], ["", "Cascadia Code"], "soft", 30),
    look("nocturne", "Nocturne", "A violet night, round and a little see-through.", [0x16141f, 0xebe8f5, 0xb7a1ff], ["Segoe UI Variable Display", "Cascadia Mono"], "round", 35),
    look("ember", "Ember", "Charcoal with the last of the fire in it.", [0x1a1614, 0xf4eae2, 0xf0955f], ["", "Consolas"], "round", 0),
    look("phosphor", "Phosphor", "A green terminal, square and solid.", [0x0b0f0c, 0xc6e8cd, 0x63dc8c], ["Cascadia Mono", "Cascadia Mono"], "sharp", 0),
    look("monolith", "Monolith", "Black and white, nothing else.", [0x000000, 0xf4f4f4, 0xffffff], ["Bahnschrift", "Consolas"], "sharp", 0),
    look("porcelain", "Porcelain", "Clean and light, with a clear blue.", [0xf7f8fa, 0x1b1e25, 0x2c67e0], ["", ""], "soft", 30),
    look("broadsheet", "Broadsheet", "Newsprint and ink, set in a book face.", [0xf5f0e6, 0x231f1a, 0xa63a1e], ["Sitka Text", "Consolas"], "sharp", 0),
    look("sorbet", "Sorbet", "Pale rose and berry, soft all over.", [0xfcf2f3, 0x35212b, 0xbe3a68], ["Segoe UI Variable Display", "Cascadia Code"], "round", 30),
];

/// Backdrops: only the background and foreground, for any theme.
pub const BACKDROPS: [(&str, u32, u32); 6] = [
    ("Ink", 0x141417, 0xfafafa),
    ("Slate", 0x1c1c1e, 0xf2f2f7),
    ("Midnight", 0x10152a, 0xe6e9f5),
    ("Void", 0x000000, 0xffffff),
    ("Paper", 0xf7f3ea, 0x24201a),
    ("Snow", 0xf4f4f5, 0x18181b),
];

pub const CORNERS: [(&str, &str); 3] = [("sharp", "Sharp"), ("soft", "Soft"), ("round", "Round")];

/// How much corners are scaled for each choice.
pub fn corner_scale(c: &str) -> f32 {
    match c {
        "sharp" => 0.22,
        "round" => 1.45,
        _ => 1.0,
    }
}

pub fn apply(c: &mut Config, l: &Look) {
    c.background = l.background;
    c.foreground = l.foreground;
    c.accent = l.accent;
    c.font = l.font.into();
    c.mono_font = l.mono.into();
    c.corners = l.corners.into();
    (c.glass, c.wallpaper_colours) = (l.glass, l.wallpaper);
}

/// Background, foreground and accent as they would be drawn: the wallpaper's own for the one that takes them.
pub fn colours(l: &Look) -> (u32, u32, u32) {
    let mut c = Config::default();
    apply(&mut c, l);
    super::config::colours(&c)
}

/// The theme that is on, if any.
pub fn current(c: &Config) -> Option<&'static Look> {
    LOOKS.iter().find(|l| {
        let mut x = c.clone();
        apply(&mut x, l);
        x == *c
    })
}

pub fn find(name: &str) -> Option<&'static Look> {
    LOOKS.iter().find(|l| l.id.eq_ignore_ascii_case(name) || l.name.eq_ignore_ascii_case(name))
}

/// The one after the one that is on.
pub fn next(c: &Config) -> &'static Look {
    let i = current(c).and_then(|l| LOOKS.iter().position(|x| x.id == l.id)).map(|i| i + 1).unwrap_or(0);
    &LOOKS[i % LOOKS.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(c: u32) -> f64 {
        let ch = |s: u32| {
            let v = ((c >> s) & 255) as f64 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
    }
    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn no_more_than_ten() {
        assert!(LOOKS.len() <= 10);
        // Some of each, and names are not used twice.
        let light = LOOKS.iter().filter(|l| lum(l.background) > 0.5).count();
        assert!(light >= 3 && LOOKS.len() - light >= 3);
        let mut seen = std::collections::HashSet::new();
        assert!(LOOKS.iter().all(|l| seen.insert(l.id) && seen.insert(l.name)));
    }

    #[test]
    fn every_theme_reads_and_is_its_own() {
        for l in &LOOKS {
            assert!(contrast(l.background, l.foreground) > 10.0, "{}: text", l.name);
            assert!(contrast(l.background, l.accent) > 4.0, "{}: accent {:.1}", l.name, contrast(l.background, l.accent));
            let mut c = Config::default();
            apply(&mut c, l);
            assert_eq!(current(&c).map(|x| x.id), Some(l.id));
        }
        assert_eq!(current(&Config::default()).map(|l| l.id), Some("studio"));
        let mut c = Config::default();
        assert_eq!(next(&c).id, "wallpaper");
        c.accent = 1;
        assert!(current(&c).is_none() && next(&c).id == "studio");
    }
}
