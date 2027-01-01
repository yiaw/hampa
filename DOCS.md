# Hampa documentation

Detail moved out of the README so the front page stays short. This
describes the current `main` branch and the v0.19.49 release.

## Install detail

Windows 10 or 11 with the WebView2 Runtime (included with Windows 11).
The installer downloads `hampa.exe` from the latest GitHub release,
requires the matching `hampa.exe.sha256`, and refuses to install when
the checksum is missing or does not match. It keeps the previous exe
as `hampa.exe.bak` for one-step rollback, creates Desktop and Start
Menu shortcuts, and registers an uninstall entry in Windows Settings.
Data in `%APPDATA%\Hampa` is never touched by install, update, or
uninstall.

Cross-compile from Linux:

```sh
cargo xwin build --release --target x86_64-pc-windows-msvc
```

## Why it stays light

- **Native shell, lazy engine.** The home page and interface run with
  no web-engine process. One shared engine environment serves normal
  and private tabs and is created on the first site, not at startup.
- **Sleeping tabs.** Background tabs are suspended, then put to sleep
  after the configured idle time (default 10 minutes): the renderer
  is shut down and only the URL and title are kept. At most 3 tabs
  stay awake; under memory pressure the least recently used
  background tab sleeps first. Clicking a tab wakes it at its
  previous scroll position.
- **Honest RAM meter.** The toolbar shows the private memory of
  Hampa's own process tree only. Clicking the meter sleeps the other
  tabs.

Measured on 26 December 2026 (v0.3.0, private memory of the process
tree; home page plus Wikipedia, GitHub, and Mozilla tabs clicked
awake in turn):

| Session | Memory | Processes |
| --- | ---: | ---: |
| Home page only | 2.7 MB | 1 |
| Three sites clicked awake | 267 MB | 7 |
| Same tabs after 30 s idle | 131 MB | 6 |

These numbers are from v0.3.0 and have not been re-measured as a
benchmark for the current release. Treat them as evidence of the
design, not a current benchmark.

## Features

- Tabs: pinned tabs, named groups with collapse, duplicate, reopen
  closed tab/group, session restore with background tabs asleep,
  per-site zoom, tab mute, find in page. When tabs no longer fit,
  the strip keeps the active tab visible and puts the rest behind
  an overflow button that opens the open-tabs search; narrow tabs
  show their favicon only.
- Narrow windows: the toolbar folds in stages based on the client
  width in logical pixels, keeping the address bar at least 240
  logical pixels wide while any stage allows it. The RAM meter
  folds first, then downloads, home, the bookmark star, and
  forward; back, reload, the address bar, and the menu always
  stay, and folded actions remain in that same menu with full
  labels. No extra process or renderer is involved.
- Private tabs (Ctrl+Shift+N, no history) and disposable tabs
  (Ctrl+Shift+E: isolated data folder deleted on close, auto-close
  timer). Links opened from a private or disposable tab stay in that
  kind.
- Bookmarks and history stored locally, with search, sorting,
  single-entry delete, Netscape HTML import/export, and address
  suggestions. A corrupted data file is quarantined instead of
  crashing or being silently overwritten; a failed save is reported.
- Ad and tracker blocking for listed domains, including subresources,
  with a settings toggle that applies to live tabs.
- Popup and popunder defense: popups not initiated by the user and
  popups to known ad networks are blocked; a cross-site open that did
  not come from clicking a link opens in a background tab without
  stealing focus, and repeated background opens are blocked.
- Crash recovery: if a tab renderer dies the page reloads; if the
  browser engine process dies the active tab is rebuilt from its
  saved URL instead of staying black, and background tabs rebuild
  when activated. Repeated crashes stop auto-recovering and offer
  Ctrl+R.
- Reader mode (including saving the article as a plain-text file
  or copying it to the clipboard),
  picture-in-picture, print to PDF, screenshot, QR code for the
  current address, copy clean/Markdown links with known
  tracking/sensitive parameters removed (the path and other
  parameters stay, so a clean copy is not a safety guarantee;
  the same clean copy is also a row in site information, after
  Copy full address).
- Site permission prompts decided per origin and stored only in
  Hampa's own settings; private and disposable tabs are always asked
  and never stored.
- Downloads panel with pause/resume/cancel where the server supports
  it. Download file names are sanitized for Windows.
- Unpacked-folder extensions (normal tabs only), search engine
  choice, DNS-over-HTTPS setting, dark/light themes, Indonesian and
  English UI.
- Address-bar hygiene: embedded passwords are never shown on reading
  surfaces or copied, deceptive user names get a persistent real-host
  marker, and internationalized hosts are stored as canonical
  punycode. A lock icon marks HTTPS without a host certificate error;
  HTTP and certificate problems get a warning icon, and clicking
  either opens site info.

## How it works

Rust with tao and wry on top of WebView2; the interface is native
Win32 drawn with GDI, with one native edit control for the address
bar. Tab state, settings, bookmarks, reading list, and history are
local JSON inside a Windows DPAPI envelope (current-user scope),
migrated in place from older plaintext files on load. Pure decision
logic lives in `src/logic.rs` with unit tests that run on any
platform; Windows-only wiring lives in `src/main.rs` and
`src/native.rs`.

## Limitations

- Not yet verified as a daily driver on real Windows hardware for
  every path; some features have unit tests and a cross-compile
  check only.
- No code signing yet (SmartScreen may warn); the installer verifies
  the release SHA-256.
- Extensions are unpacked folders only; extension popups and options
  pages are not hosted yet.
- A paused or interrupted download resumes only when the server
  supports it.
- DNS settings are best-effort Chromium DoH flags and apply after a
  restart.
- Profile JSON is DPAPI-protected for the current Windows user, so a
  copied profile does not open under another account or machine.
  User-chosen exports stay plaintext with a warning.
