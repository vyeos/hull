//! Themes: whole looks. Each sets the backdrop (background and foreground), the accent, the fonts, how round corners are
//! and what panels are made of, together. Anything can be changed afterwards; nothing remembers which theme it was, a theme
//! is "on" when everything it sets is as it sets it.
//!
//! Fonts are ones Windows 11 comes with; one that is missing falls back to Segoe UI Variable or Cascadia Mono.

use super::config::Config;
use super::material::Material;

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
    pub material: Material,
}

#[allow(clippy::too_many_arguments)]
const fn look(id: &'static str, name: &'static str, about: &'static str, background: u32, foreground: u32, accent: u32, font: &'static str, mono: &'static str, corners: &'static str, material: Material) -> Look {
    Look { id, name, about, background, foreground, accent, font, mono, corners, material }
}

pub const LOOKS: [Look; 9] = [
    look("studio", "Studio", "Hull as it comes: near-black, indigo, quiet.", 0x141417, 0xfafafa, 0x7c8cff, "", "", "soft", Material::Mica),
    look("harbour", "Harbour", "Deep sea blue with a teal light.", 0x0b1a24, 0xe3f1f4, 0x2dd4bf, "Bahnschrift", "Cascadia Code", "soft", Material::Acrylic),
    look("ember", "Ember", "Warm and dark, set in a book face.", 0x1d1512, 0xf7eadf, 0xff8a4c, "Cambria", "Consolas", "round", Material::MicaAlt),
    look("nocturne", "Nocturne", "Violet night, very round.", 0x181226, 0xeee8fb, 0xb794f6, "Segoe UI Variable Display", "Cascadia Mono", "round", Material::Acrylic),
    look("phosphor", "Phosphor", "A green terminal, square and solid.", 0x070b08, 0xc9f5cf, 0x4ade80, "Cascadia Mono", "Cascadia Mono", "sharp", Material::Solid),
    look("monolith", "Monolith", "Black and white, nothing else.", 0x000000, 0xffffff, 0xe4e4e7, "Bahnschrift", "Consolas", "sharp", Material::Solid),
    look("broadsheet", "Broadsheet", "Newsprint and ink, with square corners.", 0xf5f0e6, 0x24201a, 0xb4340f, "Palatino Linotype", "Courier New", "sharp", Material::Solid),
    look("orchard", "Orchard", "Pale sage and leaf green.", 0xeaf1e4, 0x1d2a1b, 0x3b7a3a, "Sitka Text", "Cascadia Mono", "soft", Material::MicaAlt),
    look("sorbet", "Sorbet", "Light, pink and soft all over.", 0xfff1f5, 0x3d1a2b, 0xdb2777, "Trebuchet MS", "Cascadia Code", "round", Material::Mica),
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
    c.material = l.material;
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
        assert_eq!(next(&c).id, "harbour");
        c.accent = 1;
        assert!(current(&c).is_none() && next(&c).id == "studio");
    }
}
