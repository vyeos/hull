//! `hull timer`, `todo`, `event`, `weather`, `limits` and `agent`: what Hull keeps and follows for the items that tell
//! something. The first four are the running Hull's to change; the last two are run by coding agents as well as by people.

use std::io::{IsTerminal, Read};

use super::json::J;
use super::{Cx, Fail, Res, ask};
use crate::sys::{limits, plans, when, zones};

fn usage(x: &str) -> Fail {
    Fail::Usage(format!("what is '{x}'?"))
}

pub fn timer(cx: &Cx, a: &[&str]) -> Res {
    let words = a.join(" ");
    match a.first().copied() {
        None => {}
        Some("pause" | "stop") if a.len() == 1 => drop(ask(&["timer", a[0]])?),
        Some(x) => {
            let (secs, what) = when::timer(&format!("timer {words}")).ok_or_else(|| Fail::Usage(format!("how long is '{x}'?")))?;
            ask(&["timer", "start", &secs.to_string(), &what])?;
        }
    }
    let now = ask(&["timer"])?;
    let mut p = now.splitn(4, '\t');
    let left = p.next().and_then(|s| s.parse::<u64>().ok());
    let (total, running, name) = (p.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0), p.next() == Some("on"), p.next().unwrap_or(""));
    match left {
        Some(l) => cx.say(
            J::obj([("left", J::N(l as f64)), ("total", J::N(total as f64)), ("running", J::B(running)), ("name", J::s(name))]),
            format!("{}{}{}", when::countdown(l), if name.is_empty() { String::new() } else { format!("  {name}") }, if running { "" } else { "  (paused)" }),
        ),
        None => cx.say(J::obj([("left", J::opt(None::<f64>, J::N))]), "no timer"),
    }
    Ok(())
}

/// The nth of the list, counted from 1.
fn nth(a: &[&str], n: usize) -> Result<usize, Fail> {
    a.get(1).and_then(|s| s.parse::<usize>().ok()).filter(|i| (1..=n).contains(i)).map(|i| i - 1).ok_or_else(|| Fail::Usage(if n == 0 { "the list is empty".into() } else { format!("which one? 1 to {n}") }))
}

pub fn todo(cx: &Cx, a: &[&str]) -> Res {
    let list = || plans::load(&plans::path()).todos;
    match a.first().copied() {
        None | Some("list") => {}
        Some("add") if a.len() > 1 => drop(ask(&["todo", "add", &a[1..].join(" ")])?),
        Some("done" | "undo") => {
            let l = list();
            let i = nth(a, l.len())?;
            if l[i].done != (a[0] == "done") {
                ask(&["todo", "tick", &i.to_string()])?;
            }
        }
        Some("remove") => drop(ask(&["todo", "remove", &nth(a, list().len())?.to_string()])?),
        Some("clear") => drop(ask(&["todo", "clear"])?),
        Some(x) => return Err(usage(x)),
    }
    if !a.is_empty() && a[0] != "list" {
        // Hull writes the file on a thread of its own.
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    let l = list();
    let text = l.iter().enumerate().map(|(i, t)| format!("{:>2}  [{}] {}", i + 1, if t.done { "x" } else { " " }, t.text)).collect::<Vec<_>>().join("\n");
    cx.say(J::A(l.iter().map(|t| J::obj([("text", J::s(t.text.clone())), ("done", J::B(t.done))])).collect()), if l.is_empty() { "nothing to do".into() } else { text });
    Ok(())
}

pub fn event(cx: &Cx, a: &[&str]) -> Res {
    match a.first().copied() {
        None | Some("list") => {
            let now = zones::now();
            let v = plans::load(&plans::path()).events(now - 60, now + 60 * when::DAY);
            let text = v.iter().map(|e| format!("{:<17} {}", if e.all_day { when::stamp(e.start)[..10].to_string() } else { when::stamp(e.start).replace('T', " ") }, e.title)).collect::<Vec<_>>().join("\n");
            cx.say(J::A(v.iter().map(|e| J::obj([("title", J::s(e.title.clone())), ("start", J::s(when::stamp(e.start))), ("all_day", J::B(e.all_day))])).collect()), if v.is_empty() { "nothing in the next 60 days".into() } else { text });
        }
        Some("add") if a.len() > 1 => {
            let words = a[1..].join(" ");
            let s = when::said(&words, zones::now()).ok_or_else(|| Fail::Usage("say when, too: hull event add dentist tomorrow 15:00".into()))?;
            ask(&["event", &words])?;
            let at = s.day * when::DAY + s.time.unwrap_or(0);
            cx.say(J::obj([("title", J::s(s.title.clone())), ("start", J::s(when::stamp(at)))]), format!("{}: {}", s.title, when::stamp(at).replace('T', " ")));
        }
        Some(x) => return Err(usage(x)),
    }
    Ok(())
}

pub fn weather(cx: &Cx, a: &[&str]) -> Res {
    match a {
        [] => {
            let said = ask(&["weather"])?;
            let (place, now) = said.split_once('\t').unwrap_or((&said, ""));
            if place.is_empty() {
                return Err("no place is chosen: hull weather <town>".into());
            }
            cx.say(J::obj([("place", J::s(place)), ("now", J::s(now))]), format!("{place}: {now}"));
        }
        ["off"] => drop(ask(&["weather", ""])?),
        words => {
            ask(&["weather", &words.join(" ")])?;
            cx.say(J::obj([("asked", J::s(words.join(" ")))]), "Hull looks it up and says what it found");
        }
    }
    Ok(())
}

/// What a hook or a status line is given on its input. Nothing on a terminal: then a person runs it.
fn input() -> Result<J, Fail> {
    if std::io::stdin().is_terminal() {
        return Err(Fail::Usage("this is for a coding agent to run: it reads what the agent writes (see the guide)".into()));
    }
    let mut s = String::new();
    let _ = std::io::stdin().take(4 << 20).read_to_string(&mut s);
    J::parse(s.trim_start_matches('\u{feff}')).ok_or_else(|| "what came in was not JSON".into())
}

fn percent(u: f32) -> String {
    format!("{:.0}%", u * 100.0)
}

/// `hull limits claude` as Claude Code's status line: writes its limits down and prints a line for it. Pure.
fn status_line(j: &J, a: Option<&limits::Account>) -> String {
    let mut v: Vec<String> = j.get("model").and_then(|m| m.get("display_name")).and_then(J::str).map(str::to_string).into_iter().collect();
    v.extend(a.into_iter().flat_map(|a| &a.windows).map(|w| format!("{} {}", w.label, percent(w.used))));
    v.join("  ")
}

pub fn limits(cx: &Cx, a: &[&str]) -> Res {
    match a.first().copied() {
        None => {
            let v = limits::read();
            let text = v.iter().map(|x| format!("{:<10} {}", x.name, x.windows.iter().map(|w| format!("{} {}", w.label, percent(w.used))).collect::<Vec<_>>().join("   "))).collect::<Vec<_>>().join("\n");
            let j = v.iter().map(|x| J::obj([("name", J::s(x.name.clone())), ("windows", J::A(x.windows.iter().map(|w| J::obj([("label", J::s(w.label.clone())), ("used", J::N((w.used * 100.0).round() as f64)), ("resets", J::opt(w.resets, |r| J::N(r as f64)))])).collect()))])).collect();
            cx.say(J::A(j), if v.is_empty() { "none found (the guide says how to connect an agent)".into() } else { text });
        }
        Some("claude") => {
            let j = input()?;
            let acc = limits::claude(&j, limits::unix_now());
            if let Some(x) = &acc {
                let _ = limits::keep("claude.json", x);
            }
            println!("{}", status_line(&j, acc.as_ref()));
        }
        Some(x) => return Err(usage(x)),
    }
    Ok(())
}

pub fn agent(_: &Cx, a: &[&str]) -> Res {
    // Codex gives it as the last word, Claude Code on the input.
    let j = match a.last() {
        Some(s) => J::parse(s).ok_or_else(|| usage(s))?,
        None => input()?,
    };
    // A hook must never hold an agent up or bother it: no Hull, or nothing to tell, is no error.
    if let Some(t) = limits::told(&j) {
        let _ = ask(&["agent", &t.who, &t.title, &t.body, if t.asks { "asks" } else { "" }]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_line_for_claude_code() {
        let j = J::parse(r#"{"model":{"display_name":"Opus"},"rate_limits":{"five_hour":{"used_percentage":41.6,"resets_at":2000}}}"#).unwrap();
        let a = limits::claude(&j, 1000);
        assert_eq!(status_line(&j, a.as_ref()), "Opus  5 h 42%");
        assert_eq!(status_line(&J::parse("{}").unwrap(), None), "");
    }
}
