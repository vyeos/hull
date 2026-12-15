//! `hull` as typed in a terminal. Hull itself is a windowed program, and terminals do not wait for those: this small
//! console program passes the words on to the `hull.exe` beside it, waits, and returns its exit code. Hull puts a copy of
//! it next to itself as `hull.com`, which Windows finds before `hull.exe` when `hull` is typed.

use std::os::windows::process::CommandExt;
use std::process::{Command, exit};

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let Some(exe) = std::env::current_exe().ok().map(|p| p.with_file_name("hull.exe")) else { exit(1) };
    let mut c = Command::new(&exe);
    // Options only (`hull --all`): Hull itself, which stays; the terminal is not held.
    let first = args.first().map(|a| a.to_string_lossy().into_owned()).unwrap_or_default();
    let stays = first.starts_with("--") && !["--help", "--version", "--restore", "--json"].contains(&first.as_str());
    if args.is_empty() {
        c.arg("help");
    } else {
        c.args(&args);
    }
    if stays {
        const DETACHED_PROCESS: u32 = 8;
        match c.creation_flags(DETACHED_PROCESS).spawn() {
            Ok(_) => exit(0),
            Err(e) => fail(&exe, e),
        }
    }
    match c.status() {
        Ok(s) => exit(s.code().unwrap_or(1)),
        Err(e) => fail(&exe, e),
    }
}

fn fail(exe: &std::path::Path, e: std::io::Error) -> ! {
    eprintln!("hull: could not start {}: {e}", exe.display());
    exit(1)
}
