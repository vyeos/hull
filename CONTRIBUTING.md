# Contributing to Hull

Thank you for wanting to. Bug reports, ideas, themes, fixes and features are all welcome.

## Reporting a bug

[Open an issue](https://github.com/vyeos/hull/issues/new/choose) and say what you did, what happened and what you expected.
Your Windows version, your screens and their scaling often matter, because Hull has not met many PCs yet.

Hull writes what it does to standard error. To see it, start it from a terminal that stays open:

```powershell
hull stop
& "$env:LOCALAPPDATA\Programs\Hull\hull.exe" --all 2> hull.log
```

It can name your apps, so read it before you share it. Notification texts are never in it.

## Building

You need Windows 11, [Rust](https://rustup.rs) (stable) and the Visual Studio C++ build tools.

```powershell
cargo build --release
cargo test
.\target\release\hull.exe                 # takes over, as the settings say
.\target\release\hull.exe --osd --for 60  # only some parts, and stops by itself
```

Stop an installed Hull first (`hull stop`): two of them would fight over the same keys.

If your build crashes with the taskbar hidden, its guard process brings the taskbar back. If not, run `hull --restore`, or
end and restart `explorer.exe` from Task Manager (<kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>Esc</kbd> always works).

## Finding your way around

| Where | What |
|---|---|
| `src/ui/` | Hull's windows, one file each: `topbar`, `taskbar` (the dock), `launcher` (search), `quick` (the control centre), `notif`, `overview` (Task View), `switcher` (Alt+Tab), `settings/` |
| `src/ui/draw.rs` | Everything is drawn through this: Direct2D into layered windows, colours, text, icons |
| `src/ui/anim.rs` | Motion, and the rules for it |
| `src/ui/config.rs` | The settings and their file |
| `src/ui/commands.rs` | The one list of commands that search, shortcuts and `hull run` share |
| `src/ui/looks.rs` | The themes |
| `src/sys/` | Windows itself: the tray, keys, tasks, sound, Wi-Fi, Bluetooth, notifications |
| `src/cli/` | The `hull` command |
| `src/selftest.rs` | Tests that drive real windows with real input |
| `media/` | Makes the pictures and the launch video |

[docs/GUIDE.md](docs/GUIDE.md) describes each part as a user sees it, and [docs/RESEARCH.md](docs/RESEARCH.md) how Windows
does it underneath. Read the part you are about to change: much of this is undocumented, and the notes say what was tried.

### Good first changes

- **A theme**: one line in `src/ui/looks.rs`. Check it with `cargo test`, which measures that its text can be read.
- **A command**: one line in `COMMANDS` and one arm in `run`, in `src/ui/commands.rs`. It is then in search, in the
  shortcuts and in `hull run`.
- **A page of Windows' settings** the search misses: `PAGES` in `src/ui/launcher.rs`.

## Things Hull cares about

- **It always gives Windows back.** Anything Hull hides or changes is undone when it stops, and by the guard when it
  crashes. If you change something in Windows, add the way back in the same change.
- **It stays out of the way.** Nothing runs while nothing happens: no polling where Windows can tell us, no drawing when
  nothing changed. Slow calls go to a worker thread, never on the UI thread.
- **It stays small.** A new dependency needs a good reason. Hull has one: the `windows` crate and its family.
- **It stays private.** No network requests but those somebody switched on themselves (updates, the weather of a place they named, calendars they added), all of them through `src/sys/web.rs`, and notification texts, window titles and network names never go to the log.
- **Motion is short** (under 300 ms), and nothing a key opens animates.
- **Words are plain.** Say what a thing does, in the interface and in the code.

## Sending a change

1. For anything large, open an issue first, so nobody does work that cannot go in.
2. Keep a change to one thing, in the style of the code around it.
3. Run `cargo test`. If you touched the tray, the keys or the takeover, run that part's self-test too
   (`cargo run --release -- selftest`, then `keys --edge`, `tray`, `panels`, `takeover`). They type real keys and move real
   windows for a minute, so leave the PC alone meanwhile.
4. Say in the pull request how you tried it, with a picture if it can be seen. `hull --shots <folder>` takes pictures of
   Hull's windows alone.

By contributing you agree that your work is released under Hull's [MIT license](LICENSE).
