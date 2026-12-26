//! How much of an AI plan is used, from what is on this PC already; nobody is asked for it and no key is read.
//!
//! - **Claude Code** hands its limits to its status line. `hull limits claude`, set as that command, writes them down.
//! - **Codex** writes them into its sessions (`~/.codex/sessions`, a line for each count of tokens); the newest is read.
//! - **Anything else**: a file in `%LOCALAPPDATA%\Hull\limits` like
//!   `{"name": "Budget", "windows": [{"label": "Tokens", "used": 40, "of": 200, "resets_at": 1798761600}]}`.

use std::path::{Path, PathBuf};

use crate::cli::json::J;

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    /// "5 h", "7 d", or what its file calls it.
    pub label: String,
    /// 0 to 1.
    pub used: f32,
    /// When it starts over, in seconds since 1970.
    pub resets: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub name: String,
    pub windows: Vec<Window>,
}

impl Account {
    /// The most used of its limits: the one that ends the work first.
    pub fn worst(&self) -> f32 {
        self.windows.iter().map(|w| w.used).fold(0.0, f32::max)
    }
}

pub fn folder() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Hull").join("limits")
}

/// "5 h", "7 d". Pure.
fn length(minutes: f64) -> String {
    // Codex says 299 for five hours.
    let h = (minutes / 60.0).round() as i64;
    if h >= 48 { format!("{} d", (h as f64 / 24.0).round()) } else { format!("{} h", h.max(1)) }
}

/// A limit that has started over since is unused. Pure.
fn window(label: String, percent: f64, resets: Option<i64>, now: i64) -> Window {
    let over = resets.is_some_and(|r| r <= now);
    Window { label, used: if over { 0.0 } else { (percent / 100.0).clamp(0.0, 1.0) as f32 }, resets: resets.filter(|_| !over) }
}

/// What Claude Code gives its status line. Pure.
pub fn claude(j: &J, now: i64) -> Option<Account> {
    let r = j.get("rate_limits")?;
    let windows: Vec<Window> = [("five_hour", "5 h"), ("seven_day", "7 d"), ("spend_limit", "Spend")]
        .iter()
        .filter_map(|(k, label)| {
            let w = r.get(k)?;
            Some(window(label.to_string(), w.get("used_percentage")?.num()?, w.get("resets_at").and_then(J::num).map(|n| n as i64), now))
        })
        .collect();
    (!windows.is_empty()).then(|| Account { name: "Claude".into(), windows })
}

/// The last limits in what Codex wrote; `written`: when that was. Pure.
fn codex(text: &str, written: i64, now: i64) -> Option<Account> {
    let j = text.lines().rev().filter(|l| l.contains("\"rate_limits\"")).find_map(|l| {
        let j = J::parse(l)?;
        let r = j.get("payload").and_then(|p| p.get("rate_limits")).or_else(|| j.get("rate_limits"))?.clone();
        (r.get("primary").is_some() || r.get("secondary").is_some()).then_some(r)
    })?;
    let windows: Vec<Window> = ["primary", "secondary"]
        .iter()
        .filter_map(|k| {
            let w = j.get(k)?;
            let n = |k: &str| w.get(k).and_then(J::num);
            // Older versions said in how long, not when.
            let resets = n("resets_at").map(|t| t as i64).or_else(|| n("resets_in_seconds").map(|s| written + s as i64));
            Some(window(length(n("window_minutes").unwrap_or(300.0)), n("used_percent")?, resets, now))
        })
        .collect();
    (!windows.is_empty()).then(|| Account { name: "Codex".into(), windows })
}

/// A file of the user's own, or the one written down for Claude. Pure.
fn own(j: &J, now: i64) -> Option<Account> {
    let windows: Vec<Window> = j
        .get("windows")?
        .list()
        .iter()
        .filter_map(|w| {
            let used = w.get("used")?.num()?;
            let percent = match w.get("of").and_then(J::num) {
                Some(of) if of > 0.0 => used / of * 100.0,
                _ => used,
            };
            let resets = w.get("resets_at").and_then(|r| r.num().map(|n| n as i64).or_else(|| super::when::date(r.str()?).map(|d| d * 86_400)));
            Some(window(w.get("label").and_then(J::str).unwrap_or("").to_string(), percent, resets, now))
        })
        .collect();
    (!windows.is_empty()).then(|| Account { name: j.get("name").and_then(J::str).unwrap_or("Limits").to_string(), windows })
}

fn to_json(a: &Account) -> J {
    let w = a.windows.iter().map(|w| J::obj([("label", J::s(&w.label)), ("used", J::N((w.used as f64 * 1000.0).round() / 10.0)), ("resets_at", J::opt(w.resets, |r| J::N(r as f64)))])).collect();
    J::obj([("name", J::s(&a.name)), ("windows", J::A(w))])
}

/// Writes an account down (`hull limits claude`), if it says something new.
pub fn keep(file: &str, a: &Account) -> std::io::Result<()> {
    let p = folder().join(file);
    let text = to_json(a).to_string();
    if std::fs::read_to_string(&p).is_ok_and(|t| t == text) {
        return Ok(());
    }
    std::fs::create_dir_all(folder())?;
    // Several sessions may write at once.
    let new = p.with_extension(format!("{}.new", std::process::id()));
    std::fs::write(&new, text)?;
    std::fs::rename(&new, p)
}

/// The end of a file: sessions grow to many megabytes.
fn tail(p: &Path, most: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(p).ok()?;
    let n = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(n.saturating_sub(most))).ok()?;
    let mut b = Vec::new();
    f.take(most).read_to_end(&mut b).ok()?;
    Some(String::from_utf8_lossy(&b).into_owned())
}

/// The newest sessions of Codex: its folders are named by year, month and day.
fn sessions() -> Vec<(PathBuf, i64)> {
    let home = std::env::var_os("CODEX_HOME").map(PathBuf::from).or_else(|| std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".codex")));
    let Some(root) = home.map(|h| h.join("sessions")) else { return Vec::new() };
    let mut dirs = vec![root];
    // The last two of each, so the first of a month still finds the day before.
    for _ in 0..3 {
        let mut next: Vec<PathBuf> = dirs.iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten()).map(|e| e.path()).filter(|p| p.is_dir()).collect();
        next.sort();
        dirs = next.split_off(next.len().saturating_sub(2));
    }
    let mut files: Vec<(PathBuf, i64)> = dirs
        .iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| Some((e.path(), e.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64)))
        .collect();
    files.sort_by_key(|f| -f.1);
    files.truncate(4);
    files
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn read() -> Vec<Account> {
    let now = unix_now();
    let mut out: Vec<Account> = Vec::new();
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder()).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    for p in files.into_iter().take(12) {
        out.extend(std::fs::read_to_string(p).ok().filter(|t| t.len() < 1 << 20).and_then(|t| J::parse(&t)).and_then(|j| own(&j, now)));
    }
    out.extend(sessions().into_iter().find_map(|(p, at)| codex(&tail(&p, 512 << 10)?, at, now)));
    out
}

/// What agents tell: `hull agent` reads it from their hooks.
#[derive(Clone, Debug, PartialEq)]
pub struct Told {
    pub who: String,
    pub title: String,
    pub body: String,
    /// It waits for the user.
    pub asks: bool,
}

/// A hook of Claude Code (`Stop`, `Notification`) or the `notify` program of Codex, as JSON. None: nothing to tell. Pure.
pub fn told(j: &J) -> Option<Told> {
    let s = |k: &str| j.get(k).and_then(J::str).unwrap_or("").trim().to_string();
    let short = |t: String| {
        let line = t.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
        if line.chars().count() > 140 { line.chars().take(139).collect::<String>() + "…" } else { line }
    };
    let dir = s("cwd");
    let project = crate::util::file_name(dir.trim_end_matches(['\\', '/'])).to_string();
    let head = |said: &str| if project.is_empty() { said.to_string() } else { format!("{project}: {said}") };
    if s("type") == "agent-turn-complete" {
        return Some(Told { who: "Codex".into(), title: head("done"), body: short(s("last-assistant-message")), asks: false });
    }
    let who = "Claude Code".to_string();
    match s("hook_event_name").as_str() {
        "Stop" => Some(Told { who, title: head("done"), body: short(s("last_assistant_message")), asks: false }),
        "Notification" => {
            let title = match s("notification_type").as_str() {
                "permission_prompt" => "needs your permission",
                "auth_success" => return None,
                "agent_completed" => "an agent is done",
                _ => "is waiting for you",
            };
            Some(Told { who, title: head(title), body: short(s("message")), asks: title != "an agent is done" })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_and_codex_are_read() {
        let j = J::parse(r#"{"model":{"id":"x"},"rate_limits":{"five_hour":{"used_percentage":23.5,"resets_at":2000},"seven_day":{"used_percentage":80,"resets_at":500},"spend_limit":null}}"#).unwrap();
        let a = claude(&j, 1000).unwrap();
        assert_eq!(a.windows, [Window { label: "5 h".into(), used: 0.235, resets: Some(2000) }, Window { label: "7 d".into(), used: 0.0, resets: None }], "the second started over");
        assert_eq!(own(&to_json(&a), 1000).unwrap(), a, "written down and read again");
        assert_eq!(claude(&J::parse(r#"{"model":{}}"#).unwrap(), 0), None);
        let lines = "{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"rate_limits\":{\"primary\":{\"used_percent\":12.0,\"window_minutes\":299,\"resets_at\":5000},\"secondary\":{\"used_percent\":40.0,\"window_minutes\":10080,\"resets_in_seconds\":60}}}}\n{\"payload\":{\"rate_limits\":null}}\n{\"cut off \"rate_limits\"";
        let c = codex(lines, 1000, 1000).unwrap();
        assert_eq!(c.windows.iter().map(|w| (w.label.as_str(), w.resets)).collect::<Vec<_>>(), [("5 h", Some(5000)), ("7 d", Some(1060))]);
        assert_eq!(c.worst(), 0.4);
    }

    #[test]
    fn files_of_ones_own() {
        let j = J::parse(r#"{"name":"Budget","windows":[{"label":"Tokens","used":50,"of":200,"resets_at":"2027-02-01"},{"used":130},{"label":"x"}]}"#).unwrap();
        let a = own(&j, 0).unwrap();
        assert_eq!(a.windows.iter().map(|w| w.used).collect::<Vec<_>>(), [0.25, 1.0]);
        assert_eq!(a.windows[0].resets, Some(super::super::when::day_of(2027, 2, 1) * 86_400));
    }

    #[test]
    fn agents_are_heard() {
        let t = |s: &str| told(&J::parse(s).unwrap());
        let a = t(r#"{"hook_event_name":"Notification","notification_type":"permission_prompt","message":"Claude needs your permission to use Bash","cwd":"C:\\code\\hull"}"#).unwrap();
        assert_eq!((a.title.as_str(), a.asks), ("hull: needs your permission", true));
        assert_eq!(t(r#"{"hook_event_name":"Stop","cwd":"/home/x/site/","last_assistant_message":"\n\nAll done.\nMore"}"#).unwrap().body, "All done.");
        assert_eq!(t(r#"{"type":"agent-turn-complete","cwd":"","last-assistant-message":"ok"}"#).unwrap().title, "done");
        assert_eq!((t(r#"{"hook_event_name":"PreToolUse"}"#), t("{}")), (None, None));
    }
}
