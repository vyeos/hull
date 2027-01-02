# Hull in detail

Every part, every setting and how it all works. The short version is the [README](../README.md); how each part of a
Windows shell works, and what was tried, is in [RESEARCH.md](RESEARCH.md).

## The design: Studio

Near-black zinc, hairline borders, one accent (#7c8cff by default, six to choose from in Settings) that only ever means "on" or "selected", Segoe UI Variable with
fixed-width numbers, [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) for keys (it is in the program, so nothing needs installing). Every window is drawn with Direct2D and DirectWrite into a per-pixel-alpha
layered window, so corners are rounded, shadows are soft and clicks pass through the transparent parts.

| Part | What it is |
|---|---|
| Top bar | Items in three parts you arrange in Settings (desktops, app in front, the island, a clock, a search button, [now playing](#what-is-playing), tray icons, the keep-awake cup, Wi-Fi/sound/battery as one button, the bell). By default: virtual-desktop switcher (click a number to move there; it lights up at once), the app in front, tray icons (the ones Windows would show on its taskbar; the rest behind an arrow, or all of them), a cup while Keep awake is on, network, volume and battery buttons (each with its own hover and press) that open the control centre, and a bell |
| Island | A black pill at the top centre: date and time, and what goes on beside them. Click it for the calendar. Volume, brightness, short confirmations ("Wi-Fi off") and notifications come in pop-ups below it, never over it |
| Dock | Floating strip at the bottom: a start button (Windows' four panes, a search glass, or your own picture) that opens the search palette, then one tile per app with its icon (Store apps and Settings included), however many windows it has; a bar marks the app in front, two dots an app with several windows, tiles lift on hover. Small, medium or large; always shown or auto-hidden |
| Search palette | Apps, files and Hull commands (lock, sleep, restart, shut down, sign out, settings, dark mode, Wi-Fi, Bluetooth, focus, sound output, eject, screenshot to text...) in one box; what ends an app or everything open wants Enter twice. It unfolds from its search line, results arrive one after the other and trade places as you type, and the light flows to the chosen one; you can type from the first moment |
| Control centre | Wi-Fi, Bluetooth, Airplane, Focus; dark mode, Keep awake (the PC and screen stay on), night light, Hull settings; Windows' power mode (efficiency, balanced, performance); brightness and volume sliders (drag or scroll); now playing with the video's or album's thumbnail; battery, lock, settings, and a power row that asks for a second press |
| Notifications | Each app's own logo, and Windows' own symbols (Wi-Fi, Bluetooth, USB...) on a tinted tile; newest first; scrolls with the wheel; a cross on each card and Clear all (gone at once, and from Windows' list where Windows allows it) |
| Hull Settings | An app window of its own, in the dock and Alt+Tab, that can be resized. Six pages (Layout, Look, Control centre, Notifications, Shortcuts, System), a search over every setting, a picture of the screen to arrange the dock and the top bar in, a colour picker, a mark on what was changed, and Undo. See Settings below |
| Alt+Tab | A grid of cards with each program's icon; the light flows from card to card. Alt+` does the same with only the windows of the app in front |

The desktop is Windows' own: Hull covers nothing of it, and takes a right click on it only when you ask for that (see
"A menu of Hull's own on the desktop"). (In Shell mode, where Explorer does not run, Hull shows only the
wallpaper.)

Hull draws on the processor, not the graphics card: that takes less memory and is faster here (see `ON_THE_CPU` in
`src/ui/draw.rs`).

Motion follows a few rules: what appears grows out of what it belongs to and settles like a spring, in about a third of a
second; closing is faster than opening; what is moving and changes its mind keeps its speed; nothing is waited for (the
search palette takes your typing from its first frame, and gives the keyboard back before it is gone); and with Windows'
"Animation effects" off nothing moves at all. A frame draws only what moves, and nothing is drawn once it stands still. The top bar, island and dock hide while a full-screen app is in front.

Focus and Airplane are Hull's own: Focus keeps notifications from popping up (they still collect in the panel);
Airplane switches both radios off and back to how they were.

## Settings

Everything Hull Settings changes is saved to one plain TOML file, `%APPDATA%\Hull\hull.toml`, and applied at once. Hull
watches the file, so a change saved by hand, or by an agent, applies the same way. A save that is cut short leaves the
settings as they were. Open Settings with Win+Ctrl+I, from the control centre, the search palette ("Hull settings"),
or `hull settings` (which starts Hull with the saved settings when it is not running).

```toml
[look]
accent = "#7c8cff"
background = "#141417"   # panels and bars; every grey and border is mixed from it and the foreground
foreground = "#fafafa"   # text and icons (a light background and dark foreground give a light theme)
font = ""                # "" = Segoe UI Variable; any installed family
corners = "soft"         # sharp (squares) | soft (rounded rectangles) | round (pills and circles) | windows (as Windows 11's own: 8 on panels, 4 on buttons)
mono_font = ""           # "" = JetBrains Mono
text_size = 100          # percent, 80..130
clock_24h = true
reduce_motion = false
glass = 0                # 0..100: how see-through panels and bars are
wallpaper_colours = false # true: background, text and accent come from the wallpaper

[dock]
auto_hide = false
hide_for_windows = false # with auto_hide, true: it stays out until a window lies where it is
hide_delay = 500         # ms it stays after the pointer leaves
instant = false          # auto-hidden, it comes and goes at once: no slide, no hide_delay
hide_minimized = false   # true: minimized windows are not on the dock
separate_windows = false # true: a tile for every window, not one for each app
preview_minimized = false # true: they show their last picture in previews and Alt+Tab
size = "medium"          # small | medium | large
two_rows = false         # true: processor, graphics card and memory above each other, tray icons in two rows (not with small tiles)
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
hide_for_windows = false # with auto_hide, true: it stays out until a window lies where it is
hide_delay = 500
instant = false
style = "islands"        # islands | floating | hanging | bar | clear
size = "medium"          # small | medium | large
edge = "top"             # top | bottom | left | right
# Items: desktops, app, island, clock, search, media, tray, awake, control (the control centre), bell, cpu, gpu, memory,
# disk, network, battery, weather, timer, event, todo, in-use, limits, and most of the control centre's controls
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
position = "center"      # where it opens: center (the middle of the screen) | icon (at the icon that opens it)
everywhere = true        # files on every disk Windows keeps an index of
web = "google"           # google | duckduckgo | bing | brave | off
pinned = []              # apps before all others while nothing is typed: right-click one in the search
pinned_size = "medium"   # small | medium | large

[weather]
place = ""               # empty: nobody is asked
at = ""                  # where that is, filled in by Hull
fahrenheit = false

[scroll]
reverse_levels = false   # true: scrolling up turns volume and brightness down

[calendar]
calendars = []           # .ics files or https addresses, only read
remind = 10              # minutes before an appointment; 0: never

[limits]
emails = false           # true: whole addresses of AI accounts, not only how they begin
folders = []             # more accounts: other folders of Codex or Claude Code
off = []                 # accounts taken away

[popups]
dnd = false              # do not disturb: notifications go quietly to the panel

[desktop]
menu = false             # true: a right click on the empty desktop opens Hull's own menu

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

The Settings window has eleven pages:

| Page | What is on it |
|---|---|
| Layout | A picture of the screen: click an item to choose where it goes, drag it along, across to the other bar, or to the middle to take it away. Below it, what can be added, then the settings of the dock or the top bar |
| Look | Themes, colours (also from the wallpaper), glass, fonts, text size, corners, motion |
| Island | Whether it is there, and what it shows beside the clock |
| Control centre | Which controls it has, and where its button is |
| Notifications | Do not disturb, where notifications and volume appear |
| Weather and calendar | The weather's place, your calendars and reminders; where weather, the next event, the timer and the to-do list show |
| AI limits | The accounts whose plan limits show: add, connect or remove them, and whether whole email addresses show |
| Search and tools | What search finds, the clipboard history, the colour picker |
| Shortcuts | The trackpad's taps and swipes, and every command's keys |
| System | What Hull replaces, its own menu on the desktop, starting at sign-in, the `hull` command, restart and quit |
| Updates and about | Updates, and the settings file |

- **Search** (the field at the top, Ctrl+F, or just type) finds every setting, item, theme and shortcut, with its control
  right there.
- The **"i"** beside a name explains it while the pointer is on it (F1 does the same for the control the keyboard is on). A row that does nothing with the current choices is hidden.
- A **small mark** says a setting was changed; click it to put that one back. **Reset page** puts the page back (pinned
  apps stay). **Undo** (Ctrl+Z) takes back the last change made in the window, and nothing that changed elsewhere since.
- What needs a new start says so once, in a **bar along the bottom** with "Restart now".
- **The window** snaps as any other: dragged to a side it takes that half, to the top it is maximized or goes to one of the
  snap layouts, and Win+arrows and Win+Z move it too. It fills its place to the corners; where that is small, everything in
  it is drawn smaller. Dragged away by its header it has its earlier size again. It always opens with its own size.
- **Keys**: Tab and the arrows go through everything, Space or Enter presses, left and right change a choice or a slider,
  Delete puts a setting back (or takes an item off), Ctrl+left and right move an item in the picture, Ctrl+Tab or
  Ctrl+1 to 9 change the page, Esc leaves the search, then the window.

**Start when I sign in** (Settings > System) makes a task in Windows' Task Scheduler (`Hull_` and your account's number), which
starts Hull as soon as you sign in. Windows starts the apps in Task Manager's "Startup apps" list only many seconds later, so
Hull is not in that list: switch it off in Hull's Settings. An older Hull's entry in that list is moved to the task once the new
Hull has run for two minutes, unless you had switched it off there: then it stays off. Where Windows does not let Hull make
the task, the entry in the list does the work. `hull probe sign-in` says which of the two is there. Should Hull ever not come
up, `Get-ScheduledTask Hull_* | Unregister-ScheduledTask` in PowerShell takes the task away.

**Updates** (Settings > Updates and about; `[updates] automatic`) are off at first, and Hull then goes online only when you
press Check. The other two choices ask GitHub once a day for a newer release:

- **Tell me** (`tell`): a card under the bar says once for each version that it is out, with what is new, Later and Update.
  It waits while Do not disturb is on, something is full-screen or nobody is at the PC, and goes by itself after 20 seconds.
- **Install while I'm away** (`install`): once nobody has touched the PC for five minutes and nothing is full-screen, Hull
  puts it in.

A version that was found waits in the control centre and at the foot of Settings, whichever choice is on, until you press
Update there. Hull then downloads the installer, compares it with the release's `SHA256SUMS` and runs it. The dock and the bar
are gone for a few seconds, then the new Hull starts and says once that it is there. Only a Hull that its installer put there
can do this, not the portable zip or your own build.

Before the installer runs, Hull puts a copy of itself aside (`%LOCALAPPDATA%\Hull\previous`), which waits for the new one. If
that does not come up within 45 seconds, or dies or hangs in its first 20, the copy puts the old Hull back and starts it.
A card and Settings then say so, and that version is not put in again by itself.

`hull settings <page>` and `hull reset <page>` take the ids `layout`, `look`, `island`, `control`, `notifications`, `day`,
`tools`, `shortcuts`, `system` and `about`. A part of a page works too (`dock`, `topbar`, `items`, `weather`, `calendar`, `search`,
`clipboard`, `picker`, `updates`), and so do the earlier names (`appearance`, `general`).

## Themes

Settings > Look, `#` in the search, or `hull theme <name>`. A theme sets the background, foreground, accent, fonts,
corners and glass together; change any of them afterwards and the mix is your own.

| Theme | Look |
|---|---|
| Studio | Graphite and indigo: Hull as it comes |
| Wallpaper | The colours of your wallpaper, on see-through panels |
| Harbour | Deep water before dawn, with a cold light on it |
| Nocturne | A violet night, round and a little see-through |
| Ember | Charcoal with the last of the fire in it |
| Phosphor | A green terminal, square |
| Monolith | Black and white, nothing else |
| Porcelain | Clean and light, with a clear blue |
| Broadsheet | Newsprint and ink, set in a book face |
| Sorbet | Pale rose and berry, soft all over |

**Glass** makes every panel and bar see-through: what is behind them shows, as it is at that moment. With Windows'
"Transparency effects" on (Windows Settings > Personalisation > Colours) it is frosted: Windows' compositor blurs it live and Hull
draws nothing for it. With them off, or while Windows saves energy, there is no blur to be had and panels are plainly see-through.
**Colours from my wallpaper**
takes a background, a text colour and an accent from the picture, as light or dark as your apps are, and keeps text easy to read
whatever the picture. They follow the wallpaper when it changes.

A **backdrop** (Ink, Slate, Midnight, Void, Paper, Snow) changes only the background and foreground. Hull's logo takes
the theme's corners too.

## Where things go

- The **dock and the top bar** each sit on any edge of the screen. Put one where the other is and the other moves across.
  The island is a pill of its own at the top edge; on the dock it is an item like any other, and at a side of the screen
  it has only pictures.
- **Items** go in seven places: the bar's left, centre and right, the dock's two sides, and its two far ends (Settings >
  Layout, dragging, or `hull items`).
- **The start button** is beside the apps. "Move the start button to" (Settings > Layout > Dock, or
  `hull items add start topbar.left`) makes it one of the items: on the top bar's left, centre or right, or at a side
  or a far end of the dock. There it does what it did: a click opens the search, a right click the power menu. Taken
  off (`hull items remove start`), it is back beside the apps.
- A window that is **minimized** flies to its app's tile, and comes back from it, with the dock at any edge. (Beside
  Explorer, its hidden taskbar would have it fly to the middle of the screen's bottom.)
- A dock or bar with **nothing on it** is hidden, and Settings says so. It comes out while something is dragged, with a
  place to drop it.
- A dock or bar stays out while a panel opened from it is open. Every panel opens the same distance (10 px) from the dock
  or bar that holds its button, also when a shortcut opened it, and the button closes it again.

- **Sizes**: right-click an item, or click it in the picture in Settings. Small is a picture (with a ring for how full
  something is), medium has the number, large has more: a graph, a name, a slider for the volume and the brightness, the
  buttons of what plays. At the sides of the screen nothing is large, and where a bar is too short for
  everything on it, large items become medium and then small until they fit.

## Items that tell something

Nothing is read or asked for an item that is nowhere. Each opens its own page, by itself, at the item; the same item again
(or Esc) closes it.

| Item | What it tells |
|---|---|
| Processor, Graphics card, Memory, Disk space, Network | Read every two seconds while one of them shows (disks every half minute). The page has a graph of two minutes and every disk, the processor's speed in GHz and how much memory is free. Rest on an item for the same: "12%, 3.42 GHz", "10.0 GB of 16.0 GB" and "6.0 GB free". The graphics card says what Task Manager says: how busy its busiest part is (3D, video and so on), and with several cards the busiest one's |
| Weather | From [Open-Meteo](https://open-meteo.com/), every half hour, once you name a town (Settings, or `weather Lisbon` in the search). It is told the place and nothing else |
| Timer | `timer 25 tea` in the search, `hull timer 25 tea`, or its page. It goes on while the PC sleeps and while Hull starts again |
| To-do list | `+ send the invoice` in the search. The pencil, a right click or F2 changes one where it stands. Kept in `%LOCALAPPDATA%\Hull\plans.json` |
| Next event | Hull's own (`+ dentist tomorrow 15:00`) and those of calendars you add. The clock's calendar shows them by day |
| Microphone and camera | Which programs use one of them now, as Windows itself notes it |
| AI limits | How much of a plan is used (see below) |

**Calendars** are only read, from an `.ics` file or an https address (Google Calendar: Settings, your calendar, "Secret address
in iCal format"; Outlook and iCloud have the same). Repeating events and time zones are understood.

## What is playing

The item of what plays, on the bar or the dock, is two buttons: one with the picture of play or pause, and one with the name,
which goes to where it plays. Hull brings up the window of the app Windows names for it, and in a browser chooses the tab with
that title. In the small size, and at a side of the screen, there is no name, so the whole item plays and pauses. A window on
another virtual desktop is not found, nor is a program that hides in the tray (a Store app is opened again, which brings it up).

## The island

Beside the date and time it shows what matters now: a code to copy, a running timer, today's or tomorrow's next appointment, what
uses the microphone or the camera, and what plays if you like. Two at most, the most pressing first; each can be clicked, and
each can be switched off (Settings > Island). It can sit on the dock too: drag it there, or choose the dock in Settings.

- **Sign-in codes** are found in notifications on this PC, kept in memory for a minute, and written nowhere. A copied one is kept out of every clipboard history.
- **Screenshots** taken with Win+Shift+S or Print Screen wait on a card under the bar for seven seconds. Drag it into any
  window that takes a file, click it to draw (pen, marker, arrow, box; Ctrl+Z, Enter copies), or save it.

## AI plan limits and coding agents

Claude Code, Codex and Antigravity tell Hull themselves; it reads no key.

The limits are asked for anew each time their panel or their page in Settings opens, and by the button in the panel.
Claude Code answers that itself, signed in as it is, without a model: nothing of the plan is used. Codex cannot be
asked this way; what it last wrote is read again. Nor is Antigravity: its limits are those that came with its last answer.

Accounts are added and removed in Settings, under **AI limits**. Each shows its company's logo, how its email address begins
(the eye in the panel shows all of it) and its plan.

- **Codex** writes its limits into its sessions, and Hull finds them there. Its address is only in the file with its keys,
  which Hull does not open, so it goes by its name.
- **Claude Code** gives them to its status line, with a Pro, Max or Ultra plan. **Connect** adds Hull's line to
  `~/.claude/settings.json`, changes nothing else there, and keeps the file as it was beside it
  (`settings.json.before-hull`). From then on its limits also come with each of its answers. A
  status line of your own is left alone: copy Hull's there and put it in yourself. **Remove** takes Hull's line out again.
- **Antigravity** gives them to the status line of its command line tool, `agy`; its app alone does not tell them. **Connect**
  adds Hull's line to `~/.gemini/antigravity-cli/settings.json`, below the line Antigravity has itself, and is otherwise as for
  Claude Code. Each group of models has limits of its own, such as "Gemini 5 h" and "Gemini 7 d".
- **More than one account**: after you sign in to another one with `/login`, Hull keeps the limits of both, each as they
  were last told. Accounts with a folder each (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`) are found beside the first, as
  `~/.claude-work` is, or chosen with **Choose folder**.

  By hand, and with the island told when an agent is done:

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
  `{"name": "Budget", "windows": [{"label": "Tokens", "used": 40, "of": 200}]}`. **Make a file** puts an example there.

## Names and keys

- **Rest on an icon** for half a second and its name shows, with its shortcut: on the bar and at the dock's ends, for tray
  icons (their program's own tip), pinned apps that are not running, and the control centre's buttons that have only a
  picture. The next icon's shows at once. An open app shows its windows instead.
- **The first time Hull runs**, a card of three pages welcomes you. It comes by itself once, and never to somebody who already
  has a settings file. "Show the welcome" in the search and in Settings > Updates and about brings it back.
  - **Welcome to Hull**: the keys to know, and how to leave Hull. The card stays while you try them, and one you pressed gets a
    tick.
  - **Good to know**: what is easy to miss, such as the clipboard history, the shelf and right clicks. What you turned off is
    left out.
  - **Make it yours**: the ten themes, put on at once; the apps pinned to Windows' taskbar, to have them on the dock too
    (Windows' own pins stay as they are, and a site pinned as an app is left out); and what Hull should do about newer
    versions, which is Off until you choose.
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

With nothing typed, all apps. A right click on one has **Pin to search**: pinned apps are tiles at the beginning of that list,
and the first one is chosen, so Win and then Enter starts it. The arrows go through the tiles and on into the list. Drag a tile
to put it elsewhere among them; a right click unpins it. Settings > Search and tools > Pinned app size makes them smaller or
larger.

Apps, and every file and folder in your own folder (`C:\Users\you`), with Documents, Pictures and so on where they are
somewhere else. Left out is what nobody looks for:

- what is hidden, and names that begin with a dot (AppData is hidden);
- what tools put there: `node_modules`, `target`, Python environments, and `build`, `dist` or `out` beside a project's own
  file such as `package.json` (your own folder called "build" is found);
- what is inside the folders of game launchers and package managers (Epic Games, SteamLibrary, scoop...);
- files that only programs open (`.dll`, `.tmp`, unfinished downloads...).

It goes twelve folders deep and keeps 200,000 names at most. New ones, and ones that were renamed or deleted, are noticed as they come and go,
with no restart: Windows says that something changed, and a few seconds later Hull looks again.

Where the search opens is a setting (Settings > Search and tools > Opens): in the middle of the screen, or beside its icon,
wherever that is: the search item of the bar or the dock, else the start button. Over an icon low on the screen the box is at
the bottom and the results go up from it, the best one next to the box.

Files anywhere else come from Windows' own index, a moment after you stop typing, below the rest. Which places it has is set in
Windows' settings, under Searching Windows. The last row takes the words to the web in your browser; nothing is sent before
you choose it. An address such as `github.com/vyeos` opens as one.

The box takes text as any other does: the arrows, Home and End move in it (with Shift they choose), Ctrl+A, C, X and V,
a click, a drag, a double click on a word.

**A right click** (or Shift+F10) on an app or a file: open, run as administrator, pin to the dock, show in folder, copy its
path, uninstall. Uninstall asks once more and then starts the app's own uninstaller; when Hull is not sure which that is (and
for Store apps) it opens Windows' list of apps.

Every app can be pinned to the dock from there. The dock keeps a program or a Store app, and its windows gather on the
pin. An app that is neither (a game's shortcut from Steam, a console) is kept by its name in "All apps": the pin starts
it, and its windows stand beside the pin.

## Commands about the app in front, sound, drives and text

Type a part of the name in the search, or give one a shortcut in Settings > Shortcuts.

| Command | What it does |
|---|---|
| Force quit the app in front | Ends the program at once; what it has not saved is lost, so it wants Enter (or its shortcut) twice. Of the file manager only the window closes. An app that runs as administrator cannot be ended this way |
| Switch sound output | The next of your speakers and headphones, in turn |
| Eject a USB drive | Windows finishes writing and lets go of the drive, or Hull says that something on it is in use. With several in, the search lists them; `eject` and `usb` list them too |
| Screenshot to text | Draw a box around some text: it is on the clipboard. Windows' own text recognition reads it on your PC, in the languages you have installed; no picture is kept. Esc or a right click leaves it |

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

Win+Ctrl+1 to 9 take the window in front to that virtual desktop, and you go there with it. ("Move the window to desktop
N" in the shortcuts, and in the search for the desktops there are.) A window of an app that runs as administrator stays
where it is, as Windows lets Hull move none of those. In Windows these keys go to a window of the app at that place on its
taskbar; Backspace in Settings > Shortcuts gives them back.

Win+R opens Windows' Run box. To have it open Hull's search instead: `hull keys set search Win Win+S Win+R`. (In Settings the
keys you press take the place of all the command had, so Win would no longer open search.)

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
at Hull's taskbar and follow it to every edge, Win opens Hull's launcher (not Start), tray icons go to Hull rather than Explorer, a Store app starts,
and Explorer's taskbar is as before when Hull stops. 13/13 pass. This is the approach RustyFiles' dock and Seelen UI use.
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
| `--banners` | Pop-ups show new notifications beside Explorer (always on in Shell mode) |
| `--all` | Everything above |
| `--for <seconds>` | Stops by itself |

With RustyFiles' Dock on, leave `--tray-host`, `--alt-tab` and `--win-keys` off: RustyFiles also hosts the tray and
hooks those keys, and the two fight over them.

Shortcuts with `--win-keys`: Win (search), Win+E (files), Win+D (desktop), Win+S (search), Win+A (control centre),
Win+N (notifications), Win+Ctrl+I (Hull settings), Win+Z (snap layouts), Win+M (minimise all), Win+Shift+M (bring them back), Win+1..9 and 0 (dock apps),
Win+Ctrl+1..9 (the window in front to that desktop). Win+arrows are Windows' own snapping (Hull's in Shell mode, halves only).
While a window that runs as administrator is in front, Windows tells Hull of no key: Win then opens Windows' Start, and Hull
takes its place as soon as it comes. Ctrl+Esc always opens Windows' own.

Other commands: `hull selftest <part>` (see below), `hull probe <part>` (tries one part with no UI: mode, tasks, apps, search, audio, brightness, status,
notify, startup, sign-in, taskbars, tray, update, limits, pins, all), `hull startup` (lists startup apps; `--run` starts them, Shell mode only),
`hull settings`, `hull stop`, `hull --restore` (brings Explorer's taskbar back if anything went wrong), `hull --shots <folder>` (saves a picture of each
window and quits; nothing is taken over). `--shots <folder> use-clipboard`, run twice with `LOCALAPPDATA` naming a folder with `hull-test` in its path, tells whether
saved clipboard entries come back. `--shots <folder> use-settings` tries the Settings window out, only with
`APPDATA` pointing at a folder named hull-test.

## Self-tests

`hull selftest <part>` drives a part with real Windows input or real programs, checks the result and puts everything back.

Your own Hull is safe from them. They work on a copy of your settings, and what they keep goes with them. Most run beside the
Hull that is running; `tray`, `keys`, `takeover`, `panels`, `banner`, `notes`, `settings`, `dock`, `edges`, `in-the-way` and `screens` need what only one Hull can have, so it
stops for them and Windows' own taskbar shows meanwhile. It starts again when the test ends, also when the test is cut off.

| Command | What it proves |
|---|---|
| `hull selftest tray` | Programs' `Shell_NotifyIcon` calls reach Hull (icon, tip, picture), a click reaches the program, removal works; an icon its program sent before Hull started, and never again, is found; `--alone` answers without Explorer, as in Shell mode |
| `hull selftest keys --edge` | Win, Win+S (and typing a search), Win+R (Windows' Run box), Win+A, Win+N, Win+arrows (Windows' own, quarters too), Win+Z, Alt+Tab (open, cancel, switch, switch back), Win+1, Win+0, Win+Ctrl+1 and 2 (with two desktops), Win+D (also after a window was opened again), Win+M and Win+Shift+M, Win+X then R, Win+E, drag-to-edge; a Win tap Hull did not hear still ends in Hull's search, also when Windows' Start is slow, and Ctrl+Esc in Windows' Start; no taken key reaches the app; no key left held |
| `hull selftest launch` | A Store app, a desktop app from its shortcut and a Control Panel item start and show their windows |
| `hull selftest takeover` | Every part on with Explorer hidden underneath (see above) |
| `hull selftest exit-explorer`, `shell`, `store`, `restore-explorer` | The Shell-mode trial: ends Explorer, checks Hull as the shell and Store-app starts, brings Explorer back |
| `hull selftest banner` | A notification posted through Windows shows in a pop-up with its app's logo (the test removes it again) |
| `hull selftest notes` | A click on a notification (pop-up, panel) brings its app to the front, whether it has to start, is behind another window or minimized, for a desktop and a Store app; a right click on a screenshot's brings up Snipping Tool (Character Map, Calculator and Snipping Tool must be closed) |
| `hull selftest glass` | A layer of glass is under the dock, the top bar and Settings, at their place and right under them, comes along to the front and goes with them |
| `hull selftest fullscreen` | Under a window that covers the screen as games do, the dock, the bar and the island hide, stay hidden when they are placed again, and come back; an ordinary maximized window hides none; an auto-hidden bar that was out is away after it. As beside other screens, a hidden bar stays inside its own and leaves the edge free. Covers the screen for some seconds at a time |
| `hull selftest settings` | With the real mouse and keys: Settings dragged to the left, the right and the top, onto a place of Hull's layouts, and with Win+arrows: it is where any window would be, drawn to its corners, and has its own size again when it is dragged away |
| `hull selftest dock` | With the real mouse: a click on an app's tile minimizes its window and the next brings it back, also with two windows, each with a tile of its own if you ask for that, and also on the outermost pixels of the screen, on all four edges and in both shapes (the dock goes round the screen for half a minute); the processor and the memory, one above the other, open their own; a preview stays while the pointer is on it and shows its window; a desktop and a Store app open in front, from a pin and from search (Character Map and Calculator must be closed) |
| `hull selftest edges` | With the real mouse: the dock, hidden until its edge is touched, comes out in the corners, beside them and in the middle, also when another program has a window above all others there; out, its items are clicked on the last row of the screen; under a full-screen window it stays away |
| `hull selftest in-the-way` | With a real window, moved about: the dock and the bar that hide only while a window is in their way hide for one that is moved there, maximized or brought back, and are out again when it is moved off, minimized or closed; the edge brings them out over it; with full screen, and with the dock on the left. Your other windows are minimized meanwhile |
| `hull selftest screens` | Needs a second screen. With the real mouse and a real window: a dock and a bar on each screen come out, hide and make way for windows by themselves; a panel opens on the screen it was asked for on, in that screen's scaling, and keeps only the dock there; maximized windows end at the dock and bar of their screen, and a strip left over on any screen is given back; a full-screen window takes away only its own screen's. Your other windows are minimized meanwhile |
| `hull selftest shelf` | With the real mouse: files, and things that are no files yet, dragged from another program onto the shelf, also with the dock hidden, and all of them out again; nothing comes out when it is off |
| `hull selftest picker` | With the real mouse: the pointer is the dropper, the glass is really seen over everything and zooms, colours picked to the pixel with either button, several kept with Shift, the preferred value and the others copied, Esc stops it (copying is tried only when the clipboard holds plain text, which is put back) |
| `hull selftest swipes` | Swipes of three and four fingers, from the moment Hull has understood them: the switcher held open and picked from, Task View, the desktop and back, the desktops; Windows' own actions for them are set aside in Explorer and put back |
| `hull selftest items` | Scrolling over the volume on the bar, on the dock and in the control centre turns it, and the other way round when that is set; the wheel over the volume's pop-up turns it, its knob is dragged, and it stays as long and leaves afterwards; the battery as an item has its place in both sizes (none without a battery), says what Windows does, and opens and closes the control centre; the processor's speed and the graphics card are read while their page or item shows, and not before. Presses no key and moves no pointer; the volume goes up and down, also to 30%, and is put back. Takes nothing over, about a minute |
| `hull selftest desktops [--five]` | A window of another program and its dialog are taken to the next desktop and back, and to none that is not there; maximized, with the shortcut's keys still held, and asked back on the way; one left hidden by a Hull that died is shown again. One step and several at once end where asked, and how long each takes is said; `--five` opens what is missing of five desktops for that, and closes it again. Takes nothing over; needs two desktops, and changes between them for about half a minute (with `--five`, a minute) |
| `hull selftest desktop-menu` | With the real mouse: a right click on the empty desktop opens Hull's menu alone; "Show more options", Shift, a file or folder (when one shows) and the setting switched off open Windows'; how long each takes to be there. Minimizes every window for about half a minute and brings them back; changes no files |
| `hull selftest frames` | One frame of the dock, the control centre, search, Settings and a window preview, and the pointer going to another window in Task View, is drawn and handed over within 8.3 ms, the time between two refreshes at 120 Hz (on mains power; battery saver takes the processor down to a part of its speed). Takes nothing over, about 20 s |
| `hull selftest commands` | The search palette's commands do what they say, run by name with Enter (not those that would cut the PC off; sleep and shut down up to where Windows would be told) |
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
| Notifications | Panel and pop-up pass | Before Studio: Windows still delivered notifications and Hull's banner showed them |

Hull never sets itself as the Windows shell on its own. Testing Shell mode means signing in to a separate Windows
account whose shell is set to Hull, or exiting Explorer for a few minutes.

## Top bar styles and space

`[topbar] style` is the bar's shape:

- **islands** (default): each part of the bar (left, centre, right, cut at the island) is a floating pill of the island's
  colour; the space between them is see-through and click-through.
- **floating**: one bar with a gap around it.
- **hanging**: each part grows out of the screen's edge, flat there and rounded on the other side.
- **bar**: one bar from edge to edge. The screen below it gets rounded corners (none with `sharp` or `windows` corners).
- **clear**: no background, only a faint shade behind the text so that it can be read on any wallpaper.

On a bar in one piece (floating, bar, clear) the date and time are on the bar itself, and there is no island.

`[topbar] size`: **small**, **medium** (default) or **large**, the bar's height and everything on it. How round the bar is
follows `corners` like everything else.

`[topbar] reserve` and `[dock] reserve` (default true): windows stop at the bar or dock; false, they float over windows.
Auto-hidden, neither takes space.

`[dock] hide_for_windows` and `[topbar] hide_for_windows` (with `auto_hide`; Settings: "Only while a window is in its
way"): the dock or bar stays out as long as no window lies where it is, and slides away when one is moved or opened
there, is maximized, or fills the screen. It comes back when that window is moved off, minimized or closed, and the
edge of the screen brings it back as before. The windows that count are those on the dock (not minimized, on this
desktop), by what is seen of them. Windows says when the one in front moves; for the rest Hull looks once a second. With a
dock or bar on every screen each looks for windows in its own way only.

## Pop-ups

Volume, brightness and Hull's confirmations show in a pill of their own a little apart from the bar (or the dock,
`[popups] osd = "bottom"`), and step below a notification that is showing. Notifications are cards: in the middle
below the bar (`notifications = "top"`) or in a corner (`"top-right"`, `"bottom-right"`). None of them ever covers the
bar, the island or the dock, also while these are hidden or windows may lie under them.

Move the pointer onto the volume or the brightness while it shows: it stays, and has a knob. The wheel or two fingers turn it
(5 a notch, as everywhere), and the knob can be dragged; a press beside it brings it there. It leaves a second and a half
after the pointer does. One that comes up under a pointer at rest leaves by itself.

## The dock

- **One tile per app.** Its windows are in the preview and at the top of its menu. A click minimizes the app's window
  when it is in front, and brings the one used last forward when none is. Win+1…9 and 0 go through them.
  A browser's profiles share its tile; a site installed as an app has its own.
- **A tile for every window** (`[dock] separate_windows`, off by default; Settings > Layout > *A tile for every window*):
  an app's windows have a tile each, side by side, where its one tile would be; a pinned app's are in its pin's place. The
  preview, the menu (which says the window's title), a click and the amber light are about that window alone. Tiles have
  no titles: rest on one to see which it is. They shrink when there are many. Win+1…9 and 0 still count apps and go
  through an app's windows, as on Windows' taskbar. Drag a tile among its app's others to order them; dragged further,
  they all go. Hidden minimized windows have no tile then: Alt+Tab, Task View or their app's pin brings them back.
- **Push the pointer against the screen's edge** and click: what is in line with it is pressed, whether a tile, the start button,
  the shelf or an item, in both shapes. A right click, dragging and resting work there too. Between two islands you still
  reach the window below.
- **Window previews** (`[dock] previews`): rest on a tile for a quarter of a second and the window's live picture rises
  above it; the next tile's shows at once. With the pointer on a picture, it is lit and its window shows at full size
  where it is, until the pointer leaves. Click it to go to the window, × or a middle click closes it. Drag a picture off the
  card and its window moves to where you let go, on another screen too; Esc gives up.
- **An app that wants your attention** (`[dock] attention`) has its tile lit in amber until you go to it.
- **The battery** (the bar's and the dock's button, the control centre) is green while plugged in, with a bolt while it
  charges; on battery it is white above 20%, yellow from 20% to 10% and red below. Rest on it to read how long it lasts:
  "Battery 62%", and "3 h 10 min left" below it. The control centre says it too, at its foot and in its battery control when
  that is medium. It is Windows' own reckoning: while Windows has none, as just after unplugging, nothing is said.
  It can be an item of its own too, anywhere on the bar and the dock (Settings > Layout, or dragged out of the control
  centre): small is its picture, medium has the percentage. A click opens the control centre. On a PC without a battery
  it is not offered and takes no room.
- **Rest on the volume** (the bar's and the dock's) to read how loud it is and, below that, where it plays: "Volume 40%",
  "Headphones (Realtek(R) Audio)". It is the name Windows gives the output, so you see whether your headphones are used.
- **What you start opens in front**, with the keyboard, also when it takes a while (up to 20 seconds). If you go to
  another window meanwhile, that one stays in front.
- **Preview minimized windows** (`[dock] preview_minimized`, off by default): they show their last picture in the dock's
  previews and in Alt+Tab, where they otherwise say "Minimized". One never shown yet has a card with its icon.
- **Magnification** (`[dock] magnify`, 0 to 100, a slider in Settings): tiles grow under the pointer and push their
  neighbours aside.
- **Hide minimized windows** (`[dock] hide_minimized`, off by default): the dock leaves them out. Alt+Tab and Task View
  still have them, and so does the menu of their app's tile. A click on a pinned app brings its minimized window back.
- **Two rows of small items** (`[dock] two_rows`, off by default; Settings > Layout): the dock stays as high as it is, and
  what is on it takes less of its length. Tray icons are smaller and in two rows (side by side on a side edge). On a dock
  along the top or bottom, of the processor, the graphics card and the memory, two that are next to each other stand one
  above the other, in the order they have: a small picture and the number each, whatever size they have otherwise. Clicks, tips and dragging work in both
  rows. Small tiles have no room for two rows, nor has the top bar: there everything stays in one.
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
- **To move it** among the items of the top bar or the dock's ends: right-click it, or Settings > Layout > *Move the shelf to*. There it
  always shows and can be dragged like any item (with files on it, a drag takes those out). "Put beside the apps" brings it back.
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
- **Settings > Search and tools > Colour picker** has the preferred format and what each button does: copy, show all of them, or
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
- **Clipboard history** (Win+V; Settings > Search and tools): the texts and pictures copied while Hull runs. The list is on the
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
  - Settings > Search and tools sets how many are kept (200) and for how long after you last used them (a month); pinned ones stay
    and do not count. Pictures together take at most 512 MB. *Delete all* there removes every one.
  - With it off, nothing new is kept and Win+V is Windows' own. What was saved stays until you delete it.

## Notifications, the calendar, moving things

- **Clicking a notification** (its pop-up, or a card in the notification centre) opens the app it
  came from and dismisses it. Hull brings up the app's open window, or starts the app; with no app it can find, it
  says so and the notification stays. **A right click on a screenshot's notification** opens the picture in Snipping Tool's editor
  (when Snipping Tool saved it to the Screenshots folder; else Snipping Tool alone). The notification centre opens under the bell (top right), scrolls with the wheel, by dragging,
  by its scroll bar, and with PgUp/PgDn/Home/End.
- **The clock** (or the island, when it shows nothing) opens a month calendar under it. ‹ › or the wheel change the
  month, the month's name goes back to today, and Esc closes it. Days with something on have a dot; click one to see it
  below, and the + to add something. Click one of Hull's own to change it: its day, time and title are one line of text
  (`29 dec 15:00 Dentist`; `tomorrow 16:00 Dentist` moves it), Enter keeps it, Esc does not. The week starts on the day Windows' region settings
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
- **Scrolling turns volume and brightness the wrong way for you?** Turn on "Reverse scrolling for volume and brightness"
  (Settings > Control centre, or `[scroll] reverse_levels`). It counts on the bar, on the dock, over the pop-up and for every
  volume and brightness in the control centre. Lists, pages and the place in what plays scroll as they did.
- **The control centre's controls**: the pencil at its foot (or Settings > Control centre > Arrange) lets you
  arrange them. Hidden controls wait in a panel of their own beside the control centre: drag one across to show it, or
  back to hide it, or click its "+" or "−". Drag within the control centre to order them. The panel opens on whichever side
  has room, and past the control centre where neither side does. Reset and Done are at the top. A toggle dragged
  out onto the bar or the dock stays in the control centre too. A control on the bar dragged into the control
  centre leaves the bar. Round toggles go four to a row, wide ones two to a row, sliders and the rest across. Each is
  saved to `[control_centre] controls`, and `[dock] left` / `right` hold the dock's ends.

## A menu of Hull's own on the desktop

Off at first; Settings > System > "Hull's menu on the desktop" (`[desktop] menu`) switches it on. A right click on an empty part
of the desktop then opens a short menu that is there at once: New folder, Paste (while files are on the clipboard), Display
settings, Personalise, Hull settings.

- **Windows' full menu**, with what other programs add to it, is the last row, "Show more options". Shift with the right click
  opens it straight away.
- **Files and folders** on the desktop keep Windows' menu, and so does the menu key. So does a click right after the pointer
  has come to the desktop or an icon was moved: Hull takes a click only once it knows where the icons are (a moment), and leaves
  Windows any it is not sure of.
- **New folder** has Explorer ask for its name, as Windows' own does, but the folder goes to the next free place, not to the
  pointer. **Paste** is for files; Windows asks and shows the progress.
- While it is on, Hull hears the mouse (a hook that only looks at right clicks, and at whether the pointer is on the desktop).
  Off, or once Hull has ended, however it ended, there is none, and the desktop is as it always was.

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

Tried with two screens of different size and scaling (2880 × 1800 at 200%, 3840 × 2160 at 300%): `hull selftest screens`.

- **Every screen** (`[dock] all_monitors`, `[topbar] all_monitors`, off by default): a dock at the bottom and a bar at
  the top of each screen. Screens that come or go are followed.
- **Which windows** (`[dock] windows`: `all` or `here`): each dock shows every window, or only those on its screen. A
  window taken to another screen (dragged, with Win+Shift+arrows, or by its preview) changes docks at once.
- The island and the pop-ups stay on the main screen. The other screens' bars show the date and time
  in its place.
- The control centre, notifications and the launcher open on the screen whose bar or dock you used, or else the one
  under the pointer.
- **Auto-hide** is each screen's own: touching an edge brings out the dock or bar there and leaves the other screens'
  hidden. A panel keeps out the one it opened from. The island follows the main screen's bar.
- Windows makes a taskbar for a screen that comes, and keeps its strip free though Hull hides it. Hull gives the strip back
  on every screen, as on the main one.
- The snap layouts opened by a key show on the screen of the window they are for.
- A full-screen app hides only its own screen's bars. A bar
  that is hidden, or on its way, is never seen on the screen beyond that edge.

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
| Notification banners | Moved off the screen as they appear (`sys/shell_hide.rs`); pop-ups show them |
| Volume and media pop-up | The volume and media keys are Hull's (`Out::Media`); the island shows the level |
| Snap bar and snap flyout | Off while Hull runs (`EnableSnapBar`, `EnableSnapAssistFlyout`, put back on exit and by `hull --restore`); dragging a window to the top shows Hull's snap layouts |
| Task View (Win+Tab) | Hull's Task View: live previews, the virtual desktops, close buttons |
| Quick-link menu (Win+X) | Hull's menu, also on a right click of the dock's start button. Windows' letters work (shown at the right): Win+X, U, R restarts. Hull settings (H) and Quit Hull (Q), which brings Windows' taskbar back, are at its end |
| Search (Win+S) | The search palette |
| Alt+Tab | Hull's switcher, with live previews (DWM thumbnails). While it is open: letters narrow it, 1 to 9 go to a card, Delete closes the chosen window. What is typed goes nowhere else, not even to the log |

Still Windows': the Run box (Win+R), snapping with Win+arrows, most Win+Shift chords (Win+Shift+S snips), Widgets (Win+W), virtual desktop switching itself, File Explorer windows.

## The icon

"Keel": a hull in cross-section, a deck over a perfect half-circle, on a graphite squircle. `assets/icon.html` draws it
in HTML and CSS; `assets/render-icon.ps1` renders it with a headless Chromium browser to `hull-icon.png` (1024 px),
`hull.ico` (built into hull.exe by `build.rs`) and `hull-256.png`, and `hull-tile.png` is the tile alone, edge to edge.

Hull draws `hull-tile.png` (built into the program) wherever it shows its logo: the Settings window, its tile in the dock
and Alt+Tab, the window's title icon, and the dock's start button when that is set to "Hull" (it fills the whole tile).
The picture is recoloured to the icon colour from Settings > Look > Hull's logo (`icon_color`; empty follows the
accent) by turning its hue and scaling saturation and brightness, so the deck and the tile stay grey. The program file's
own icon (Explorer, shortcuts) stays the default indigo. The other directions considered are in `docs/logo-options.html`.
