# Hull in detail

Every part, every setting and how it all works. The short version is the [README](../README.md); how each part of a
Windows shell works, and what was tried, is in [RESEARCH.md](RESEARCH.md).

## The design: Studio

Near-black zinc, hairline borders, one accent (#7c8cff by default, six to choose from in Settings) that only ever means "on" or "selected", Segoe UI Variable with
fixed-width numbers, [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) for keys (it is in the program, so nothing needs installing). Every window is drawn with Direct2D and DirectWrite into a per-pixel-alpha
layered window, so corners are rounded, shadows are soft and clicks pass through the transparent parts.

| Part | What it is |
|---|---|
| Top bar | Items in three parts you arrange in Settings (desktops, app in front, the island, a clock, a search button, now playing, tray icons, the keep-awake cup, Wi-Fi/sound/battery as one button, the bell). By default: virtual-desktop switcher (click a number to move there), the app in front, tray icons (the ones Windows would show on its taskbar; the rest behind an arrow, or all of them), a cup while Keep awake is on, network, volume and battery buttons (each with its own hover and press) that open the control centre, and a bell |
| Island | A black pill at the top centre: date and time; it widens for volume and brightness, grows for a notification, and shows short confirmations ("Wi-Fi off"). Click it for the notifications panel |
| Dock | Floating strip at the bottom: a start button (Windows' four panes, a search glass, or your own picture) that opens the search palette, then one tile per app with its icon (Store apps and Settings included), however many windows it has; a bar marks the app in front, two dots an app with several windows, tiles lift on hover. Small, medium or large; always shown or auto-hidden |
| Search palette | Apps, files and Hull commands (lock, sleep, settings, dark mode, Wi-Fi, Bluetooth, focus...) in one box; no animation, since a key opens it |
| Control centre | Wi-Fi, Bluetooth, Airplane, Focus; dark mode, Keep awake (the PC and screen stay on), night light, Hull settings; Windows' power mode (efficiency, balanced, performance); brightness and volume sliders (drag or scroll); now playing with the video's or album's thumbnail; battery, lock, settings, and a power row that asks for a second press |
| Notifications | Each app's own logo, and Windows' own symbols (Wi-Fi, Bluetooth, USB...) on a tinted tile; newest first; scrolls with the wheel; a cross on each card and Clear all (gone at once, and from Windows' list where Windows allows it) |
| Hull Settings | An app window of its own, in the dock and Alt+Tab, that can be resized. Six pages (Layout, Look, Control centre, Notifications, Shortcuts, System), a search over every setting, a picture of the screen to arrange the dock and the top bar in, a colour picker, a mark on what was changed, and Undo. See Settings below |
| Alt+Tab | A grid of cards with each program's icon. Alt+` does the same with only the windows of the app in front |

The desktop is Windows' own: Hull covers nothing of it. (In Shell mode, where Explorer does not run, Hull shows only the
wallpaper.)

Hull draws on the processor, not the graphics card: that takes less memory and is faster here (see `ON_THE_CPU` in
`src/ui/draw.rs`).

Motion follows a few rules: ease-out for things that appear, ease-in-out for things that move, under 300 ms, closing
faster than opening, nothing grows from nothing, nothing a key opens animates, and with Windows' "Animation effects" off
nothing moves at all. The top bar, island and dock hide while a full-screen app is in front.

Focus and Airplane are Hull's own: Focus keeps notifications out of the island (they still collect in the panel);
Airplane switches both radios off and back to how they were.

## Settings

Everything Hull Settings changes is saved to one plain TOML file, `%APPDATA%\Hull\hull.toml`, and applied at once. Hull
watches the file, so a change saved by hand, or by an agent, applies the same way. A save that is cut short leaves the
settings as they were. Open Settings from the control centre, the search palette ("Hull settings"),
or `hull settings` (which starts Hull with the saved settings when it is not running).

```toml
[look]
accent = "#7c8cff"
background = "#141417"   # panels and bars; every grey and border is mixed from it and the foreground
foreground = "#fafafa"   # text and icons (a light background and dark foreground give a light theme)
font = ""                # "" = Segoe UI Variable; any installed family
corners = "soft"         # sharp | soft | round
mono_font = ""           # "" = JetBrains Mono
text_size = 100          # percent, 80..130
clock_24h = true
reduce_motion = false
glass = 0                # 0..100: how much of the blurred wallpaper shows through panels and bars
wallpaper_colours = false # true: background, text and accent come from the wallpaper

[dock]
auto_hide = false
hide_delay = 500         # ms it stays after the pointer leaves
instant = false          # auto-hidden, it comes and goes at once: no slide, no hide_delay
hide_minimized = false   # true: minimized windows are not on the dock
preview_minimized = false # true: they show their last picture in previews and Alt+Tab
size = "medium"          # small | medium | large
start_button = "windows" # windows | search | hull | image | none
edge = "bottom"          # bottom | top | left | right
style = "islands"        # islands | bar
align = "center"         # where the apps sit: start | center | end
left = []                # items beside the dock's apps
right = []
far_left = []            # items at the far ends of its edge
far_right = []
start_image = ""         # a PNG, JPEG, ICO or BMP
attention = true         # light up the tile of an app that flashes for you
shelf = "auto"           # holds dragged files: auto (its tile shows while needed) | always | off
shelf_keep = false       # true: what is dragged out of it stays on it too
pinned = []              # programs' paths, or Store apps' IDs ("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App")

[topbar]
auto_hide = false
hide_delay = 500
instant = false
edge = "top"             # top | bottom | left | right
# Items: desktops, app, island, clock, search, media, tray, awake, control (the control centre), bell, cpu, memory, disk,
# network, weather, timer, event, todo, in-use, limits, and most of the control centre's controls
left = ["desktops", "app"]
center = ["island"]
right = ["tray", "awake", "control", "bell"]
tray = "windows"         # windows (Windows' choice, the rest behind an arrow) | all
tray_show = []           # programs always on the bar, e.g. ["discord.exe"]
tray_hide = []           # programs always behind the arrow
tray_order = []          # the order tray icons were dragged into

[items]
sizes = ["cpu:l", "bell:s"]  # items in another size than they come in (s, m, l)

[island]
shows = ["timer", "event", "in-use", "codes", "shots", "agents"]  # and "media"

[search]
everywhere = true        # files on every disk Windows keeps an index of
web = "google"           # google | duckduckgo | bing | brave | off

[weather]
place = ""               # empty: nobody is asked
at = ""                  # where that is, filled in by Hull
fahrenheit = false

[calendar]
calendars = []           # .ics files or https addresses, only read
remind = 10              # minutes before an appointment; 0: never

[popups]
dnd = false              # do not disturb: notifications go quietly to the panel

[clipboard]
history = true           # Win+V lists what was copied
max_entries = 200        # 10 to 1000; pinned ones do not count
keep_days = 30           # 0: always; pinned ones stay

[picker]
format = "hex"           # how the colour picker writes a colour: hex | rgba | oklch | hsl
left_click = "copy"      # copy (in that format) | values (shows every format) | both
right_click = "values"   # values | copy | cancel

[updates]
automatic = false        # ask GitHub once a day, and update while nobody is at the PC

[control_centre]
controls = ["wifi:m", "bluetooth:m", "dark", "volume", "|", "mixer:xl"]  # sizes s, m, l, xl; "|" begins a page

[trackpad]
three_finger_click = "search"         # none, search, notifications, control, calendar, overview, desktop, switch-windows,
four_finger_click = "notifications"   # desktop-next, desktop-previous, play, next, previous, volume-up, volume-down
three_finger_left = "switch-windows"  # swipes: also _right, _up, _down, and four_finger_...

[keys]                   # only what differs from the defaults
calendar = ["Win+C"]

[state]                  # switches as they were left, the same when Hull starts again
keep_awake = false
airplane = false
airplane_off = []        # the radios airplane mode turned off

[takeover]
enabled = true           # Hull replaces every visible part of Windows' shell; applies on restart
alt_tab = true           # each part, with take-over on (off: Windows keeps that part)
win_keys = true
banners = true
osd = true
```

The Settings window has seven pages:

| Page | What is on it |
|---|---|
| Layout | A picture of the screen: click an item to choose where it goes, drag it along, across to the other bar, or to the middle to take it away. Below it, what can be added, then the settings of the dock or the top bar |
| Look | Themes, colours (also from the wallpaper), glass, fonts, text size, corners, motion |
| Control centre | Which controls it has, and where its button is |
| Island and extras | What the island shows, the weather's place, calendars and reminders, what search finds |
| Notifications | Do not disturb, where notifications and volume appear |
| Shortcuts | The trackpad's taps and swipes, and every command's keys |
| System | What Hull replaces, starting at sign-in, the clipboard, the colour picker, updates, the settings file |

- **Search** (the field at the top, Ctrl+F, or just type) finds every setting, item, theme and shortcut, with its control
  right there.
- The **"i"** beside a name explains it while the pointer is on it (F1 does the same for the control the keyboard is on). A row that does nothing with the current choices is hidden.
- A **small mark** says a setting was changed; click it to put that one back. **Reset page** puts the page back (pinned
  apps stay). **Undo** (Ctrl+Z) takes back the last change made in the window, and nothing that changed elsewhere since.
- What needs a new start says so once, in a **bar along the bottom** with "Restart now".
- **Keys**: Tab and the arrows go through everything, Space or Enter presses, left and right change a choice or a slider,
  Delete puts a setting back (or takes an item off), Ctrl+left and right move an item in the picture, Ctrl+Tab or
  Ctrl+1 to 7 change the page, Esc leaves the search, then the window.

**Updates** (Settings > System) are off at first, and Hull then goes online only when you press Check. With "Update
automatically" on, Hull asks GitHub once a day for a newer release. Once nobody has touched the PC for five minutes and
nothing is full-screen, it downloads the installer, compares it with the release's `SHA256SUMS` and runs it. The dock and
the bar are gone for a few seconds, then the new Hull starts. Only a Hull that its installer put there can do this, not the
portable zip or your own build.

Before the installer runs, Hull puts a copy of itself aside (`%LOCALAPPDATA%\Hull\previous`), which waits for the new one. If
that does not come up within 45 seconds, or dies or hangs in its first 20, the copy puts the old Hull back and starts it.
Settings then says so, and that version is not put in again by itself.

`hull settings <page>` and `hull reset <page>` take the ids `layout`, `look`, `control`, `extras`, `notifications`, `shortcuts` and
`system`; the earlier names (`appearance`, `dock`, `topbar`, `items`, `general`) still work.

## Themes

Settings > Look, `#` in the search, or `hull theme <name>`. A theme sets the background, foreground, accent, fonts,
corners and glass together; change any of them afterwards and the mix is your own.

| Theme | Look |
|---|---|
| Studio | Graphite and indigo: Hull as it comes |
| Wallpaper | The colours of your wallpaper, behind frosted glass |
| Harbour | Deep water before dawn, with a cold light on it |
| Nocturne | A violet night, round and a little see-through |
| Ember | Charcoal with the last of the fire in it |
| Phosphor | A green terminal, square |
| Monolith | Black and white, nothing else |
| Porcelain | Clean and light, with a clear blue |
| Broadsheet | Newsprint and ink, set in a book face |
| Sorbet | Pale rose and berry, soft all over |

**Glass** is your wallpaper, blurred, behind every panel and bar: not what is on the windows under them, which would have to be
taken from the screen at every moment. **Colours from my wallpaper** takes a background, a text colour and an accent from the
picture, as light or dark as your apps are, and keeps text easy to read whatever the picture. Both follow the wallpaper when it
changes. Solid-colour desktops have no picture, so there is no glass on them.

A **backdrop** (Ink, Slate, Midnight, Void, Paper, Snow) changes only the background and foreground. Hull's logo takes
the theme's corners too.

## Where things go

- The **dock and the top bar** each sit on any edge of the screen. Put one where the other is and the other moves across.
  The island needs the top edge.
- **Items** go in seven places: the bar's left, centre and right, the dock's two sides, and its two far ends (Settings >
  Layout, dragging, or `hull items`).
- A dock or bar with **nothing on it** is hidden, and Settings says so. It comes out while something is dragged, with a
  place to drop it.
- A dock or bar stays out while a panel opened from it is open. Every panel opens the same distance (10 px) from the dock
  or bar that holds its button, also when a shortcut opened it, and the button closes it again.

- **Sizes**: right-click an item, or click it in the picture in Settings. Small is a picture (with a ring for how full
  something is), medium has the number, large has more: a graph, a name, a slider for the volume and the brightness, the
  buttons of what plays. At the sides of the screen nothing is large, and where a bar is too short for
  everything on it, large items become medium and then small until they fit.

## Items that tell something

Nothing is read or asked for an item that is nowhere. Each opens its page of the control centre.

| Item | What it tells |
|---|---|
| Processor, Memory, Disk space, Network | Read every two seconds while one of them shows. The page has a graph of two minutes and every disk |
| Weather | From [Open-Meteo](https://open-meteo.com/), every half hour, once you name a town (Settings, or `weather Lisbon` in the search). It is told the place and nothing else |
| Timer | `timer 25 tea` in the search, `hull timer 25 tea`, or its page. It goes on while the PC sleeps and while Hull starts again |
| To-do list | `+ send the invoice` in the search. Kept in `%LOCALAPPDATA%\Hull\plans.json` |
| Next event | Hull's own (`+ dentist tomorrow 15:00`) and those of calendars you add. The clock's calendar shows them by day |
| Microphone and camera | Which programs use one of them now, as Windows itself notes it |
| AI limits | How much of a plan is used (see below) |

**Calendars** are only read, from an `.ics` file or an https address (Google Calendar: Settings, your calendar, "Secret address
in iCal format"; Outlook and iCloud have the same). Repeating events and time zones are understood.

## The island

Beside the date and time it shows what matters now: a code to copy, a running timer, an appointment within half an hour, what
uses the microphone or the camera, and what plays if you like. Two at most, the most pressing first; each can be clicked, and
each can be switched off (Settings > Island and extras).

- **Sign-in codes** are found in notifications on this PC, kept in memory for a minute, and written nowhere.
- **Screenshots** taken with Win+Shift+S or Print Screen wait on a card under the bar for seven seconds. Drag it into any
  window that takes a file, click it to draw (pen, marker, arrow, box; Ctrl+Z, Enter copies), or save it.

## AI plan limits and coding agents

What is on this PC already is read; Hull asks nobody and reads no key.

- **Codex** writes its limits into its sessions, and Hull finds them there.
- **Claude Code** gives them to its status line. In `~/.claude/settings.json`:

```json
{
  "statusLine": { "type": "command", "command": "hull limits claude" },
  "hooks": {
    "Stop": [{ "hooks": [{ "type": "command", "command": "hull agent" }] }],
    "Notification": [{ "hooks": [{ "type": "command", "command": "hull agent" }] }]
  }
}
```

  The two hooks have the island say when it is done or waits for you. For Codex, in `~/.codex/config.toml`:
  `notify = ["hull", "agent"]`.
- **Anything else** can write a file into `%LOCALAPPDATA%\Hull\limits`, such as
  `{"name": "Budget", "windows": [{"label": "Tokens", "used": 40, "of": 200}]}`.

## Names and keys

- **Rest on an icon** for half a second and its name shows, with its shortcut: on the bar and at the dock's ends, for tray
  icons (their program's own tip), pinned apps that are not running, and the control centre's buttons that have only a
  picture. The next icon's shows at once. An open app shows its windows instead.
- **The first time Hull runs**, a card names the keys to know and how to leave Hull. It offers to put the apps pinned to
  Windows' taskbar on the dock; Windows' own pins stay as they are. (A site pinned as an app is left out.) It comes once,
  and never to somebody who already has a settings file.
- **What cannot be opened** is said by the island. A no to Windows' question about making changes is not a failure.

## The control centre

- **Pages**: swipe with two fingers (the page follows them, one page a swipe), scroll, or click the dots. While editing, controls move between pages, and a new page can be added.
- **Sizes**: right-click a control and choose small, medium, large or extra large. Extra-large
  Wi-Fi, Bluetooth, volume and app volumes show their lists in place.
- **Wi-Fi**: scan, connect (asks for the password, and again when a saved one no longer works), disconnect, forget.
  "Scanning…" shows at the top while Windows looks. What you change shows at once, and the lists follow Windows every 2 s
  while the control centre is open. Windows lists networks only when its location
  setting allows desktop apps.
- **Bluetooth**: scan, pair, connect, disconnect, forget. Connecting works for audio devices; others connect when used.
- Also: app volumes and the output device, project, cast, keyboard layout, hotspot, microphone, screenshot, screen
  recording, colour picker, lock, battery, accessibility.
- Right-click a control for its Windows settings page and its other choices.
- **With the keyboard**: Tab and Shift+Tab, or the arrows, go from control to control, with a ring around the one they are
  on. Enter or Space presses it, left and right move a slider by 5%, the menu key is a right click, and Esc goes back.
  Before the first Tab, and at the end of a line, left and right turn the page.

## What search finds

Apps, and the files of your own folders. New ones, and ones that were renamed or deleted, are noticed as they come and go,
with no restart: Windows says that something changed, and a few seconds later Hull looks again.

Files anywhere else come from Windows' own index, a moment after you stop typing, below the rest. Which places it has is set in
Windows' settings, under Searching Windows. The last row takes the words to the web in your browser; nothing is sent before
you choose it. An address such as `github.com/vyeos` opens as one.

**A right click** (or Shift+F10) on an app or a file: open, run as administrator, pin to the dock, show in folder, copy its
path, uninstall. Uninstall asks once more and then starts the app's own uninstaller; when Hull is not sure which that is (and
for Store apps) it opens Windows' list of apps.

## Search prefixes

| Type | To search |
|---|---|
| `>` | Everything Hull can do, with its shortcut |
| `=` | A sum (`=20% of 80`, `=sqrt(2)`); Enter copies it. Plain sums work without it |
| `/` | Files only |
| `@` | Open windows |
| `,` | Windows' settings and Hull's |
| `;` | The clipboard history: Enter pastes, Shift+Enter pastes plain text, Ctrl+C only copies |
| `#` | Themes |
| `+` | Something to do, or an appointment: `+ dentist tomorrow 15:00` |
| `?` | This list |

## Shortcuts and the trackpad

Settings > Shortcuts lists every command with its keys. Click one and press the new keys; Esc leaves it, Backspace clears
it. Win+L and Ctrl+Alt+Del stay Windows' own.

A **three-finger click or tap** opens search and a **four-finger** one opens notifications. The same fingers again close
the panel. Swipes do what they do in Windows, with Hull's own Task View and switcher:

| Swipe | Three fingers | Four fingers |
|---|---|---|
| Left, right | Switch windows: right is Alt+Tab, left goes backwards. Keep moving to go on; lift to pick | The next desktop, the previous one |
| Up | Task View | Task View |
| Down | Close Task View, else show the desktop (up brings the windows back) | The same |

Settings > Shortcuts changes each of them. Windows' own actions for those fingers are set aside while Hull runs and put back
when it stops (Explorer is told to read the settings again each time). With Nothing for all four ways of as many fingers,
those swipes are Windows' again. Hull needs a precision trackpad that reports at least three fingers at once; with another
one, Windows keeps its gestures.

## The hull command

`hull` in a terminal does what the shell does, for scripts and agents. Switch on Settings > System > The hull command (or
run `hull path on` once) to have it in every new terminal. Hull need not be running to read or change settings.

```powershell
hull                                  # every command
hull help wifi                        # one of them, with examples
hull theme harbour
hull set dock.edge left               # any line of hull.toml; `hull get` lists them
hull items add clock dock.far_right
hull items size cpu l
hull timer 25 tea
hull todo add Send the invoice
hull event add dentist tomorrow 15:00
hull weather Lisbon
hull brightness 60 dell              # an external screen, by its name
hull keys set calendar Win+C
hull run overview                     # any of Hull's commands; `hull run` lists them
hull notify "Build finished" "0 errors" --app Cargo
hull status --json                    # every command takes --json
```

Exit codes: 0 done, 1 it did not work, 2 it was asked wrongly (with the usage, and the nearest name). Text goes to
standard output and errors to standard error. Notification contents are never printed, only how many there are.
`hull completion powershell` prints tab completion.

Hull is a windowed program, which a terminal does not wait for, so a small console program (`hull.com`, beside `hull.exe`)
runs in its place when `hull` is typed. The two talk over a named pipe.

## The answer: takeover mode

On Windows Home a shell cannot fully replace Explorer: Store apps only start while Explorer is the shell (tested four
ways, see [RESEARCH.md](RESEARCH.md)). So Hull's full mode keeps Explorer running as the shell, invisibly, and replaces every
part of it you see:

```powershell
hull.exe
```

With no options Hull takes over what Settings says, which is everything until you switch parts off (`--all` does the
same, ignoring the settings). `hull stop` stops it; everything it changed is undone.

`hull selftest takeover` checks it: Explorer's taskbar hidden, Hull's taskbar shown, maximized windows stop
at Hull's taskbar, Win opens Hull's launcher (not Start), tray icons go to Hull rather than Explorer, a Store app starts,
and Explorer's taskbar is as before when Hull stops. 8/8 pass. This is the approach RustyFiles' dock and Seelen UI use.
Explorer's memory is not saved this way (it still runs), only its surfaces are replaced.

## Two modes

- **Beside Explorer** (the default, safe on your own account): Hull draws its own taskbar and windows on top; Explorer
  keeps running. Stopping Hull (Ctrl+C, closing its taskbar, or `--for` running out) undoes everything it changed.
- **Shell mode**: Windows starts Hull instead of Explorer at sign-in. **Only try it in a separate test account.** To
  recover: Ctrl+Alt+Del, Task Manager, Run new task, `explorer.exe`.

## Running it

```powershell
cargo build --release
hull.exe --osd --for 60
```

| Option | What it does |
|---|---|
| (none) | Everything Settings > System has on (all of it by default) |
| any option below | Only the parts named; the top bar, island, dock, search palette, control centre, notifications panel and snap picker are always there |
| `--osd` | The island shows volume and brightness changes |
| `--hide-taskbar` | Hides Explorer's taskbar while Hull runs (restored on exit, even after a crash) |
| `--tray-host` | Hosts tray icons (and still relays everything to Explorer) |
| `--alt-tab`, `--win-keys` | Takes over Alt+Tab and Win shortcuts |
| `--keys-dry-run` | Logs what the keyboard layer would do without blocking any key |
| `--edge-snap` | Snaps windows dropped at a screen edge (always on in Shell mode; beside Explorer, Windows already does it) |
| `--banners` | The island shows new notifications beside Explorer (always on in Shell mode) |
| `--all` | Everything above |
| `--for <seconds>` | Stops by itself |

With RustyFiles' Dock on, leave `--tray-host`, `--alt-tab` and `--win-keys` off: RustyFiles also hosts the tray and
hooks those keys, and the two fight over them.

Shortcuts with `--win-keys`: Win (search), Win+E (files), Win+D (desktop), Win+R (search), Win+A (control centre),
Win+N (notifications), Win+Z (snap layouts), Win+M (minimise all), Win+1..9 (dock apps), Win+arrows (snap).

Other commands: `hull selftest <part>` (see below), `hull probe <part>` (tries one part with no UI: mode, tasks, apps, search, audio, brightness, status,
notify, startup, taskbars, tray, update, all), `hull startup` (lists startup apps; `--run` starts them, Shell mode only),
`hull settings`, `hull stop`, `hull --restore` (brings Explorer's taskbar back if anything went wrong), `hull --shots <folder>` (saves a picture of each
window and quits; nothing is taken over). `--shots <folder> use-clipboard`, run twice with `LOCALAPPDATA` naming a folder with `hull-test` in its path, tells whether
saved clipboard entries come back. `--shots <folder> use-settings` tries the Settings window out, only with
`APPDATA` pointing at a folder named hull-test.

## Self-tests

`hull selftest <part>` drives a part with real Windows input or real programs, checks the result and puts everything back.

| Command | What it proves |
|---|---|
| `hull selftest tray` | Programs' `Shell_NotifyIcon` calls reach Hull (icon, tip, picture), a click reaches the program, removal works; an icon its program sent before Hull started, and never again, is found; `--alone` answers without Explorer, as in Shell mode |
| `hull selftest keys --edge` | Win, Win+R (and typing a search), Win+A, Win+N, Win+arrows, Win+Z, Alt+Tab (open, cancel, switch, switch back), Win+1, Win+D, Win+E, drag-to-edge; no taken key reaches the app; no key left held |
| `hull selftest launch` | A Store app, a desktop app from its shortcut and a Control Panel item start and show their windows |
| `hull selftest takeover` | Every part on with Explorer hidden underneath (see above) |
| `hull selftest exit-explorer`, `shell`, `store`, `restore-explorer` | The Shell-mode trial: ends Explorer, checks Hull as the shell and Store-app starts, brings Explorer back |
| `hull selftest banner` | A notification posted through Windows shows in the island with its app's logo (the test removes it again) |
| `hull selftest notes` | A click on a notification (corner card, island, panel) brings its app to the front, whether it has to start, is behind another window or minimized, for a desktop and a Store app; a right click on a screenshot's brings up Snipping Tool (Character Map, Calculator and Snipping Tool must be closed) |
| `hull selftest dock` | With the real mouse: a click on an app's tile minimizes its window and the next brings it back, also with two windows; a preview stays while the pointer is on it and shows its window; a desktop and a Store app open in front, from a pin and from search (Character Map and Calculator must be closed) |
| `hull selftest shelf` | With the real mouse: files, and things that are no files yet, dragged from another program onto the shelf, also with the dock hidden, and all of them out again; nothing comes out when it is off |
| `hull selftest picker` | With the real mouse: the pointer is the dropper, the glass is really seen over everything and zooms, colours picked to the pixel with either button, several kept with Shift, the preferred value and the others copied, Esc stops it (copying is tried only when the clipboard holds plain text, which is put back) |
| `hull selftest swipes` | Swipes of three and four fingers, from the moment Hull has understood them: the switcher held open and picked from, Task View, the desktop and back, the desktops; Windows' own actions for them are set aside in Explorer and put back |
| `hull selftest panels` | With 14 sample notifications: Win+N opens the panel, the wheel scrolls it, Clear all empties it (Windows' real list is not touched); Win+A and Esc open and close the control centre; Settings opens, is listed as an app, and closes |

The key test types with `SendInput`; its input carries a marker that the keyboard layer accepts only while a self-test
runs, so other programs' simulated keys still pass untouched. It moves a test window of its own, briefly minimizes and
restores your windows (Win+D), and opens and closes a file manager window.

## Status (Windows 11 Home build 26300)

Every self-test that runs beside Explorer passed when its part was last changed: tray, keys, launch, banner, panels and
takeover. They drive the real keyboard and windows, so they are run by hand, not by CI.

Shell mode is an experiment. "Shell mode" was tested on 10 and 11 Dec 2026 by ending Explorer for about two minutes each time (`hull selftest exit-explorer`, then
`restore-explorer`, with a watchdog that brings Explorer back regardless), not by signing in with Hull as the shell.

| Part | Beside Explorer | Shell mode (Explorer not running) |
|---|---|---|
| Taking over | n/a | Works: Hull holds the shell window, the work area ends at its taskbar |
| Taskbar | Works | Works |
| Desktop | Windows' own | Only the wallpaper |
| Tray icons | Self-test passes | Self-test passes: running programs re-add their icons, a new program's icon, click and removal work |
| Launcher and search | Self-test passes | Self-test passes |
| Starting apps | Store, desktop and Control Panel apps start | Desktop apps and Control Panel start. **Store apps cannot start**: four methods tried, all blocked or failed; on Windows Home they need Explorer as the shell |
| Alt+Tab | Self-test passes | Passes, except going back to a window run as administrator (Windows blocks the test's simulated keys there) |
| Win-key shortcuts | Self-test passes | Self-test passes (Win opens Hull's launcher; there is no Start) |
| Control centre | Opens and closes (self-test); toggles, sliders and now playing checked by hand | Not checked separately |
| Volume/brightness in the island | Shown in `--shots` | Before Studio: the volume key reached Hull through the shell hook and showed its pop-up |
| Startup apps | Listing works | Works: a RunOnce entry of the test's own was started and removed |
| Snap layouts | Self-test passes | Self-test passes, including drag-to-edge (Hull's own) |
| Notifications | Panel and island pass | Before Studio: Windows still delivered notifications and Hull's banner showed them |

Hull never sets itself as the Windows shell on its own. Testing Shell mode means signing in to a separate Windows
account whose shell is set to Hull, or exiting Explorer for a few minutes.

## Top bar styles and space

`[topbar] style`: **islands** (default) puts each part of the bar (left, centre, right, cut at the island) in a floating
pill of the island's colour, with the space between them see-through and click-through; **bar** draws one bar across the
screen with the date and time on it, and the island becomes a sheet that drops down from under the bar for volume,
brightness and notifications, and folds back into it. `[topbar] reserve` and `[dock] reserve` (default true): windows
stop at the bar or dock; false, they float over windows. Auto-hidden, neither takes space.

## Pop-ups

Volume, brightness and Hull's confirmations show in a pill of their own a little apart from the bar (or the dock,
`[popups] osd = "bottom"`), and step below a notification that is showing. Notifications come from the island, joined
to the bar (`notifications = "top"`), or as a card in a corner (`"top-right"`, `"bottom-right"`).

## The dock

- **One tile per app.** Its windows are in the preview and at the top of its menu. A click minimizes the app's window
  when it is in front, and brings the one used last forward when none is. Win+1…9 goes through them.
  A browser's profiles share its tile; a site installed as an app has its own.
- **Window previews** (`[dock] previews`): rest on a tile for a quarter of a second and the window's live picture rises
  above it; the next tile's shows at once. With the pointer on a picture, it is lit and its window shows at full size
  where it is, until the pointer leaves. Click it to go to the window, × or a middle click closes it. Drag a picture off the
  card and its window moves to where you let go, on another screen too; Esc gives up.
- **An app that wants your attention** (`[dock] attention`) has its tile lit in amber until you go to it.
- **The battery** (the bar's and the dock's button, the control centre) is green while plugged in, with a bolt while it
  charges; on battery it is white above 20%, yellow from 20% to 10% and red below.
- **What you start opens in front**, with the keyboard, also when it takes a while (up to 20 seconds). If you go to
  another window meanwhile, that one stays in front.
- **Preview minimized windows** (`[dock] preview_minimized`, off by default): they show their last picture in the dock's
  previews and in Alt+Tab, where they otherwise say "Minimized". One never shown yet has a card with its icon.
- **Magnification** (`[dock] magnify`, 0 to 100, a slider in Settings): tiles grow under the pointer and push their
  neighbours aside.
- **Hide minimized windows** (`[dock] hide_minimized`, off by default): the dock leaves them out. Alt+Tab and Task View
  still have them, and so does the menu of their app's tile. A click on a pinned app brings its minimized window back.
- **Drag a tile** to reorder. **Drag files onto a tile**: held there a moment, its window comes forward; dropped, the
  files open in that app. A hidden dock comes out when something is dragged to its edge.

## The shelf

- **Drag files, folders or pictures onto the dock** and a tile comes out beside the apps. Let go there and they wait,
  also when they come one by one from different places. A picture dragged out of a browser waits as a file.
- **Drag the tile** into another window to take everything there at once. Click it to see what it holds: drag one out,
  Ctrl+click several, or copy them (Ctrl+C) and paste them anywhere. Ctrl+V puts copied files on it.
- **The files stay where they are** until you drop them somewhere; taking one off the shelf deletes nothing. What you
  drag out leaves the shelf, unless Settings > Layout > *Keep what I drag out* is on.
- Files still wait there after Hull restarts. Only what had no file of its own is kept by Hull, in
  `%LOCALAPPDATA%\Hull\shelf`, and cleared away at a later start, once it has left the shelf.
- **To turn it off**: Settings > Layout > *Hold dragged files* > Off (`[dock] shelf = "off"`). "Always" keeps the tile there.

## The colour picker

- **Win+Shift+C**, or "colour picker" in the search. The screen holds still and the pointer becomes a dropper. A round
  glass beside it shows each pixel big on a grid, the one you would pick framed, and the colour in your preferred format.
  The wheel (or + and -) shows pixels bigger or smaller.
- **A left click** copies the colour in that format; nothing opens. **A right click** opens a small window with hex, RGBA,
  OKLCH and HSL. The arrow keys move one pixel (with Shift, ten), Enter is a left click, Esc stops.
- **Several at once**: hold Shift and click each colour; the kept ones line up under the glass, and Backspace takes the
  last one away. The next click without Shift ends it: all of them are copied, one on a line, or open in the window, where
  *Copy all* does the same.
- **In the window**, click a value to copy it, or press 1 to 4. Space picks another colour. A colour on the screen is never
  see-through, so RGBA always ends in 1.
- **Settings > System > Colour picker** has the preferred format and what each button does: copy, show all of them, or
  (left) both or (right) cancel. In the file: `[picker] format`, `left_click`, `right_click`.
- It can have a button on the bar, the dock or in the control centre, and other keys in Settings > Shortcuts.

## Pinned apps, the tile menu, badges

- **Pinned apps** (`[dock] pinned`) come first on the dock, in their own order. An open window of a pinned app sits in
  its place; a pinned app with no window shows as a tile that starts it (no dot under it). Drag a pinned tile to move the
  pin. Files dropped on a pinned app that is not running open in it.
- **Right-click a tile** for Hull's menu, drawn above the tile, which stays lit while the menu is open. It has the app's
  name and logo, then New window (or Open), Pin to dock / Unpin from dock, Show in folder, Minimize (or Restore), Close
  window, and Close all windows when there are several. Arrows, Enter and Esc work.
- **Badges**: a dot on an app's first tile says it has unread notifications (those waiting in the panel). A notification
  is matched to its app by app ID, then by program, then by name.

## Do not disturb and the clipboard

- **Do not disturb** (control centre, Settings > Notifications, or `[popups] dnd`): no banner and no corner card.
  Notifications still wait in the panel, their app has its dot on the dock, and the bell shows a no-entry sign. The
  notification centre has a button for it too. It stays on across restarts.
  Windows may still play a notification's sound.
- **Clipboard history** (Win+V; Settings > System): the texts and pictures copied while Hull runs. The list is on the
  left, pinned ones first, then newest first; all of the chosen one is on the right. A colour shows as one, code in a
  code font, and a link can be opened. Files copied in Explorer are not kept.
  - Type to search. A click or Enter pastes into the window you were typing in, with the formatting it was copied with;
    Shift+click or Shift+Enter pastes the text alone; Ctrl+C puts it on the clipboard and pastes nothing.
  - Arrows choose, Ctrl+Up and Ctrl+Down scroll the right side, Ctrl+P pins. Delete (or the bin) removes one and Clear
    everything that is not pinned; both ask first.
  - Entries are still there after Hull restarts or updates. They are files in `%LOCALAPPDATA%\Hull\clipboard`, encrypted
    for your Windows account: other accounts cannot read them, programs you run yourself could. What a program marks
    private (password managers do this) is never kept.
  - The formatting of something big (a table from Excel) is read from its file only when it is pasted, so it takes no
    memory. The file is encrypted, and deleted with its entry, like a picture's.
  - Settings > System sets how many are kept (200) and for how long after you last used them (a month); pinned ones stay
    and do not count. Pictures together take at most 512 MB. *Delete all* there removes every one.
  - With it off, nothing new is kept and Win+V is Windows' own. What was saved stays until you delete it.

## Notifications, the calendar, moving things

- **Clicking a notification** (its corner card, the island, or a card in the notification centre) opens the app it
  came from and dismisses it. Hull brings up the app's open window, or starts the app; with no app it can find, it
  says so and the notification stays. **A right click on a screenshot's notification** opens the picture in Snipping Tool's editor
  (when Snipping Tool saved it to the Screenshots folder; else Snipping Tool alone). The notification centre opens under the bell (top right), scrolls with the wheel, by dragging,
  by its scroll bar, and with PgUp/PgDn/Home/End.
- **The clock** (or the island, when it shows nothing) opens a month calendar under it. ‹ › or the wheel change the
  month, the month's name goes back to today, and Esc closes it. Days with something on have a dot; click one to see it
  below, and the + to add something. The week starts on the day Windows' region settings
  say.
- **Tray icons** take a click, a double click and a right click as on Windows' taskbar. While a menu or panel an icon
  opened is showing, the dock or the bar (and the arrow's panel) stays out. Explorer's own old battery, sound and network
  icons are left out; `hull tray` lists every icon and where it is. Drag an icon to put it anywhere among the others, or
  in or out of the arrow's panel: its program keeps that place, also when it is closed and started again. An icon that
  Windows has and Hull was not told of (some programs send theirs only once) is found and shown too.
- Drag one from the bar onto the arrow's flyout to hide it there, or from the flyout onto the bar.
- **Items** (desktops, the app in front, the clock, search, now playing, tray, Wi-Fi and the rest, the bell and the
  control centre's toggles) go on the bar or the dock (see "Where things go"). Drag them along the bar or the dock to order them, from one to the other, or well away (half
  an inch or more) to take them off. Settings > Layout does the same in a picture. On the dock the clock shows
  the time over the date. The wheel over a volume or brightness item turns it.
- **The control centre's controls**: the pencil at its foot (or Settings > Control centre > Arrange) lets you
  rearrange them by dragging, take one away with its "−", and add one back from "More controls". A toggle dragged
  out onto the bar or the dock stays in the control centre too. A control on the bar dragged into the control
  centre leaves the bar. Round toggles go four to a row, wide ones two to a row, sliders and the rest across. Each is
  saved to `[control_centre] controls`, and `[dock] left` / `right` hold the dock's ends.

## Windows' volume and brightness pop-up

On Windows 11 (build 26300 here) Windows' own volume and brightness pill is drawn in a small Explorer window of class
`XamlExplorerHostIslandWindow` (holding a `Windows.UI.Composition.DesktopWindowContentBridge`). Hull's keyboard layer takes
the volume keys, but brightness keys never pass through the keyboard, and some laptops' hotkey software changes the volume
itself, so Windows' pill still showed over Hull's. While Hull shows its own pop-ups, it keeps that window minimized. The
pill then never shows, and the volume and brightness still change. It is put back when Hull stops, and by the guard after
a crash. The method comes from the Windhawk mod "hide-volume-brightness-osd". RustyFiles does not hide this pop-up.

## Brightness of other screens

A laptop's own screen is dimmed through Windows, external ones over their cable (DDC/CI), and one in HDR by the white level of
its desktop. With several, the button beside the slider lists them. A monitor takes a moment to answer, so they are asked only
when the control centre opens or when the item is on the bar. Some have DDC/CI switched off in their own menu.

## More than one screen

Written, not yet tried on a second screen (this machine has one).

- **Every screen** (`[dock] all_monitors`, `[topbar] all_monitors`, off by default): a dock at the bottom and a bar at
  the top of each screen. Screens that come or go are followed.
- **Which windows** (`[dock] windows`: `all` or `here`): each dock shows every window, or only those on its screen.
- The island (notifications, media, pop-ups) stays on the main screen. The other screens' bars show the date and time
  in its place.
- The control centre, notifications and the launcher open on the screen whose bar or dock you used, or else the one
  under the pointer.
- A full-screen app hides only its own screen's bars. Auto-hide wakes from the edge of each screen.

## Idle, and if Hull dies

Hull draws nothing while the screen is off, redraws only what changed, and an auto-hidden bar wakes from a two-pixel
strip at its edge instead of polling the mouse. Every panel is drawn once, unseen, right after Hull starts (`ui/warm.rs`),
and the memory they need, about 60 MB in all, is kept from being paged out while Hull is idle (`ui/idle.rs`), so the first
click after a long while is answered as fast as any other. `hull selftest speed` measures it. Measured idle (15 Dec 2026, nobody at the PC): 5 to 7 million cycles a second, about 0.3% of one core.

A guard process (`hull --guard`, started by Hull, but not as its child: "End process tree" does not reach it) waits for Hull to end. If it did not end cleanly, the guard brings back
Explorer's taskbar, the work area and the snap settings; after a crash at least a minute in, it starts Hull again once.

## What take-over hides, and what replaces it

Explorer keeps running hidden (Store apps need it on Windows Home). Beside it, take-over hides or replaces:

| Windows' part | Hull |
|---|---|
| Taskbar, tray, Start | Top bar, dock, tray host; Win opens the search palette |
| Notification banners | Moved off the screen as they appear (`sys/shell_hide.rs`); the island shows them |
| Volume and media pop-up | The volume and media keys are Hull's (`Out::Media`); the island shows the level |
| Snap bar and snap flyout | Off while Hull runs (`EnableSnapBar`, `EnableSnapAssistFlyout`, put back on exit and by `hull --restore`); dragging a window to the top shows Hull's snap layouts |
| Task View (Win+Tab) | Hull's Task View: live previews, the virtual desktops, close buttons |
| Quick-link menu (Win+X) | Hull's menu, also on a right click of the dock's start button. Windows' letters work (shown at the right): Win+X, U, R restarts. Hull settings (H) and Quit Hull (Q), which brings Windows' taskbar back, are at its end |
| Search (Win+S) | The search palette |
| Alt+Tab | Hull's switcher, with live previews (DWM thumbnails). While it is open: letters narrow it, 1 to 9 go to a card, Delete closes the chosen window. What is typed goes nowhere else, not even to the log |

Still Windows': Win+Shift chords (Win+Shift+S snips), Widgets (Win+W), virtual desktop switching itself, File Explorer windows.

## The icon

"Keel": a hull in cross-section, a deck over a perfect half-circle, on a graphite squircle. `assets/icon.html` draws it
in HTML and CSS; `assets/render-icon.ps1` renders it with a headless Chromium browser to `hull-icon.png` (1024 px),
`hull.ico` (built into hull.exe by `build.rs`) and `hull-256.png`, and `hull-tile.png` is the tile alone, edge to edge.

Hull draws `hull-tile.png` (built into the program) wherever it shows its logo: the Settings window, its tile in the dock
and Alt+Tab, the window's title icon, and the dock's start button when that is set to "Hull" (it fills the whole tile).
The picture is recoloured to the icon colour from Settings > Look > Hull's logo (`icon_color`; empty follows the
accent) by turning its hue and scaling saturation and brightness, so the deck and the tile stay grey. The program file's
own icon (Explorer, shortcuts) stays the default indigo. The other directions considered are in `docs/logo-options.html`.
