<p align="center"><img src="assets/hull-256.png" width="96" alt="Hull's logo"></p>

<h1 align="center">Hull</h1>

<p align="center">A new shell for Windows 11, written in Rust.<br>
A dock, a top bar, one search box, a control centre, notifications and Task View, in place of the taskbar and Start.</p>

<p align="center">
  <a href="https://github.com/vyeos/hull/releases/latest"><img src="https://img.shields.io/github/v/release/vyeos/hull?label=download&color=7c8cff" alt="Download the latest release"></a>
  <a href="https://github.com/vyeos/hull/actions/workflows/ci.yml"><img src="https://github.com/vyeos/hull/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/vyeos/hull?color=7c8cff" alt="MIT license"></a>
</p>

<p align="center">
  <a href="https://github.com/vyeos/hull/releases/download/v1.0.0/hull-launch.mp4"><img src="docs/launch.webp" width="960" alt="Hull in half a minute: the desktop, search, the control centre, notifications, nine themes, the dock on every edge, and Task View"></a><br>
  <sub>Everything in it is Hull's own drawing. <a href="https://github.com/vyeos/hull/releases/download/v1.0.0/hull-launch.mp4">Watch it with sound</a>.</sub>
</p>

- **Small.** One 3.5 MB program. No Electron, no web view, no background services.
- **Private.** No telemetry, no account. Hull goes online only for what you switch on yourself: updates, the weather in a
  town you name, a calendar address you give it.
- **Reversible.** Quit Hull and Windows' taskbar, Start and everything else is back as it was, even after a crash.
- **Yours.** Ten themes, every item where you want it and in the size you like, every edge of the screen, and one plain settings file that applies as you save it.

## Install

Download [**hull-windows-x64-setup.exe**](https://github.com/vyeos/hull/releases/latest/download/hull-windows-x64-setup.exe)
and run it. It needs Windows 11 on an x64 PC, and no administrator rights.

To update, press **Check** in Settings > System, or switch on **Update automatically** there (it is off at first).

Or install from a terminal (run it again to update):

```powershell
irm https://raw.githubusercontent.com/vyeos/hull/main/scripts/install.ps1 | iex
```

There is also a [portable zip](https://github.com/vyeos/hull/releases/latest/download/hull-windows-x64.zip).

> [!NOTE]
> Hull is not code-signed yet, so Windows may say it "protected your PC". Choose **More info**, then **Run anyway**.
> Each release lists its checksums in `SHA256SUMS`, and is built from its tag by [this workflow](.github/workflows/release.yml).

**To leave Hull:** right-click the start button and choose **Quit Hull**, or press <kbd>Win</kbd> and type `quit`. Or run
`hull stop`. If anything ever stays hidden, `hull --restore` brings it back. Uninstall it from Windows' Settings > Apps.

## What you get

### One box for everything

<kbd>Win</kbd> opens it. Apps, files, windows, Windows' settings, Hull's own commands and sums, in one list.
Type `?` for the prefixes that narrow it down: `>` commands, `/` files, `@` windows, `;` clipboard, `#` themes, `=` maths,
`+` something to do or an appointment. Files on every disk Windows indexes, the web as the last row, `timer 25 tea`, and a
right click for the rest: run as administrator, pin, show in folder, uninstall.

<img src="docs/screenshots/search.webp" width="900" alt="The search box over the desktop, listing apps, commands and settings for 're'">

### A control centre you arrange

<kbd>Win</kbd> <kbd>A</kbd>. Wi-Fi and Bluetooth with their lists in place, sound for each app, brightness, what is playing,
projecting, keyboard layouts and more. Click the pencil and drag things about; drag a control out onto the bar or the dock.
<kbd>Tab</kbd>, the arrows and <kbd>Enter</kbd> work it without a mouse.

<img src="docs/screenshots/control-centre.webp" width="900" alt="The control centre with toggles, brightness, volume and what is playing">

### An island and items that tell you things

A running timer, your next appointment, a sign-in code to copy, a dot while something uses the microphone or the camera: they
show beside the clock while they matter. Weather, processor, memory, disk, network, timer, to-dos, the next event and how much
of your AI plans is left go on the bar, on the dock or into the control centre, each small, medium or large. A screenshot
waits under the bar for a few seconds: drag it into any window, or draw on it first.

### Ten looks, and your own

Each sets the colours, the fonts, how round corners are and how much of your wallpaper shows through. One takes its colours
from the wallpaper itself. Change anything after that.

### A dock and a bar for any edge

Bottom, top, left or right, floating islands or one bar, always there or hidden until you touch the edge. One tile per app,
live previews, unread dots, pinned apps, optional magnification. Settings shows a picture of your screen: drag items where
you want them.

<img src="docs/screenshots/settings-layout.webp" width="900" alt="The Layout page of Hull's settings, with a picture of the screen to drag items on">

### And the rest

| | |
|---|---|
| **Notifications** | Slide out of the clock and collect behind the bell. Do not disturb, and a dot on the app's tile |
| **Task View** | Every window, live, and your virtual desktops |
| **Alt+Tab** | With live previews, and <kbd>Alt</kbd> <kbd>`</kbd> for one app's windows. Type to narrow it, 1 to 9 to go there, <kbd>Delete</kbd> to close one |
| **Snap layouts** | <kbd>Win</kbd> <kbd>Z</kbd>, or drag a window to the top |
| **Clipboard history** | <kbd>Win</kbd> <kbd>V</kbd>. Texts and pictures, with a preview and a search. Saved encrypted on your PC; what password managers mark private is skipped |
| **Shelf** | Drag files onto the dock to hold them there, from as many places as you like, then drag them all out where you need them |
| **Colour picker** | <kbd>Win</kbd> <kbd>Shift</kbd> <kbd>C</kbd>. Any colour on the screen as hex, RGBA, OKLCH or HSL |
| **Tray icons** | All your programs' icons, on the bar or behind an arrow |
| **Volume and brightness** | A small pop-up of Hull's instead of Windows'. External screens too, over their cable |
| **Coding agents** | The island says when Claude Code or Codex is done or waits for you |
| **Trackpad** | Three-finger tap for search, four for notifications. Swipe up for Task View, three fingers sideways to switch windows, four to switch desktops |

<p>
<img src="docs/screenshots/task-view.webp" width="445" alt="Task View with four windows and four desktops">
<img src="docs/screenshots/notifications.webp" width="445" alt="The notification panel">
</p>

## Shortcuts

| Keys | |
|---|---|
| <kbd>Win</kbd> | Search |
| <kbd>Win</kbd> <kbd>A</kbd> | Control centre |
| <kbd>Win</kbd> <kbd>N</kbd> | Notifications |
| <kbd>Win</kbd> <kbd>Tab</kbd> | Task View |
| <kbd>Win</kbd> <kbd>V</kbd> | Clipboard history |
| <kbd>Win</kbd> <kbd>Shift</kbd> <kbd>C</kbd> | Colour picker |
| <kbd>Win</kbd> <kbd>Z</kbd> | Snap layouts |
| <kbd>Win</kbd> <kbd>1</kbd> … <kbd>9</kbd> | Apps on the dock |
| <kbd>Win</kbd> <kbd>X</kbd> | Power menu |

All of them, and dozens of commands without keys, can be changed in Settings > Shortcuts.
Rest on an icon to see its name and its keys.

## From a terminal

`hull` does what the shell does, for scripts and agents. Every command takes `--json`.

```powershell
hull theme harbour
hull set dock.edge left
hull notify "Build finished" "0 errors" --app Cargo
hull timer 25 tea
hull items size weather l
hull run overview
hull help
```

Everything in Settings lives in one file, `%APPDATA%\Hull\hull.toml`. Hull applies a saved change at once, so your setup
can live with your dotfiles.

## How it works

Hull runs beside Explorer, hides the parts it replaces and takes over their jobs: the tray, the Windows key, Alt+Tab,
notification banners. Explorer keeps running out of sight, because Store apps need it, and the desktop and File Explorer stay
Windows' own. A small guard process watches Hull; if Hull ever dies, it brings the taskbar back.

Hull's windows are drawn with Direct2D and DirectWrite, only when something changes. At rest it uses about 1% of one core or
less. It keeps about 60 MB of memory for itself, so that it answers at once however long it was idle.

[The guide](docs/GUIDE.md) has every part and setting in detail. [RESEARCH.md](docs/RESEARCH.md) is what was learnt about
how a Windows shell works, which is mostly written down nowhere else.

## What to know before you install

- It is made and used daily on one laptop. The code for several screens is there, but nobody has tried it on a second one yet.
- Windows' Widgets board and the <kbd>Win</kbd> <kbd>Shift</kbd> <kbd>S</kbd> screenshot tool stay Windows' own.
- Other programs that replace the taskbar or hook the same keys will fight with Hull. Use one at a time.

Something wrong? [Open an issue](https://github.com/vyeos/hull/issues/new/choose).

## Build it

With [Rust](https://rustup.rs) and the Visual Studio C++ build tools:

```powershell
git clone https://github.com/vyeos/hull
cd hull
cargo build --release
.\target\release\hull.exe
```

Want to change something? [CONTRIBUTING.md](CONTRIBUTING.md) shows you around.

## Thanks

Hull learnt a great deal from [RustyFiles](https://github.com/gelenmedya/rustyfiles) (MIT), whose notes on running a shell
beside Explorer are the best there are, and from [ManagedShell](https://github.com/cairoshell/ManagedShell) and
[Cairo Desktop](https://github.com/cairoshell/cairoshell) (Apache-2.0). The way Windows' own volume pop-up is kept away comes
from the Windhawk mod "hide-volume-brightness-osd".

The other apps in the pictures are [Still](https://github.com/vyeos/still), [Reel](https://github.com/vyeos/reel),
[Leaf](https://github.com/vyeos/leaf) and [Hush](https://github.com/vyeos/hush).

MIT licensed. Hull comes with [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono), under the SIL Open Font
License (see `assets/fonts`).
