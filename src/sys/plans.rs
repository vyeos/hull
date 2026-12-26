//! What there is to do and when: the to-do list and appointments made in Hull, and calendars of other programs that are only
//! read (`ics`), from a file or an https address the user gave.
//!
//! `%LOCALAPPDATA%\Hull\plans.json` has the first two, in plain JSON. A file that cannot be read is put aside, not written
//! over.

use std::path::{Path, PathBuf};

use super::ics::{self, Event};
use super::when::{DAY, from_stamp, stamp};
use super::{web, zones};
use crate::cli::json::J;

#[derive(Clone, Debug, PartialEq)]
pub struct Todo {
    pub text: String,
    pub done: bool,
}

/// An appointment made here.
#[derive(Clone, Debug, PartialEq)]
pub struct Own {
    pub title: String,
    pub start: i64,
    /// Minutes; 0: all day.
    pub length: i64,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Plans {
    pub todos: Vec<Todo>,
    pub own: Vec<Own>,
}

impl Plans {
    /// How many things are still to do.
    pub fn left(&self) -> usize {
        self.todos.iter().filter(|t| !t.done).count()
    }

    fn to_json(&self) -> J {
        J::obj([
            ("todos", J::A(self.todos.iter().map(|t| J::obj([("text", J::s(&t.text)), ("done", J::B(t.done))])).collect())),
            ("events", J::A(self.own.iter().map(|e| J::obj([("title", J::s(&e.title)), ("start", J::s(stamp(e.start))), ("minutes", J::N(e.length as f64))])).collect())),
        ])
    }

    fn from_json(j: &J) -> Plans {
        let of = |k: &str| j.get(k).map(J::list).unwrap_or(&[]);
        Plans {
            todos: of("todos").iter().filter_map(|t| Some(Todo { text: t.get("text")?.str()?.to_string(), done: t.get("done") == Some(&J::B(true)) })).collect(),
            own: of("events").iter().filter_map(|e| Some(Own { title: e.get("title")?.str()?.to_string(), start: from_stamp(e.get("start")?.str()?)?, length: e.get("minutes").and_then(J::num).unwrap_or(0.0).max(0.0) as i64 })).collect(),
        }
    }

    /// Those of its own appointments that are on between two times.
    pub fn events(&self, from: i64, to: i64) -> Vec<Event> {
        self.own
            .iter()
            .map(|e| Event { title: e.title.clone(), start: e.start, end: e.start + if e.length == 0 { DAY } else { e.length }, all_day: e.length == 0, from: 0 })
            .filter(|e| e.start < to && e.end > from)
            .collect()
    }
}

pub fn path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Hull").join("plans.json")
}

pub fn load(p: &Path) -> Plans {
    let Ok(text) = std::fs::read_to_string(p) else { return Plans::default() };
    match J::parse(&text) {
        Some(j) => Plans::from_json(&j),
        None => {
            crate::log!("plans: the file could not be read; put aside");
            let _ = std::fs::rename(p, p.with_extension("broken.json"));
            Plans::default()
        }
    }
}

/// Beside the old one first, then in its place: whole or not at all.
pub fn save(p: &Path, plans: &Plans) -> std::io::Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let new = p.with_extension("new");
    std::fs::write(&new, plans.to_json().to_string())?;
    std::fs::rename(&new, p)
}

const MOST: usize = 16 << 20;

/// What a calendar of another program has between two times. `place`: a file, or an https (or webcal) address.
pub fn calendar(place: &str, from: i64, to: i64) -> Result<Vec<Event>, String> {
    let bytes = match web::split(place) {
        Some((host, path)) => web::get(host, path, MOST).map_err(|e| e.to_string())?,
        None if place.contains("://") => return Err("only https addresses and files".into()),
        None => std::fs::read(place.trim().trim_matches('"')).map_err(|_| "the file cannot be read".to_string())?,
    };
    let text = String::from_utf8_lossy(&bytes);
    if !text.contains("BEGIN:VCALENDAR") {
        return Err("this is not a calendar (.ics)".into());
    }
    let z = std::cell::RefCell::new(zones::Zones::default());
    Ok(ics::events(&text, from, to, &|t, zone| z.borrow_mut().local(t, zone)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_are_kept() {
        let dir = std::env::temp_dir().join(format!("hull-plans-{}", std::process::id()));
        let file = dir.join("plans.json");
        assert_eq!(load(&file), Plans::default());
        let p = Plans { todos: vec![Todo { text: "buy \"milk\"\nand é".into(), done: false }, Todo { text: "x".into(), done: true }], own: vec![Own { title: "Dentist".into(), start: 20813 * DAY + 900, length: 60 }, Own { title: "Trip".into(), start: 20814 * DAY, length: 0 }] };
        save(&file, &p).unwrap();
        save(&file, &p).unwrap();
        assert_eq!((load(&file), p.left()), (p.clone(), 1));
        assert_eq!(p.events(20813 * DAY, 20814 * DAY).len(), 1);
        assert_eq!(p.events(20814 * DAY + 600, 20815 * DAY)[0].title, "Trip", "in the middle of a day");
        std::fs::write(&file, "{ not json").unwrap();
        assert_eq!(load(&file), Plans::default());
        assert!(dir.join("plans.broken.json").exists(), "kept for the user");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
