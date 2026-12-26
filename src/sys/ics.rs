//! Calendars in the format every calendar program writes (iCalendar, RFC 5545): what is in one between two days, with the
//! events that repeat worked out. Times come out as minutes on the clock on the wall (see `when`). What is not understood is
//! left out, never guessed. Pure, but for the time zones it is handed.

use super::when::{self, DAY, civil, day_of, days_in, weekday};

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub title: String,
    pub start: i64,
    /// Not in it any more.
    pub end: i64,
    pub all_day: bool,
    /// Which calendar it is from (0: Hull's own).
    pub from: usize,
}

/// A line's name, its parameters and its value.
struct Line<'a> {
    name: String,
    params: Vec<(String, &'a str)>,
    value: &'a str,
}

fn line(l: &str) -> Option<Line<'_>> {
    // The value begins at the first colon that is not in quotes.
    let mut quoted = false;
    let at = l.char_indices().find(|(_, c)| {
        quoted ^= *c == '"';
        *c == ':' && !quoted
    })?.0;
    let mut p = l[..at].split(';');
    let name = p.next()?.to_uppercase();
    let params = p.filter_map(|x| x.split_once('=')).map(|(k, v)| (k.to_uppercase(), v.trim_matches('"'))).collect();
    Some(Line { name, params, value: &l[at + 1..] })
}

/// Long lines are written on several, the later ones beginning with a space.
fn unfold(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in text.lines() {
        match (l.strip_prefix([' ', '\t']), out.last_mut()) {
            (Some(rest), Some(last)) => last.push_str(rest),
            _ => out.push(l.to_string()),
        }
    }
    out
}

fn plain(v: &str) -> String {
    let mut out = String::new();
    let mut c = v.chars();
    while let Some(x) = c.next() {
        match x {
            '\\' => match c.next() {
                Some('n' | 'N') => out.push(' '),
                Some(y) => out.push(y),
                None => {}
            },
            _ => out.push(x),
        }
    }
    out.trim().to_string()
}

/// Turns a time in a zone (its name; None: UTC) into the time on the wall here.
pub type Zones<'a> = &'a dyn Fn(i64, Option<&str>) -> i64;

#[derive(Clone, Copy, PartialEq)]
struct Time {
    /// On the wall of its own zone.
    at: i64,
    all_day: bool,
    utc: bool,
}

/// "20261226", "20261226T150000", "20261226T140000Z".
fn time(v: &str) -> Option<Time> {
    let n = |r: std::ops::Range<usize>| v.get(r).filter(|s| s.bytes().all(|b| b.is_ascii_digit()))?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(4..6)?, n(6..8)?);
    if !(1..=12).contains(&m) || d < 1 || d > days_in(y, m) {
        return None;
    }
    let day = day_of(y, m, d) * DAY;
    if v.len() == 8 {
        return Some(Time { at: day, all_day: true, utc: false });
    }
    let (h, mi) = (n(9..11)?, n(11..13)?);
    (v.as_bytes()[8] == b'T' && h < 24 && mi < 60).then_some(Time { at: day + h * 60 + mi, all_day: false, utc: v.ends_with('Z') })
}

/// "PT1H30M", "P1D": minutes.
fn duration(v: &str) -> Option<i64> {
    let v = v.trim_start_matches('+').strip_prefix('P')?;
    let (mut total, mut n) = (0, String::new());
    for c in v.chars() {
        match c {
            '0'..='9' => n.push(c),
            'T' => {}
            _ => {
                let x = std::mem::take(&mut n).parse::<i64>().ok()?;
                total += x * match c {
                    'W' => 7 * DAY,
                    'D' => DAY,
                    'H' => 60,
                    'M' => 1,
                    'S' => 0,
                    _ => return None,
                };
            }
        }
    }
    Some(total)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Every {
    Day,
    Week,
    Month,
    Year,
}

#[derive(Clone, Debug)]
struct Rule {
    every: Every,
    interval: i64,
    count: Option<usize>,
    until: Option<(i64, bool)>,
    /// Days of the week, with which one of the month (0: each; -1: the last).
    days: Vec<(i64, i64)>,
    month_days: Vec<i64>,
    months: Vec<i64>,
    /// Which of a month's matches (-1: the last).
    nth: Vec<i64>,
}

fn rule(v: &str) -> Option<Rule> {
    let mut r = Rule { every: Every::Day, interval: 1, count: None, until: None, days: vec![], month_days: vec![], months: vec![], nth: vec![] };
    let mut every = None;
    let nums = |v: &str| v.split(',').map(|n| n.parse::<i64>().ok()).collect::<Option<Vec<_>>>();
    for (k, v) in v.split(';').filter_map(|p| p.split_once('=')) {
        match k.to_uppercase().as_str() {
            "FREQ" => {
                every = Some(match v.to_uppercase().as_str() {
                    "DAILY" => Every::Day,
                    "WEEKLY" => Every::Week,
                    "MONTHLY" => Every::Month,
                    "YEARLY" => Every::Year,
                    _ => return None,
                })
            }
            "INTERVAL" => r.interval = v.parse().ok().filter(|n| *n > 0)?,
            "COUNT" => r.count = Some(v.parse().ok()?),
            "UNTIL" => r.until = time(v).map(|t| (t.at + if t.all_day { DAY - 1 } else { 0 }, t.utc)),
            "BYDAY" => {
                for d in v.split(',') {
                    let cut = d.len().checked_sub(2)?;
                    let k = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"].iter().position(|x| Some(*x) == d.get(cut..))? as i64;
                    r.days.push((k, if cut == 0 { 0 } else { d[..cut].trim_start_matches('+').parse().ok()? }));
                }
            }
            "BYMONTHDAY" => r.month_days = nums(v)?,
            "BYMONTH" => r.months = nums(v)?,
            "BYSETPOS" => r.nth = nums(v)?,
            "WKST" => {}
            // Hours, weeks of the year and the like: rare, and wrong is worse than missing.
            _ => return None,
        }
    }
    r.every = every?;
    Some(r)
}

/// The days of one month that a rule means. `like`: the day of the month it began on.
fn in_month(r: &Rule, y: i64, m: i64, like: i64) -> Vec<i64> {
    let (first, n) = (day_of(y, m, 1), days_in(y, m));
    let mut v: Vec<i64> = if !r.days.is_empty() {
        let mut v = Vec::new();
        for (k, nth) in &r.days {
            let of: Vec<i64> = (first..first + n).filter(|d| weekday(*d) == *k).collect();
            match nth {
                0 => v.extend(of),
                n if *n > 0 => v.extend(of.get(*n as usize - 1)),
                n => v.extend(of.len().checked_sub(-*n as usize).and_then(|i| of.get(i))),
            }
        }
        if !r.month_days.is_empty() {
            v.retain(|d| r.month_days.iter().any(|x| d - first + 1 == if *x > 0 { *x } else { n + 1 + x }));
        }
        v
    } else if !r.month_days.is_empty() {
        r.month_days.iter().map(|d| if *d > 0 { *d } else { n + 1 + d }).filter(|d| (1..=n).contains(d)).map(|d| first + d - 1).collect()
    } else if like <= n {
        vec![first + like - 1]
    } else {
        // The 31st of a month without one is no day at all.
        vec![]
    };
    v.sort_unstable();
    v.dedup();
    if !r.nth.is_empty() {
        let all = v.clone();
        v = r.nth.iter().filter_map(|n| if *n > 0 { all.get(*n as usize - 1) } else { all.len().checked_sub(-*n as usize).and_then(|i| all.get(i)) }).copied().collect();
        v.sort_unstable();
    }
    v
}

/// The days an event that began on `start` is on again, itself among them, until `end`.
fn repeats(r: &Rule, start: i64, end: i64) -> Vec<i64> {
    let (day, minute) = (start.div_euclid(DAY), start.rem_euclid(DAY));
    let last = end.div_euclid(DAY);
    let (y, m, like) = civil(day);
    let mut out = Vec::new();
    let mut step = 0i64;
    // More than anybody has, and an end to a rule that never comes to one.
    while step < 60_000 && out.len() < 20_000 {
        let days: Vec<i64> = match r.every {
            Every::Day => vec![day + step * r.interval],
            Every::Week => {
                let monday = day - weekday(day) + step * 7 * r.interval;
                if r.days.is_empty() {
                    vec![day + step * 7 * r.interval]
                } else {
                    let mut v: Vec<i64> = r.days.iter().map(|d| monday + d.0).collect();
                    v.sort_unstable();
                    v
                }
            }
            Every::Month => {
                let i = y * 12 + m - 1 + step * r.interval;
                in_month(r, i.div_euclid(12), i.rem_euclid(12) + 1, like)
            }
            Every::Year => {
                let y = y + step * r.interval;
                let months = if r.months.is_empty() { vec![m] } else { r.months.clone() };
                months.iter().flat_map(|m| in_month(r, y, *m, like)).collect()
            }
        };
        // A period without any (a short month) is not the end of it.
        if days.first().is_some_and(|d| *d > last) {
            break;
        }
        for d in days {
            let fits = d >= day
                && (r.every == Every::Year || r.months.is_empty() || r.months.contains(&civil(d).1))
                && (r.every != Every::Day || r.days.is_empty() || r.days.iter().any(|x| x.0 == weekday(d)));
            if !fits {
                continue;
            }
            let t = d * DAY + minute;
            if r.until.is_some_and(|u| t > u.0) || r.count.is_some_and(|c| out.len() >= c) || d > last {
                return out;
            }
            out.push(t);
        }
        step += 1;
    }
    out
}

/// The events of a calendar that are on between `from` and `to` (minutes).
pub fn events(text: &str, from: i64, to: i64, zones: Zones) -> Vec<Event> {
    struct Raw {
        uid: String,
        title: String,
        start: Time,
        zone: Option<String>,
        end: Option<(Time, Option<String>)>,
        length: Option<i64>,
        rule: Option<Rule>,
        /// It repeats in a way that is not understood.
        lost: bool,
        not: Vec<Time>,
        also: Vec<Time>,
        /// It stands for one of the days another event with its name is on.
        instead: Option<Time>,
        off: bool,
    }
    let mut all: Vec<Raw> = Vec::new();
    let mut now: Option<Raw> = None;
    let mut started = false;
    // Alarms are inside events, and have lines of the same names.
    let mut inner = 0;
    for l in unfold(text) {
        let Some(l) = line(&l) else { continue };
        let zone = || l.params.iter().find(|p| p.0 == "TZID").map(|p| p.1.trim_start_matches('/').to_string());
        match (l.name.as_str(), l.value.trim()) {
            ("BEGIN", "VEVENT") => {
                (inner, started) = (0, false);
                now = Some(Raw { uid: String::new(), title: String::new(), start: Time { at: 0, all_day: false, utc: false }, zone: None, end: None, length: None, rule: None, lost: false, not: vec![], also: vec![], instead: None, off: false });
            }
            ("END", "VEVENT") => {
                if let Some(e) = now.take().filter(|e| started && !e.lost) {
                    all.push(e);
                }
            }
            ("BEGIN", _) => inner += 1,
            ("END", _) => inner -= 1,
            (name, v) if inner == 0 => {
                let Some(e) = now.as_mut() else { continue };
                match name {
                    "UID" => e.uid = v.to_string(),
                    "SUMMARY" => e.title = plain(v),
                    "DTSTART" => {
                        if let Some(t) = time(v) {
                            (e.start, e.zone, started) = (t, zone(), true);
                        }
                    }
                    "DTEND" => e.end = time(v).map(|t| (t, zone())),
                    "DURATION" => e.length = duration(v),
                    "RRULE" => {
                        e.rule = rule(v);
                        e.lost = e.rule.is_none();
                    }
                    "EXDATE" => e.not.extend(v.split(',').filter_map(time)),
                    "RDATE" => e.also.extend(v.split(',').filter_map(time)),
                    "RECURRENCE-ID" => e.instead = time(v),
                    "STATUS" => e.off = v.eq_ignore_ascii_case("CANCELLED"),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    // What stands in for a day of a series: the series leaves that day out.
    let moved: Vec<(String, Time)> = all.iter().filter_map(|e| e.instead.map(|t| (e.uid.clone(), t))).collect();
    let mut out = Vec::new();
    for e in all.iter().filter(|e| !e.off) {
        let here = |t: i64, utc: bool, zone: &Option<String>| if utc { zones(t, None) } else if let Some(z) = zone { zones(t, Some(z)) } else { t };
        let length = match (&e.end, e.length) {
            (Some((t, z)), _) if t.all_day == e.start.all_day => {
                if t.all_day { t.at - e.start.at } else { here(t.at, t.utc, z) - here(e.start.at, e.start.utc, &e.zone) }
            }
            (_, Some(n)) => n,
            _ if e.start.all_day => DAY,
            _ => 0,
        }
        .max(if e.start.all_day { DAY } else { 0 });
        let mut starts = match &e.rule {
            Some(r) => {
                // "Until" is said in UTC, the days in the event's zone.
                let mut r = r.clone();
                if let Some((u, true)) = r.until.filter(|_| !e.start.utc && !e.start.all_day) {
                    // As far off as this event's own zone is from here, and here from UTC.
                    let off = here(e.start.at, false, &e.zone) - e.start.at;
                    r.until = Some((zones(u, None) - off, false));
                }
                repeats(&r, e.start.at, to + DAY)
            }
            None => vec![e.start.at],
        };
        starts.extend(e.also.iter().map(|t| t.at));
        let gone = |t: i64| {
            let same = |x: &Time| x.at == t || x.all_day && x.at.div_euclid(DAY) == t.div_euclid(DAY) || x.utc && !e.start.utc && zones(x.at, None) == here(t, false, &e.zone);
            e.not.iter().any(same) || e.instead.is_none() && moved.iter().any(|(u, x)| *u == e.uid && same(x))
        };
        for t in starts {
            if gone(t) {
                continue;
            }
            let start = if e.start.all_day { t } else { here(t, e.start.utc, &e.zone) };
            let end = start + length;
            if start < to && (end > from || end == start && start >= from) {
                out.push(Event { title: if e.title.is_empty() { "Event".into() } else { e.title.clone() }, start, end, all_day: e.start.all_day, from: 0 });
            }
        }
    }
    out.sort_by_key(|e| (e.start, !e.all_day));
    out
}

/// How a day goes: "All day", "15:00", as a clock of `h24` writes it. Pure.
pub fn time_said(t: i64, h24: bool) -> String {
    let m = t.rem_euclid(when::DAY);
    let (h, m) = (m / 60, m % 60);
    if h24 { format!("{h:02}:{m:02}") } else { format!("{}:{m:02} {}", (h + 11) % 12 + 1, if h < 12 { "AM" } else { "PM" }) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cal(body: &str) -> String {
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:a\r\n{}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n", body.trim().replace('\n', "\r\n"))
    }

    /// Here is Berlin in winter: an hour ahead of UTC, six ahead of New York.
    fn zones(t: i64, z: Option<&str>) -> i64 {
        match z {
            None => t + 60,
            Some("America/New_York") => t + 360,
            _ => t,
        }
    }

    fn on(body: &str, from: &str, to: &str) -> Vec<String> {
        let d = |s: &str| when::date(s).unwrap() * DAY;
        events(&cal(body), d(from), d(to), &zones).iter().map(|e| if e.all_day { when::stamp(e.start)[..10].to_string() } else { when::stamp(e.start) }).collect()
    }

    #[test]
    fn one_event_in_its_zone() {
        let d = |s: &str| when::date(s).unwrap() * DAY;
        let e = events(&cal("SUMMARY:Lunch\\, with Ana\\nand Bo\nDTSTART;TZID=\"America/New_York\":20261226T080000\nDTEND;TZID=\"America/New_York\":20261226T093000\nBEGIN:VALARM\nDURATION:PT5M\nEND:VALARM"), d("2026-12-26"), d("2026-12-27"), &zones);
        assert_eq!(e.len(), 1);
        assert_eq!((e[0].title.as_str(), when::stamp(e[0].start).as_str(), e[0].end - e[0].start), ("Lunch, with Ana and Bo", "2026-12-26T14:00", 90));
        assert_eq!(on("DTSTART:20261226T100000Z\nDURATION:PT1H", "2026-12-26", "2026-12-27"), ["2026-12-26T11:00"]);
        // Folded, over several days, and seen from the middle of it.
        assert_eq!(on("SUMM\n ARY:Trip\nDTSTART;VALUE=DATE:20261224\nDTEND;VALUE=DATE:20261228", "2026-12-26", "2026-12-27"), ["2026-12-24"]);
        assert!(on("DTSTART;VALUE=DATE:20261224\nDTEND;VALUE=DATE:20261226", "2026-12-26", "2026-12-27").is_empty(), "its end is not in it");
        assert!(on("STATUS:CANCELLED\nDTSTART:20261226T100000Z", "2026-12-26", "2026-12-27").is_empty());
    }

    #[test]
    fn events_that_repeat() {
        let r = |rule: &str, start: &str, from: &str, to: &str| on(&format!("DTSTART:{start}\nRRULE:{rule}"), from, to).iter().map(|s| s[5..10].to_string()).collect::<Vec<_>>();
        assert_eq!(r("FREQ=WEEKLY;BYDAY=MO,WE;COUNT=3", "20261207T090000", "2026-12-01", "2027-02-01"), ["12-07", "12-09", "12-14"]);
        assert_eq!(r("FREQ=WEEKLY;INTERVAL=2", "20261207T090000", "2026-12-01", "2027-01-10"), ["12-07", "12-21", "01-04"]);
        assert_eq!(r("FREQ=MONTHLY;BYDAY=2TU", "20261013T090000", "2026-11-01", "2027-01-31"), ["11-10", "12-08", "01-12"]);
        assert_eq!(r("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1", "20261030T090000", "2026-11-01", "2027-01-31"), ["11-30", "12-31", "01-29"], "the last working day");
        assert_eq!(r("FREQ=MONTHLY", "20261031T090000", "2026-11-01", "2027-02-01"), ["12-31", "01-31"], "November has none");
        assert_eq!(r("FREQ=MONTHLY;BYMONTHDAY=-1", "20261031T090000", "2026-11-01", "2027-01-01"), ["11-30", "12-31"]);
        assert_eq!(r("FREQ=YEARLY", "19900117T000000", "2027-01-01", "2028-01-01"), ["01-17"]);
        assert_eq!(r("FREQ=DAILY;BYDAY=SA,SU;UNTIL=20261213T235900", "20261205T090000", "2026-12-01", "2027-01-01"), ["12-05", "12-06", "12-12", "12-13"]);
        assert!(r("FREQ=HOURLY", "20261205T090000", "2026-12-01", "2027-01-01").is_empty(), "not understood: left out");
    }

    #[test]
    fn days_left_out_and_moved() {
        assert_eq!(on("DTSTART:20261201T090000\nRRULE:FREQ=DAILY;COUNT=4\nEXDATE:20261202T090000,20261203T090000", "2026-12-01", "2027-01-01"), ["2026-12-01T09:00", "2026-12-04T09:00"]);
        let two = "DTSTART:20261201T090000\nRRULE:FREQ=DAILY;COUNT=2\nEND:VEVENT\nBEGIN:VEVENT\nUID:a\nRECURRENCE-ID:20261202T090000\nDTSTART:20261202T170000";
        assert_eq!(on(two, "2026-12-01", "2027-01-01"), ["2026-12-01T09:00", "2026-12-02T17:00"]);
    }

    #[test]
    fn anything_at_all_is_read_without_harm() {
        for t in ["", ":", "BEGIN:VEVENT", "BEGIN:VEVENT\nDTSTART:99999999T999999\nEND:VEVENT", "BEGIN:VEVENT\nDTSTART:2026é226\nEND:VEVENT", "BEGIN:VEVENT\nDTSTART:20261201\nRRULE:FREQ=WEEKLY;BYDAY=é\nEND:VEVENT", "BEGIN:VEVENT\nDTSTART:20261201\nRRULE:FREQ=MONTHLY;BYMONTHDAY=77\nEND:VEVENT"] {
            events(t, 0, i64::from(u32::MAX), &zones);
        }
        assert_eq!((time_said(905, true), time_said(905, false), time_said(5, false)), ("15:05".into(), "3:05 PM".into(), "12:05 AM".into()));
    }
}
