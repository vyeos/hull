//! How busy the PC is: processor, memory, disks and network. Each reading is compared with the one before, so whoever wants
//! them keeps a `Meter`. A reading takes a millisecond or two; it is made only while something shows it.

use std::time::Instant;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::core::HSTRING;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Disk {
    pub letter: char,
    pub free: u64,
    pub total: u64,
}

impl Disk {
    /// How full it is, 0 to 1.
    pub fn full(&self) -> f32 {
        if self.total == 0 { 0.0 } else { 1.0 - self.free as f32 / self.total as f32 }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Load {
    /// 0 to 1.
    pub cpu: f32,
    pub memory: f32,
    pub memory_used: u64,
    pub memory_total: u64,
    /// The disks inside the PC, by letter.
    pub disks: Vec<Disk>,
    /// Bytes a second.
    pub down: u64,
    pub up: u64,
}

#[derive(Default)]
pub struct Meter {
    /// Idle and all processor time so far.
    cpu: Option<(u64, u64)>,
    net: Option<(u64, u64, Instant)>,
}

fn ticks(f: FILETIME) -> u64 {
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
}

/// The busy part of the time between two readings (idle, all). Pure.
fn busy(before: (u64, u64), now: (u64, u64)) -> f32 {
    let (idle, all) = (now.0.saturating_sub(before.0), now.1.saturating_sub(before.1));
    if all == 0 { 0.0 } else { (1.0 - idle as f32 / all as f32).clamp(0.0, 1.0) }
}

fn cpu_times() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = Default::default();
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    // The kernel's time has the idle time in it.
    Some((ticks(idle), ticks(kernel) + ticks(user)))
}

/// Bytes received and sent so far, over every adapter that is a real one (a VPN's goes over it, and would count twice).
fn traffic() -> Option<(u64, u64)> {
    unsafe {
        let mut t: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        GetIfTable2(&mut t).ok().ok()?;
        let rows = std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize);
        let out = rows
            .iter()
            // Bit 0: hardware. Bit 1: a filter on another one, with the same bytes.
            .filter(|r| r.OperStatus == IfOperStatusUp && r.InterfaceAndOperStatusFlags._bitfield & 0b11 == 1)
            .fold((0u64, 0u64), |a, r| (a.0 + r.InOctets, a.1 + r.OutOctets));
        FreeMibTable(t as *const _);
        Some(out)
    }
}

pub fn disks() -> Vec<Disk> {
    const FIXED: u32 = 3;
    let have = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| have & 1 << i != 0)
        .filter_map(|i| {
            let letter = (b'A' + i) as char;
            let root = HSTRING::from(format!("{letter}:\\"));
            let (mut free, mut total) = (0u64, 0u64);
            unsafe {
                if GetDriveTypeW(&root) != FIXED {
                    return None;
                }
                GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut total), None).ok()?;
            }
            (total > 0).then_some(Disk { letter, free, total })
        })
        .collect()
}

impl Meter {
    pub fn read(&mut self) -> Load {
        let mut l = Load { disks: disks(), ..Default::default() };
        if let Some(now) = cpu_times() {
            l.cpu = self.cpu.map(|b| busy(b, now)).unwrap_or(0.0);
            self.cpu = Some(now);
        }
        let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() {
            l.memory_total = m.ullTotalPhys;
            l.memory_used = m.ullTotalPhys.saturating_sub(m.ullAvailPhys);
            l.memory = l.memory_used as f32 / m.ullTotalPhys.max(1) as f32;
        }
        if let Some((down, up)) = traffic() {
            let now = Instant::now();
            if let Some((d, u, at)) = self.net {
                let s = now.duration_since(at).as_secs_f64().max(0.001);
                // An adapter that went took its bytes along.
                (l.down, l.up) = ((down.saturating_sub(d) as f64 / s) as u64, (up.saturating_sub(u) as f64 / s) as u64);
            }
            self.net = Some((down, up, now));
        }
        l
    }
}

/// "3.2 GB", "640 KB". Pure.
pub fn size(b: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 || v >= 99.5 { format!("{v:.0} {}", UNITS[u]) } else { format!("{v:.1} {}", UNITS[u]) }
}

/// A speed in as few letters as say it: "3.2M", "640K", "0". Pure.
pub fn speed(b: u64) -> String {
    if b < 1024 {
        return "0K".into();
    }
    let s = size(b);
    s.trim_end_matches('B').replace(' ', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_is_what_is_not_idle() {
        assert_eq!(busy((100, 200), (150, 300)), 0.5);
        assert_eq!(busy((100, 200), (100, 200)), 0.0, "read twice at once");
        assert_eq!(busy((0, 0), (0, 10)), 1.0);
    }

    #[test]
    fn sizes_are_short() {
        assert_eq!((size(0), size(640 << 10), size(3435973836)), ("0 B".into(), "640 KB".into(), "3.2 GB".into()));
        assert_eq!((speed(100), speed(3355443), speed(700 << 10)), ("0K".into(), "3.2M".into(), "700K".into()));
        assert_eq!(size(1000 << 20), "1.0 GB", "never four digits");
    }

    #[test]
    fn a_reading_makes_sense() {
        let mut m = Meter::default();
        m.read();
        let l = m.read();
        assert!((0.0..=1.0).contains(&l.cpu) && l.memory > 0.0 && l.memory <= 1.0);
        assert!(l.memory_used <= l.memory_total);
    }
}
