//! Time zones for calendars: what a time somewhere else is on the clock on the wall here. Calendars name zones as the rest of
//! the world does ("Europe/Berlin") or as Windows does ("W. Europe Standard Time"); Windows knows both.

use std::collections::HashMap;

use windows::Globalization::Calendar;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::Time::*;
use windows::core::HSTRING;

use super::when::{DAY, civil, day_of};
use crate::util;

fn to_system(t: i64) -> SYSTEMTIME {
    let (y, m, d) = civil(t.div_euclid(DAY));
    let r = t.rem_euclid(DAY);
    SYSTEMTIME { wYear: y.clamp(1601, 30_000) as u16, wMonth: m as u16, wDay: d as u16, wHour: (r / 60) as u16, wMinute: (r % 60) as u16, ..Default::default() }
}

fn from_system(s: &SYSTEMTIME) -> i64 {
    day_of(s.wYear as i64, s.wMonth as i64, s.wDay as i64) * DAY + s.wHour as i64 * 60 + s.wMinute as i64
}

/// Now, on the wall.
pub fn now() -> i64 {
    from_system(&unsafe { windows::Win32::System::SystemInformation::GetLocalTime() })
}

/// The zones met so far, by name (None: not a name Windows has).
#[derive(Default)]
pub struct Zones {
    windows: HashMap<String, Option<DYNAMIC_TIME_ZONE_INFORMATION>>,
    /// Those of the world's list, each as a calendar that is in it: making one takes longer than all that is asked of it.
    world: HashMap<String, Option<Calendar>>,
}

fn by_windows_name(name: &str) -> Option<DYNAMIC_TIME_ZONE_INFORMATION> {
    let mut i = 0;
    loop {
        let mut z = DYNAMIC_TIME_ZONE_INFORMATION::default();
        if unsafe { EnumDynamicTimeZoneInformation(i, &mut z) } != 0 {
            return None;
        }
        if util::from_wide(&z.TimeZoneKeyName).eq_ignore_ascii_case(name) {
            return Some(z);
        }
        i += 1;
    }
}

/// A calendar in a zone the world's list names.
fn by_world_name(name: &str) -> Option<Calendar> {
    let c = Calendar::new().ok()?;
    c.ChangeCalendarSystem(&HSTRING::from("GregorianCalendar")).ok()?;
    c.ChangeClock(&HSTRING::from("24HourClock")).ok()?;
    c.ChangeTimeZone(&HSTRING::from(name)).ok()?;
    Some(c)
}

/// A time in the calendar's zone, as UTC.
fn in_world(c: &Calendar, t: i64) -> Option<i64> {
    let (y, m, d) = civil(t.div_euclid(DAY));
    let r = t.rem_euclid(DAY);
    // The day last: a day the month before it does not have would be refused.
    c.SetDay(1).ok()?;
    c.SetYear(y as i32).ok()?;
    c.SetMonth(m as i32).ok()?;
    c.SetDay(d as i32).ok()?;
    c.SetHour((r / 60) as i32).ok()?;
    c.SetMinute((r % 60) as i32).ok()?;
    c.SetSecond(0).ok()?;
    // 100-ns ticks since 1601.
    Some(c.GetDateTime().ok()?.ticks().div_euclid(600_000_000) - 11_644_473_600 / 60)
}

impl Zones {
    /// UTC as the time here.
    fn here(&self, utc: i64) -> i64 {
        let mut out = SYSTEMTIME::default();
        match unsafe { SystemTimeToTzSpecificLocalTimeEx(None, &to_system(utc), &mut out) } {
            Ok(()) => from_system(&out),
            Err(_) => utc,
        }
    }

    /// `t` in `zone` (None: UTC) as the time here. In a zone nobody knows it is taken as it is written.
    pub fn local(&mut self, t: i64, zone: Option<&str>) -> i64 {
        let Some(name) = zone else { return self.here(t) };
        if name.eq_ignore_ascii_case("utc") || name.eq_ignore_ascii_case("gmt") || name == "Etc/UTC" {
            return self.here(t);
        }
        let z = *self.windows.entry(name.to_string()).or_insert_with(|| by_windows_name(name));
        if let Some(z) = z {
            let mut utc = SYSTEMTIME::default();
            return match unsafe { TzSpecificLocalTimeToSystemTimeEx(Some(&z), &to_system(t), &mut utc) } {
                Ok(()) => self.here(from_system(&utc)),
                Err(_) => t,
            };
        }
        let c = self.world.entry(name.to_string()).or_insert_with(|| by_world_name(name)).clone();
        c.and_then(|c| in_world(&c, t)).map(|u| self.here(u)).unwrap_or(t)
    }
}
