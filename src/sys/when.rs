//! Days and times as numbers: days since 1970, and minutes since 1970 on the clock on the wall (no time zone in it). And what
//! people type for them: "dentist at 3pm tomorrow", "timer 1h30". Pure.

pub const DAY: i64 = 24 * 60;

/// The day (since 1970) of a date. (Howard Hinnant's `days_from_civil`.)
pub fn day_of(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date (year, month, day) of a day.
pub fn civil(day: i64) -> (i64, i64, i64) {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m, doy - (153 * mp + 2) / 5 + 1)
}

/// 0 Monday .. 6 Sunday.
pub fn weekday(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

pub fn days_in(y: i64, m: i64) -> i64 {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    day_of(ny, nm, 1) - day_of(y, m, 1)
}

/// "2026-12-26" as a day.
pub fn date(s: &str) -> Option<i64> {
    let mut p = s.trim().splitn(3, '-').map(|n| n.parse::<i64>().ok());
    let (y, m, d) = (p.next()??, p.next()??, p.next()??);
    valid(y, m, d)
}

fn valid(y: i64, m: i64, d: i64) -> Option<i64> {
    ((1900..3000).contains(&y) && (1..=12).contains(&m) && d >= 1 && d <= days_in(y, m)).then(|| day_of(y, m, d))
}

/// Minutes as "2026-12-26T15:00", and back.
pub fn stamp(t: i64) -> String {
    let (y, m, d) = civil(t.div_euclid(DAY));
    let r = t.rem_euclid(DAY);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}", r / 60, r % 60)
}

pub fn from_stamp(s: &str) -> Option<i64> {
    let (d, t) = s.split_once('T')?;
    let (h, m) = t.split_once(':')?;
    let (h, m) = (h.parse::<i64>().ok()?, m.get(..2)?.parse::<i64>().ok()?);
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some(date(d)? * DAY + h * 60 + m)
}

const MONTHS: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
const WEEKDAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];

/// A name by its first letters: three at least, or all of it.
fn named(w: &str, all: &[&str]) -> Option<i64> {
    if w.len() < 3 {
        return None;
    }
    all.iter().position(|n| n.starts_with(w)).map(|i| i as i64)
}

/// "3pm", "3:30pm", "15:00", "noon"; "3" alone only when `at` was said before it.
fn clock(w: &str, next: Option<&str>, at: bool) -> Option<(i64, usize)> {
    match w {
        "noon" => return Some((12 * 60, 1)),
        "midnight" => return Some((0, 1)),
        _ => {}
    }
    let (body, mut half) = match (w.strip_suffix("am"), w.strip_suffix("pm")) {
        (Some(b), _) => (b, Some(0)),
        (_, Some(b)) => (b, Some(12)),
        _ => (w, None),
    };
    let mut used = 1;
    if half.is_none() {
        if let Some(h) = next.and_then(|n| if n == "am" { Some(0) } else if n == "pm" { Some(12) } else { None }) {
            (half, used) = (Some(h), 2);
        }
    }
    let (h, m, colon) = match body.split_once([':', '.']) {
        // "1.25" is a number, unless something says that it is a time.
        Some((h, m)) if m.len() == 2 && (body.contains(':') || at || half.is_some()) => (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?, true),
        Some(_) => return None,
        None => (body.parse::<i64>().ok()?, 0, false),
    };
    if !(0..60).contains(&m) || body.starts_with('+') {
        return None;
    }
    let t = match half {
        Some(p) if (1..=12).contains(&h) => (h % 12 + p) * 60 + m,
        None if (0..24).contains(&h) && (colon || at) => {
            // "At 3" is in the afternoon; "at 03:00" says what it means.
            let h = if !colon && (1..=7).contains(&h) { h + 12 } else { h };
            h * 60 + m
        }
        _ => return None,
    };
    Some((t, used))
}

/// "20", "min" → 20 minutes; "2h", "1h30", "90m".
fn length(w: &str, next: Option<&str>) -> Option<(i64, usize)> {
    let unit = |u: &str| match u {
        "m" | "min" | "mins" | "minute" | "minutes" => Some(1.0),
        "h" | "hr" | "hrs" | "hour" | "hours" => Some(60.0),
        "d" | "day" | "days" => Some(DAY as f64),
        "week" | "weeks" => Some(7.0 * DAY as f64),
        _ => None,
    };
    let word = |w: &str| match w {
        "a" | "an" => Some(1.0),
        n => n.parse::<f64>().ok().filter(|n| *n >= 0.0 && n.is_finite()),
    };
    if let (Some(n), Some(u)) = (word(w), next.and_then(unit)) {
        return Some(((n * u).round() as i64, 2));
    }
    let cut = w.find(|c: char| c.is_alphabetic())?;
    let (n, rest) = w.split_at(cut);
    let n = n.parse::<f64>().ok()?;
    if let Some(u) = unit(rest) {
        return Some(((n * u).round() as i64, 1));
    }
    // "1h30", "1h30m"
    let more = rest.strip_prefix('h')?.trim_end_matches(['m', 'i', 'n']);
    Some(((n * 60.0).round() as i64 + more.parse::<i64>().ok().filter(|m| *m < 60)?, 1))
}

/// Something to do or an appointment, as typed.
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub title: String,
    pub day: i64,
    /// Minutes into the day (None: all day).
    pub time: Option<i64>,
}

/// Takes the day and time out of what was typed. None: it says neither, so it is only something to do. `now`: minutes.
pub fn said(text: &str, now: i64) -> Option<Said> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let low: Vec<String> = words.iter().map(|w| w.to_lowercase().trim_matches([',', ';']).to_string()).collect();
    let today = now.div_euclid(DAY);
    let get = |i: usize| low.get(i).map(String::as_str);
    let mut used = vec![false; words.len()];
    let (mut day, mut time) = (None, None);
    let mut i = 0;
    while i < words.len() {
        let w = low[i].as_str();
        // A word such as "on" or "at" goes with what follows it, if that is a day or a time.
        let lead = matches!(w, "on" | "at" | "by" | "next" | "this" | "in") as usize;
        let Some(v) = get(i + lead) else { break };
        let after = get(i + lead + 1);
        let mut took = 0;
        if w == "in" {
            if let Some((n, k)) = length(v, after) {
                let t = now + n;
                day = Some(t.div_euclid(DAY));
                if n % DAY != 0 {
                    time = Some(t.rem_euclid(DAY));
                }
                took = 1 + k;
            }
        } else if day.is_none() {
            // "3", "3rd"
            let number = |s: &str| ["st", "nd", "rd", "th"].iter().find_map(|e| s.strip_suffix(e)).unwrap_or(s).parse::<i64>().ok();
            let month = |s: &str| named(s.trim_end_matches('.'), &MONTHS).map(|m| m + 1);
            // A date that is over this year is next year's.
            let dated = |d: i64, m: i64| {
                let y = civil(today).0;
                valid(y, m, d).filter(|x| *x >= today).or_else(|| valid(y + 1, m, d))
            };
            let found = match v {
                "today" | "tonight" => Some((today, 1)),
                "tomorrow" | "tmrw" => Some((today + 1, 1)),
                _ => date(v).map(|d| (d, 1)).or_else(|| {
                    let k = named(v, &WEEKDAYS)?;
                    // "Sat" is a day, "sun" may be the thing itself: only with "on" or "next", or in full.
                    if lead == 0 && !WEEKDAYS.contains(&v) {
                        return None;
                    }
                    let mut n = (k - weekday(today)).rem_euclid(7);
                    if n == 0 || w == "next" && n < 7 && weekday(today) < k {
                        n += 7;
                    }
                    Some((today + n, 1))
                }).or_else(|| {
                    let n = after?;
                    match (number(v), month(n), month(v), number(n)) {
                        (Some(d), Some(m), ..) => Some((dated(d, m)?, 2)),
                        (_, _, Some(m), Some(d)) => Some((dated(d, m)?, 2)),
                        _ => None,
                    }
                }),
            };
            if let Some((d, k)) = found {
                day = Some(d);
                if v == "tonight" && time.is_none() {
                    time = Some(20 * 60);
                }
                took = lead + k;
            }
        }
        if took == 0 && w != "in" && (time.is_none() || day == Some(today)) {
            if let Some((t, k)) = clock(v, after, w == "at" || w == "by") {
                time = Some(t);
                took = lead + k;
            }
        }
        if took == 0 {
            i += 1;
            continue;
        }
        used[i..(i + took).min(words.len())].fill(true);
        i += took;
    }
    if day.is_none() && time.is_none() {
        return None;
    }
    let title = words.iter().zip(&used).filter(|(_, u)| !**u).map(|(w, _)| *w).collect::<Vec<_>>().join(" ");
    let title = title.trim_matches([',', '-', ' ']).to_string();
    // A time that is over is tomorrow's.
    let day = day.unwrap_or_else(|| today + (time.is_some_and(|t| t <= now.rem_euclid(DAY))) as i64);
    (!title.is_empty()).then_some(Said { title, day, time })
}

/// "timer 10", "timer 1h30 tea", "timer 90s": seconds, and what for. None: not a timer.
pub fn timer(text: &str) -> Option<(u64, String)> {
    let mut words = text.split_whitespace();
    if !words.next()?.eq_ignore_ascii_case("timer") {
        return None;
    }
    let rest: Vec<&str> = words.collect();
    let low: Vec<String> = rest.iter().map(|w| w.to_lowercase()).collect();
    let first = low.first()?;
    let next = low.get(1).map(String::as_str);
    let seconds = |w: &str| ["s", "sec", "secs", "second", "seconds"].contains(&w);
    let (secs, used) = if let Some(n) = first.strip_suffix("sec").or(first.strip_suffix('s')).and_then(|n| n.parse::<u64>().ok()) {
        (n, 1)
    } else if let (Ok(n), Some(true)) = (first.parse::<u64>(), next.map(seconds)) {
        (n, 2)
    } else if let Some((n, k)) = length(first, next) {
        (n.max(0) as u64 * 60, k)
    } else if let Some((m, s)) = first.split_once(':') {
        (m.parse::<u64>().ok()? * 60 + s.parse::<u64>().ok().filter(|s| *s < 60)?, 1)
    } else {
        ((first.parse::<f64>().ok().filter(|n| *n > 0.0 && *n < 1e6)? * 60.0).round() as u64, 1)
    };
    // A day is as long as it gets.
    (1..=86_400).contains(&secs).then(|| (secs, rest[used..].join(" ")))
}

/// "12:05", "1:02:09". Pure.
pub fn countdown(secs: u64) -> String {
    if secs >= 3600 { format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60) } else { format!("{}:{:02}", secs / 60, secs % 60) }
}

/// "25 min", "1 h 30 min".
pub fn length_said(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    match (h, m, s) {
        (0, 0, s) => format!("{s} s"),
        (0, m, 0) => format!("{m} min"),
        (0, m, s) => format!("{m} min {s} s"),
        (h, 0, _) => format!("{h} h"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Saturday, 26 December 2026, 10:00.
    const NOW: i64 = 20813 * DAY + 600;

    #[test]
    fn dates_go_round() {
        assert_eq!(day_of(1970, 1, 1), 0);
        assert_eq!(day_of(2026, 12, 26), 20813);
        for d in [-1, 0, 59, 60, 11016, 11017, 20813, 99999] {
            let (y, m, dd) = civil(d);
            assert_eq!(day_of(y, m, dd), d);
        }
        assert_eq!(weekday(20813), 5, "a Saturday");
        assert_eq!((days_in(2028, 2), days_in(2026, 2), days_in(2026, 12)), (29, 28, 31));
        assert_eq!(from_stamp(&stamp(NOW)), Some(NOW));
        assert_eq!((date("2026-02-30"), date("x"), from_stamp("2026-12-26T25:00")), (None, None, None));
    }

    fn s(t: &str) -> Option<(String, i64, Option<i64>)> {
        said(t, NOW).map(|s| (s.title, s.day - 20813, s.time))
    }
    fn is(title: &str, day: i64, time: Option<i64>) -> Option<(String, i64, Option<i64>)> {
        Some((title.into(), day, time))
    }

    #[test]
    fn what_people_type() {
        assert_eq!(s("Dentist at 3 pm tomorrow"), is("Dentist", 1, Some(900)));
        assert_eq!(s("Dentist tomorrow at 3"), is("Dentist", 1, Some(900)));
        assert_eq!(s("call Ana 15:30"), is("call Ana", 0, Some(930)));
        assert_eq!(s("call Ana 9:30"), is("call Ana", 1, Some(570)), "that is over today");
        assert_eq!(s("Gym on friday 7am"), is("Gym", 6, Some(420)));
        assert_eq!(s("Party on sat"), is("Party", 7, None), "today is one: the next");
        assert_eq!(s("tea in 20 min"), is("tea", 0, Some(620)));
        assert_eq!(s("rent in 3 days"), is("rent", 3, None));
        assert_eq!(s("Mum's birthday 12 jan"), is("Mum's birthday", 17, None));
        assert_eq!(s("Exam march 3rd at 9:00"), is("Exam", 67, Some(540)));
        assert_eq!(s("trip 2027-01-01"), is("trip", 6, None));
        assert_eq!(s("dinner tonight"), is("dinner", 0, Some(1200)));
        // No day and no time in these.
        for t in ["buy milk", "read chapter 3", "sun cream", "buy 2 eggs", "at home", "in the garden", "version 1.25"] {
            assert_eq!(s(t), None, "{t}");
        }
        assert_eq!(s("tomorrow"), None, "nothing to do");
    }

    #[test]
    fn timers() {
        assert_eq!(timer("timer 10"), Some((600, "".into())));
        assert_eq!(timer("Timer 1h30 tea"), Some((5400, "tea".into())));
        assert_eq!(timer("timer 1.5h"), Some((5400, "".into())));
        assert_eq!(timer("timer 90s eggs"), Some((90, "eggs".into())));
        assert_eq!(timer("timer 5 min green tea"), Some((300, "green tea".into())));
        assert_eq!(timer("timer 2:30"), Some((150, "".into())));
        for t in ["timer", "timer tea", "timer 0", "timer -3", "timers 3", "timer 99999h"] {
            assert_eq!(timer(t), None, "{t}");
        }
        assert_eq!((countdown(125), countdown(3729)), ("2:05".into(), "1:02:09".into()));
        assert_eq!((length_said(1500), length_said(5400), length_said(90)), ("25 min".into(), "1 h 30 min".into(), "1 min 30 s".into()));
    }
}
