# Hull: research notes

Hull is our own Windows shell, written in Rust. This page records what each part of the shell has to do, how Explorer does it
today, how Hull does it, and what is known to be hard. It was written before the design: the first goal is to prove every part can
work.

References read for it (shallow clones, December 2026):

- **RustyFiles** (`gelenmedya/rustyfiles`, Rust, MIT): `crates/rf-win/src/{trayhost, tray_wire, winkey, switcher, toasts,
  sysstatus, startup, desktop, dock, shellhost}` and `docs/design/{shell-host, shell-gaps, shell-keys, tray-host, taskbar-hide}.md`.
  It runs beside Explorer by default and has an experimental "real shell" switch. Its notes record what broke when its author ran it
  with Explorer closed, which is the most useful material anywhere on this subject.
- **ManagedShell** (`cairoshell/ManagedShell`, C#, Apache-2.0), the library under Cairo Desktop and RetroBar:
  `WindowsTray/TrayService.cs`, `WindowsTasks/TasksService.cs`, `Common/SupportingClasses/StartupRunner.cs`,
  `Common/Helpers/ShellHelper.cs`, `AppBar/*`. It runs both beside Explorer and as the shell.
- **Cairo Desktop** (`cairoshell/cairoshell`, C#): how a full shell is assembled from ManagedShell.

## Two modes

Every part has to work in two situations, and they differ more than expected:

| | **Beside** (Explorer is running) | **Shell** (Hull is the Winlogon shell, no Explorer) |
|---|---|---|
| How Hull starts | a normal program | `HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon\Shell` names `hull.exe` |
| Who owns `GetShellWindow()` | Explorer's `Progman` | Hull (`SetShellWindow` on its desktop window) |
| Taskbar | ours, and Explorer's is hidden (optional) or left alone | ours only |
| Tray icons | our `Shell_TrayWnd` in front of Explorer's, **relaying every message to it** | our `Shell_TrayWnd` answers alone |
| Win-key shortcuts | Explorer has registered them: only a low-level keyboard hook can take them | `RegisterHotKey(MOD_WIN, ...)` works, because nobody holds them |
| Media/volume keys | Explorer answers | nobody does unless we take `HSHELL_APPCOMMAND` from the shell hook |
| Minimized windows | hidden off-screen (Explorer set `ARW_HIDE`) | drawn as little title bars at the bottom left until we set `ARW_HIDE` |
| Work area | Explorer manages it, we ask through `SHAppBarMessage` | we set it with `SPI_SETWORKAREA` |
| Startup apps | Explorer runs them | we run them |
| Store-app launch through `shell:AppsFolder` | works | **fails** with "class not registered" (RustyFiles, measured): use `IApplicationActivationManager` |
| The shell's file engine (`IFileOperation`) | works | can hang without UI flags (RustyFiles, measured) |

Hull detects the mode at start from `GetShellWindow()` and re-checks it every few seconds: if the shell window's owner changes
(Explorer was started or closed), the parts that depend on the mode switch over.

**Development always happens in Beside mode.** Shell mode is only ever tried in a separate Windows account.

## Recovery, before anything else

A shell that crashes leaves the user with no taskbar and no Start. Hull must always leave a way back:

- Beside mode: anything Hull hides (Explorer's taskbar) is shown again on exit, on Ctrl+C, and from a panic hook. If Hull is
  killed, `hull --restore` shows it again.
- Shell mode: Ctrl+Alt+Del → Task Manager → Run new task → `explorer.exe` always works. RustyFiles goes further with a separate
  watchdog process (`rustyfiles-shellguard`) that starts Explorer if its shell crashes repeatedly or Shift is held at sign-in. Hull
  should copy that before Shell mode is used day to day.

## The parts

### 1. Taskbar (running and pinned apps)

**Explorer:** the taskbar lists top-level windows and hears about new ones through the shell hook.

**Hull:**
- Which windows are tasks (from RustyFiles' `tasklist.rs`, matching Explorer's rules): visible, not cloaked by DWM
  (`DwmGetWindowAttribute(DWMWA_CLOAKED)`: other virtual desktops and suspended Store apps), top-level, and either no owner and no
  `WS_EX_TOOLWINDOW`, or `WS_EX_APPWINDOW`.
- Live updates: `RegisterShellHookWindow` and the registered message `SHELLHOOK` (`HSHELL_WINDOWCREATED`, `HSHELL_WINDOWDESTROYED`,
  `HSHELL_WINDOWACTIVATED` / `HSHELL_RUDEAPPACTIVATED`, `HSHELL_REDRAW`, `HSHELL_FLASH`). In Shell mode also `SetTaskmanWindow`, so
  Windows treats us as the task manager window.
- Grouping: by AppUserModelID (`SHGetPropertyStoreForWindow`, `PKEY_AppUserModel_ID`), else by program path.
- Icons: `WM_GETICON`, then `GetClassLongPtr(GCLP_HICON)`, then the program's icon via `SHGetFileInfo`.
- Clicks: `SetForegroundWindow` (with the `AllowSetForegroundWindow` / `AttachThreadInput` workaround when Windows refuses),
  `ShowWindow(SW_RESTORE)`, `SW_MINIMIZE`.
- Taskbar progress, overlay badges and thumbnail buttons (`ITaskbarList3`): in Shell mode Windows sends them to the task manager
  window as `WM_USER + 64` (progress value), `+65` (progress state), `+79` (overlay icon) and so on. ManagedShell's
  `TasksService.cs` has the full table. Beside Explorer they go to Explorer only, and we do not get them.
- Reserving the screen edge: `SHAppBarMessage(ABM_NEW / ABM_QUERYPOS / ABM_SETPOS)` beside Explorer. In Shell mode nobody answers
  those, so Hull sets the work area itself, and has to answer other programs' appbar messages (they arrive at our `Shell_TrayWnd` as
  `WM_COPYDATA` with `dwData = 0`).
- Hiding Explorer's taskbar (Beside mode, optional): `ShowWindow(SW_HIDE)` on `Shell_TrayWnd` and every
  `Shell_SecondaryTrayWnd`, and again whenever Explorer broadcasts `TaskbarCreated`. RustyFiles' `taskbar-hide.md` notes that
  Explorer sometimes shows its taskbar again on its own, so this has to be re-checked on a timer.

**Difficulty:** medium. Jump lists are separate and hard (RustyFiles parses the `.automaticDestinations-ms` compound files);
they are not part of the first pass.

### 2. Tray icons

**Explorer:** a program calls `Shell_NotifyIcon`. shell32 finds the first top-level window of class `Shell_TrayWnd` and sends it
`WM_COPYDATA`:

| `dwData` | What | Layout |
|---|---|---|
| 0 | appbar message (`SHAppBarMessage`) | `APPBARMSGDATAV3` |
| 1 | notify icon: `NIM_ADD / MODIFY / DELETE / SETFOCUS / SETVERSION` | `u32` signature `0x34753423`, `u32` message, then `NOTIFYICONDATAW` with **32-bit handles** (hWnd, hIcon, hBalloonIcon are `u32` even on 64-bit Windows) |
| 3 | "where is icon X?" (`Shell_NotifyIconGetRect`) | `WINNOTIFYICONIDENTIFIER` |

**Hull:** registers the class `Shell_TrayWnd` (classes are per process, so this is allowed while Explorer runs), creates a hidden
topmost tool window, and broadcasts `TaskbarCreated` so every program adds its icons again. Programs then find our window first,
because `FindWindow` returns windows in z-order and ours is topmost.

- Beside mode: every message is **passed on unchanged** to Explorer's `Shell_TrayWnd` (`SendMessage` with the same `WM_COPYDATA`)
  and Explorer's answer is returned. That is RustyFiles' approach, and it keeps Explorer's own tray working exactly as before.
  ManagedShell instead pushes Explorer's tray window to the bottom of the z-order, which is a more invasive change.
- On exit: destroy our window first, then broadcast `TaskbarCreated` again so programs re-add their icons to Explorer.
- Clicks: we post the icon's `uCallbackMessage` to its owner window. The packing depends on the icon's version (from
  `NIM_SETVERSION`): version 0–3 sends `(wParam = uID, lParam = mouse message)`; version 4 sends
  `(wParam = MAKEWPARAM(x, y), lParam = MAKELPARAM(mouse message, uID))`, plus `NIN_SELECT` / `WM_CONTEXTMENU` after a click.
  Before posting, `AllowSetForegroundWindow(owner process)` so the program's menu can come to the front.
- Icons arrive as an `HICON` owned by the other process. It is valid in ours (icons are shared GDI objects), so we draw it
  with `DrawIconEx`. Copy it with `CopyIcon` straight away, because the owner can destroy it at any time.
- Balloons (`NIF_INFO`): Windows 10/11 normally turn these into toasts. As a tray host we receive the text and must show it ourselves.

- Not every program hears `TaskbarCreated`: Stremio, and anything made with native-windows-gui, adds its icon once. Started
  before Hull, its icon was in Windows' tray and never in Hull's. Explorer does not list its icons, but it keeps one key for
  each there ever was (`HKCU\Control Panel\NotifyIconSettings`: program, `UID` or `IconGuid`, tooltip, a PNG), and
  `Shell_NotifyIconGetRect` tells whether a window has that icon now, also while Explorer's taskbar is hidden. Hull asks
  about every window of the programs that run (20 to 280 ms, on a worker), tells the ones it lacks `TaskbarCreated` once
  more, and fills in what still does not come. Only the click message is missing then: it is known for that toolkit, and
  for others a click opens the program.

**Unknown:** RustyFiles' `tray_wire` notes that the trailing fields of the 24H2/26H2 wire format have not been captured. Hull
parses the documented part only and never drops a message it cannot parse: it relays the raw bytes.

**Difficulty:** medium. Well understood, undocumented but stable for 20 years.

### 3. Desktop (wallpaper and icons)

**Explorer:** `Progman` / `WorkerW` windows at the bottom of the z-order, with a `SysListView32` of the Desktop folder.

**Hull:**
- One borderless window per monitor at the bottom of the z-order (`HWND_BOTTOM`, re-applied on `WM_WINDOWPOSCHANGING`), with
  `WS_EX_TOOLWINDOW` so it is in no taskbar and no Alt+Tab.
- Wallpaper: `PaintDesktop(hdc)` draws the user's wallpaper and colour into our window. That is the same API classic shells use, and
  it needs no image decoding of our own. RustyFiles decodes the picture itself for its fit modes; that can come later.
- Items: the user's Desktop folder plus the Public Desktop (`SHGetKnownFolderPath(FOLDERID_Desktop / FOLDERID_PublicDesktop)`),
  icons from `SHGetFileInfo(SHGFI_ICON)`, opened with `ShellExecuteEx`. Watched with `ReadDirectoryChangesW` (later).
- In Shell mode: `SetShellWindow(our desktop)`, then signal the named event `ShellDesktopSwitchEvent` (ManagedShell's
  `SetShellReadyEvent`) so programs that wait for the shell to be ready carry on.
- Beside mode: our window sits just above Explorer's desktop and covers it (RustyFiles' "cover mode").

**Known limits:** a normal window belongs to one virtual desktop, so on a second virtual desktop the user would see Explorer's
desktop (RustyFiles' finding). Showing on every desktop needs an undocumented interface.

**Difficulty:** medium (easy for a first version; icon positions, drag and drop and context menus take the time).

### 4. Start, launcher and search

**Explorer:** `StartMenuExperienceHost.exe` and `SearchHost.exe`, both started by Explorer.

**Hull:**
- App list: enumerate the virtual folder `FOLDERID_AppsFolder` (`SHGetKnownFolderItem` → `IShellItem` →
  `BindToHandler(BHID_EnumItems)`). That returns every desktop app shortcut **and** every Store app, with its parsing name (a path or
  an AppUserModelID). This is the same list as Windows' "All apps".
- Launch: a classic app through `ShellExecuteEx` on its shortcut or exe. A Store app (AppUserModelID) through
  `IApplicationActivationManager::ActivateApplication`, because `shell:AppsFolder\<id>` fails without Explorer (RustyFiles, measured).
- Search: our own index, built off the UI thread: the apps, plus file names under the user's main folders. Windows Search
  (`SearchHost`, the `WSearch` service) is not needed. RustyFiles builds a full name index from the NTFS master file table; that is a later
  step.
- Power actions: `LockWorkStation`, `ExitWindowsEx`, `SetSuspendState` (later).

**Difficulty:** medium.

### 5. Alt+Tab

**Explorer:** the task switcher lives inside Explorer and goes with it.

**Hull:** a `WH_KEYBOARD_LL` hook on the UI thread (the hook thread must pump messages). While Alt is held, Tab is swallowed and
opens or advances our switcher; releasing Alt activates the chosen window; Esc cancels.
- Order: `EnumWindows` returns top-level windows in z-order, which is close to most-recently-used. RustyFiles lists them the same
  way and notes that it is not a true MRU list. Hull keeps its own MRU list from `HSHELL_WINDOWACTIVATED` to do better.
- Live pictures: `DwmRegisterThumbnail` per card (later; the first version shows titles and icons).
- Rules from RustyFiles' `shell-keys.md`: never swallow Alt itself or a modifier; ignore injected keys; the hook callback does
  nothing slow (no allocation, no logging, no COM); Windows silently removes a hook that takes longer than
  `LowLevelHooksTimeout`, so the callback only posts a message and returns.

**Difficulty:** medium.

### 6. Win-key shortcuts

**Explorer:** owns nearly every Win+ key (Win, Win+E, D, R, X, A, N, S, Tab, numbers, arrows). Win+L is Winlogon's and always works.

**Hull:**
- Shell mode: `RegisterHotKey(MOD_WIN | MOD_NOREPEAT, ...)` for each key, since nobody else holds them. A tap of the Win key alone
  cannot be a hotkey, so it still needs the low-level hook.
- Beside mode: the same low-level hook as Alt+Tab. On Win+<key> that Hull handles, swallow the key's press and release. Then,
  so Windows' Start does not open when Win is released, send one press and release of an unassigned key (`VK 0xE8`): RustyFiles' "mask key".
  The Win key itself is never swallowed, so it can't get stuck.
- Keys Hull takes: Win (tap) → launcher, Win+E → file manager, Win+D → show desktop, Win+R → run box (launcher), Win+A → quick
  settings, Win+N → notifications, Win+1..9 → taskbar app, Win+Z → snap layouts, Win+arrows → snap.

**Difficulty:** medium. Edge cases (elevated window in front, remote sessions, games) are listed in RustyFiles' `shell-gaps.md`.

### 7. Quick settings

| Control | API | Events |
|---|---|---|
| Volume, mute | Core Audio: `IMMDeviceEnumerator` → `IAudioEndpointVolume` | `IAudioEndpointVolumeCallback` |
| Laptop screen brightness | WMI `root\wmi`: `WmiMonitorBrightness` (read), `WmiMonitorBrightnessMethods.WmiSetBrightness` (write) | none we use (poll while the panel is open) |
| External monitor brightness | DDC/CI: `GetPhysicalMonitorsFromHMONITOR` + `SetMonitorBrightness` (dxva2) | none |
| Wi-Fi / Bluetooth on-off | WinRT `Windows.Devices.Radios.Radio` (`GetRadiosAsync`, `SetStateAsync`) | `Radio.StateChanged` |
| Network name and status | WinRT `NetworkInformation.GetInternetConnectionProfile` | `NetworkStatusChanged` |
| Battery | `GetSystemPowerStatus` | `RegisterPowerSettingNotification` |
| Dark mode | `HKCU\...\Themes\Personalize\AppsUseLightTheme` / `SystemUsesLightTheme` + `WM_SETTINGCHANGE("ImmersiveColorSet")` broadcast | registry watch |
| Night light, airplane mode, cast | no public API: open the Settings page (`ms-settings:nightlight`, ...) | - |

RustyFiles' `sysstatus` covers the same list and runs every source on its own MTA thread. Hull does the same.

**Difficulty:** easy to medium for each row. Typing a new Wi-Fi password (Native Wifi `WlanConnect` with a profile XML) is the fiddly one.

### 8. Volume and brightness pop-ups (OSD)

*Studio: the island (`src/ui/island.rs`) took over this job and the banners'; the notes below are how it is fed.*

**Explorer:** draws the pop-up when the media keys are pressed (and, beside it, so does ShellExperienceHost).

**Hull:**
- Volume: `IAudioEndpointVolumeCallback::OnNotify` fires for every change from any source. Hull shows a small topmost,
  non-activating, click-through layered window (`WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED |
  WS_EX_TOOLWINDOW`) for about 1.5 s.
- Brightness: WMI `WmiMonitorBrightnessEvent` (later), or a quick poll after a brightness key.
- In Shell mode the media keys themselves are dead: take `HSHELL_APPCOMMAND` from the shell hook (`APPCOMMAND_VOLUME_UP / DOWN /
  MUTE`, `MEDIA_PLAY_PAUSE`, ...) and act on them. Volume goes through Core Audio. Play/pause goes to the media session
  (`GlobalSystemMediaTransportControlsSessionManager`, WinRT).
- Beside mode: Windows shows its own pop-up too, so Hull's is off unless asked for.

**Difficulty:** easy.

### 9. Startup apps

**Explorer:** runs them after sign-in, and only when it is the shell.

**Hull (Shell mode only)**, sources in the order RustyFiles' `startup/mod.rs` and ManagedShell's `StartupRunner.cs` use:
1. `Software\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run` (HKLM, HKLM 32-bit view, HKCU)
2. `...\CurrentVersion\Run` (HKLM, HKLM 32-bit, HKCU), skipping entries disabled in
   `...\Explorer\StartupApproved\Run` / `Run32` (first byte of the binary value even = on, odd = off)
3. `...\CurrentVersion\RunOnce`: run, then delete the value (only HKCU's can be deleted without admin rights. ManagedShell skips
   HKLM RunOnce, because it can't delete those entries and they would run on every sign-in)
4. The user's and the common Startup folders, with `StartupApproved\StartupFolder`

Commands are split into program and arguments with `%VARIABLE%` expansion and started with `ShellExecuteEx`. Startup-task Store apps
(`windows.startupTask`) are a separate mechanism that Windows runs itself.

Beside Explorer this part only lists what it would run (`hull startup --list`).

**Difficulty:** easy (care needed: a bug here starts programs twice or never).

### 10. Snap layouts

**Explorer:** the snap layout flyout (Win+Z, hover over maximize) and Win+arrows are Explorer's. Dragging a window to the edge is
handled by Windows itself (user32/DWM). Whether drag-snapping still works without Explorer has **not been checked**.

**Hull:** our own layouts, like PowerToys FancyZones:
- Layouts: halves, thirds, quarters, two-thirds/one-third, plus maximize and restore.
- Applied to the foreground window with `SetWindowPos`, corrected for the invisible resize border Windows 10/11 add
  (`DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)` against `GetWindowRect`), inside the monitor's work area
  (`MonitorFromWindow` + `GetMonitorInfo`). A maximized window is restored first.
- Win+Z opens a picker; Win+arrows move between zones.

**Difficulty:** medium.

### 11. Notifications

**Explorer:** toasts are drawn by ShellExperienceHost, and the notification list is part of it.

**Hull:**
- Reading other programs' notifications: WinRT `UserNotificationListener`. RustyFiles measured it on build 26300 from an unpackaged
  program: `GetAccessStatus()` and `GetNotificationsAsync(Toast)` work (8–10 ms a call). The `NotificationChanged` event throws
  `0x80070490` without package identity, so the list is **polled**. Access depends on the user's choice in Settings → Privacy →
  Notifications. Hull only reads the status and never calls `RequestAccessAsync`, which would show a prompt.
- Each item gives the app name, AppUserModelID, time, and the text of its `ToastGeneric` binding.
- Hull shows its own banner for new items, and a list panel.
- `RemoveNotification` / `ClearNotifications` are documented. RustyFiles found that their effect without package identity is uncertain.

**Unknown:** whether toasts still appear when Explorer is not running is not documented. In Shell mode Hull's own banner is
the safe assumption.

**Difficulty:** medium. Showing **new** notifications instantly needs package identity (a sparse MSIX package), which is a later step.

## Stack

- Rust 2024, `windows` 0.62 (the same version as Volt), `windows-core`, and no UI framework. Every part was first proven
  with plain Win32 + GDI; the Studio design (11 Dec 2026) then replaced the drawing, not the windows' logic.
- Drawing (`src/ui/draw.rs`): each Hull window except the desktop is a layered window (`WS_EX_LAYERED`). Direct2D draws
  into a 32-bit premultiplied DIB through an `ID2D1DCRenderTarget`, and `UpdateLayeredWindow` hands the picture to
  Windows with per-pixel alpha, so transparent pixels let clicks through and a whole-window alpha gives fades. The target's
  DPI is the window's, so drawing is in DIPs. No blur behind panels (that needs DirectComposition or undocumented DWM
  calls), so the "glass" is nearly opaque. Shadows are stacked, fading rounded rectangles. Icons are SVG path data
  parsed into Direct2D geometry; app pictures come from the shell's `IShellItemImageFactory` at 96 px (straight alpha:
  read as premultiplied, the edges fringe), Store apps' through `shell:AppsFolder\<AUMID>`.
- Layered windows get no `WM_PAINT`: `gdi::invalidate` posts one `WM_HULL_REDRAW` (coalesced per window) instead.
- Motion (`src/ui/anim.rs`): CSS-style cubic Bézier curves, values that retarget from where they are, and one 15 ms
  timer on the main window that redraws only the windows still moving, then stops. `SPI_GETCLIENTAREAANIMATION` off
  makes every duration zero.
- Virtual desktops: count and current one from `HKCU\...\Explorer\VirtualDesktops` (`VirtualDesktopIDs`,
  `CurrentVirtualDesktop`); moving is Ctrl+Win+Left/Right through `SendInput`, which Hull's keyboard layer lets through.
- Now playing: `GlobalSystemMediaTransportControlsSessionManager` on a worker, polled once a second while the control
  centre is open.
- One UI thread owns every window, the shell hook and the keyboard hook, and runs the message loop. Slow work (search index,
  WMI, WinRT, Core Audio callbacks) runs on worker threads and posts `WM_APP + n` messages back to it.
- Every part is a module with no UI (`src/sys/`), so it can be tried on its own from the command line (`hull probe <part>`).

## Unknowns: what testing settled (10 Dec 2026, this PC, Windows 11 build 26300, beside Explorer)

1. **Tray wire format: settled.** Programs send 1484-byte blocks: the 8-byte header (signature `0x34753423`, NIM code),
   the 956-byte 32-bit-handle `NOTIFYICONDATAW`, then 520 bytes Hull does not need. The header and the known struct parse
   correctly; Hull reads up to 956 and ignores the rest.
2. **Notification access: Allowed.** `UserNotificationListener` lists other apps' notifications without asking; Hull
   never calls `RequestAccessAsync`. The change event still needs package identity, so Hull polls every 3 s.
3. **WMI brightness: works** (read 51 ms; the change event arrives, so the pop-up shows for the brightness keys too).
4. Drag-to-edge snapping without Explorer: Hull now does it itself (a WinEvent hook for "move ended"; on in Shell mode,
   `--edge-snap` beside Explorer). Proven beside Explorer by the key self-test; with Explorer gone **still open**.
5. Store apps without Explorer: **settled, they fail.** `IApplicationActivationManager` returned `0x80040900` after
   45 s with Explorer ended (RustyFiles reports the same). Shell Launcher, which lets Store apps run under a custom shell,
   exists only in Windows Enterprise and Education; this PC runs Home. The second trial (11 Dec) tried four ways, all with
   Hull holding the shell window: the activation manager (blocked past 15 s), the `ms-calculator:` URI (blocked past
   15 s), `shell:AppsFolder\<app ID>` (fails at once: class not registered) and the activation manager again with a plain,
   non-shell `explorer.exe` running (blocked past 20 s). No window opened. **Store apps need Explorer to be the shell** on
   Windows Home; a shell that replaces Explorer there cannot start them. Running beside Explorer, Hull starts them fine. Beside Explorer, 116 of 153 apps start from their shortcut's
   target, 29 are Store apps started by AppUserModelID, 7 need the shell namespace.
6. Notifications without Explorer: **settled, they work.** A notification posted through Windows reached
   `UserNotificationListener` and Hull's banner with Explorer ended.

### Ending Explorer has after-effects (11 Dec)

- The original Explorer (started at sign-in) did not exit on "Exit Explorer": it dropped its shell windows but stayed
  running, and the app-window host (`ApplicationFrameHost`) stayed paired with it. After the trials, Store apps started
  but their windows stayed cloaked (`DWMWA_CLOAKED` = shell), even when started through Explorer itself.
- Fixed by ending every Explorer process so Windows restarted the shell itself (from `userinit`), ending the old
  `ApplicationFrameHost`, and letting Windows restart Explorer once more. Calculator then opened in 0.45 s again.
- Lesson for any future Shell-mode test: sign out and in afterwards, or restart Explorer twice as above; do not rely on
  "Exit Explorer" plus a hand-started Explorer.

### Found in the Shell-mode trial (Explorer ended for about two minutes)

- Exiting Explorer with its taskbar's own "Exit Explorer" message (`WM_USER + 436` to `Shell_TrayWnd`) does not trigger
  Windows' automatic restart; `restore-explorer` starts it again only when nobody holds the shell window (otherwise it
  would open a folder window instead of becoming the shell).
- **RustyFiles did not hide the restarted Explorer taskbar** again: after the trial both showed until RustyFiles' Dock
  was turned off and on (or RustyFiles restarted).
- Explorer started by a test must not inherit the test's output handles, or the caller waits for ever on the pipe.
- After `TaskbarCreated`, no running program re-added its icon to Hull's tray in the first trial. **Explained and fixed:**
  RustyFiles' dock heard the same broadcast, took it for an Explorer restart and moved its own tray window to the front,
  so the icons went to it. Hull now sends `TaskbarCreated` to every window except other (non-Explorer) tray hosts when it
  starts; in the second trial three running programs (GHelper, Google Drive, Claude) re-added their icons to Hull.
- An Explorer started by hand (as `restore-explorer` does) ignores the taskbar's Exit Explorer message;
  `exit-explorer` then ends it as Task Manager's End task does. Windows did not restart it by itself.

### Found while testing

- **RustyFiles is also a tray host.** With its Dock on, RustyFiles registers its own `Shell_TrayWnd` and keeps raising it
  above every other tray window. Programs send icons to the first one in z-order, so two hosts take turns being first.
  Hull therefore only relays to windows owned by explorer.exe, only raises itself above Explorer's tray, and keeps its tray
  host, Win keys and Alt+Tab off by default. Test those with RustyFiles' Dock off.
- **`DrawTextW` faults on an empty string** (the volume pop-up's first paint crashed the process with 0xC000041D). The text
  helpers skip empty strings and give `DrawTextW` spare room for its ellipsis.
- **`SetTaskmanWindow` is not in the SDK's user32.lib**: both undocumented exports are looked up with `GetProcAddress`.
- **Activating a window** uses `AttachThreadInput` to the foreground thread instead of tapping Alt, which opens the menu
  bar in some apps.
- **The keyboard hook needs a thread of its own.** Windows skips a low-level hook that answers late; on the UI thread it
  would wait behind a burst of window changes. Hull's hook thread does nothing else and runs at high priority.
- **Windows' minimize command moves the focus.** `SW_MINIMIZE` activates the next window each time, so after Win+D the
  focus landed on a window left open. Show desktop gives the focus to Hull's own desktop (or taskbar) first, then minimizes
  with `SW_SHOWMINNOACTIVE`.
- **Windows run as administrator are out of reach.** Hull (not elevated) cannot minimize, restore or move them, and
  Windows ignores simulated input while one is in front (UIPI). Explorer has the same limit. Show desktop leaves them
  alone; lifting the limit would need a signed build with `uiAccess`.
- **Folders open in RustyFiles on this PC** (it registered itself for `Folder\shell\open` under HKCU), so Win+E can open
  a new tab in an existing window instead of a new window.
- **Hull's own cost** (release build, taskbar, desktop, pop-ups, search index, notification polling): 11 MB private
  memory, 49 MB working set (mostly shared system DLLs and the wallpaper), 18 threads, a 583 KB program.

### Found while building Settings and fixing the first live run (11 Dec)

- **Notification logos.** `AppInfo.DisplayInfo.GetLogo` only gives a picture for Store apps. For desktop programs Hull
  asks for the icon Windows shows in its app list (`shell:AppsFolder\<AppUserModelID>` through
  `IShellItemImageFactory`). `selftest banner` checks it with PowerShell's ID: 64×64.
- **Logos of senders outside the app list** (17 Dec). Windows Security, Spotify, tray programs and the parts of Windows
  send from IDs that are in no list (`Windows.Defender.SecurityCenter`), and `GetLogo` gives nothing for them. Their icon
  is `IconUri` under `Software\Classes\AppUserModelId\<id>`: a file (its name may start with `@`), or `ms-resource://<name>/...`,
  which `SHLoadIndirectString` finds when given `SystemResources\<name>\<name>.pri` with it. Most are plain white or black
  shapes, so Hull draws them in its own colour on a tile. AutoPlay, Bluetooth, USB and Windows Hello register none.
- **Clear all.** `UserNotificationListener.ClearNotifications` fails with "Element not found" for a program without
  package identity. Hull removes each one by id instead, and drops them from its panel at once either way, so the panel
  never waits on Windows.
- **The panel list was reversed.** Windows already returns notifications newest first.
- **Taskbar strip.** Hiding Explorer's taskbar does not give its strip back: maximized windows stopped above an empty
  band. Hull switches Explorer's taskbar to auto-hide while it runs (`ABM_SETSTATE`), and keeps the user's own setting in
  a marker file in `%TEMP%\hull`, so every exit and `hull --restore` puts it back.
- **Work area with the tray host on.** With Hull's own `Shell_TrayWnd` first in line, the dock's appbar messages reach
  Explorer through Hull's relay, and Explorer then does not recompute the work area when the dock moves. While Explorer's
  taskbar is hidden, Hull checks it every second and sets it to end at the dock's top (`SPI_SETWORKAREA`, with a change
  broadcast). Explorer works it out again by itself when Hull stops.
- **`taskkill /im hull.exe` did nothing.** It sends WM_CLOSE to every top-level window of the process, and only the
  dock's window treated that as "stop". Every Hull window now asks the dock to stop; `hull stop` does the same.
- **Settings is a real window.** It is a layered `WS_EX_APPWINDOW` window that the task list lets through even though it
  is Hull's own, so it shows in the dock and Alt+Tab. Its header drags it (`HTCAPTION` outside the controls).
- **Settings file.** Plain TOML (a small reader, no crate), at `%APPDATA%\Hull\hull.toml`. Hull checks its modification
  time once a second and applies a change live; take-over parts apply on restart.
- **Where the file lands.** Processes started by the Claude desktop app may see a private copy of `%APPDATA%` and of
  `HKCU` (packaged-app redirection). Start Hull from a normal terminal or at sign-in, so the settings and the "start at
  sign-in" entry are the real ones.

### Found in the second live run (11 Dec)

- **The bars vanished unless Settings was open.** With the bars auto-hidden, the work area is the whole screen, so a
  maximized window covers it exactly, and Hull took it for a full-screen game or video. A maximized window (`IsZoomed`)
  no longer counts as full-screen. Settings "fixed" it only by being in front.
- **Self-tests read the user's settings.** The file watcher applied `%APPDATA%\Hull\hull.toml` a second after start even
  when a test asked for defaults. It now runs only when Hull was started to use the file.
- **Colours are worked out, not listed.** The palette is three settings (background, foreground, accent); greys are
  mixes of the first two and fills are the foreground at low alpha, so a light theme needs no separate colour list.
- **Fonts change live.** DirectWrite formats are cached per (face, size, weight...); a settings change bumps a generation
  number and the cache is rebuilt with the new families and text scale on the next draw.
