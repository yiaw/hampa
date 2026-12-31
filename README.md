<p align="center"><img src="assets/logo.svg" width="96" alt="Hampa logo"></p>

# Hampa

A lightweight Windows browser in Rust, designed to keep memory use low
and measurable. The shell —
toolbar, tab bar, address field, home page, and panels — is native Win32
drawn by the Rust process itself. Opening Hampa starts no web engine at
all: the engine starts only when the first site opens.

![License: MIT](https://img.shields.io/badge/license-MIT-green)
![Language: Rust](https://img.shields.io/badge/language-Rust-orange)
![Platform: Windows](https://img.shields.io/badge/platform-Windows-blue)

## Status

> [!WARNING]
> The latest published release (v0.19.40) lags behind the `main` branch
> and does not yet include everything described below — in particular
> crash recovery, the current popunder defense, and DPAPI-protected
> profile storage landed on `main` after that release. The feature
> list describes `main`; build from source if you need those fixes
> before the next release is cut.

Hampa is pre-1.0 (0.19.x) and developed in the open. The core browser is
usable, but it has not yet earned a "daily driver" claim: some paths are
covered by unit tests and a Windows cross-compile check only, without a
verified click-through on a real Windows machine. Known gaps are listed
under [Limitations](#limitations) instead of being hidden. There is no
code signing yet, so Windows SmartScreen may warn on first run; the
installer verifies the release SHA-256 instead.

## Install

Windows 10 or 11 with the WebView2 Runtime (included with Windows 11).
One-line per-user installer in PowerShell — no admin rights, installs to
`%LOCALAPPDATA%\Programs\Hampa`, creates Desktop and Start Menu shortcuts,
and registers an uninstall entry. Data in `%APPDATA%\Hampa` is never
touched by install, update, or uninstall:

```powershell
irm https://raw.githubusercontent.com/yiaw/hampa/main/install.ps1 | iex
```

A portable `hampa.exe` is also on the
[latest release](https://github.com/yiaw/hampa/releases/latest). To build
from source:

```sh
cargo test
cargo build --release            # on Windows
cargo xwin build --release --target x86_64-pc-windows-msvc   # cross-compile from Linux
```

## Why it stays light

- **Native shell, lazy engine.** The home page and interface run with no
  web-engine process. One shared engine environment serves normal and
  private tabs and is created on the first site, not at startup.
- **Sleeping tabs.** Background tabs are suspended (engine suspend
  plus a low memory target), then put to sleep after the configured idle
  time (default 10 minutes): the renderer is shut down and only the URL
  and title are kept. At most 3 tabs stay awake; under memory pressure
  the least recently used background tab sleeps first. Clicking a tab
  wakes it at its previous scroll position.
- **Honest RAM meter.** The toolbar shows the private memory of Hampa's
  own process tree only — not every engine process on the system.
  Clicking the meter sleeps the other tabs.

Measured on 26 December 2026
(v0.3.0, private memory of the process tree, the same number the meter
shows; home page plus Wikipedia, GitHub, and Mozilla tabs clicked awake
in turn):

| Session | Memory | Processes |
| --- | ---: | ---: |
| Home page only | 2.7 MB | 1 |
| Three sites clicked awake | 267 MB | 7 |
| Same tabs after 30 s idle | 131 MB | 6 |

These numbers are from v0.3.0 and have not been re-measured for the
current release; treat them as evidence of the design, not a current
benchmark.

## Features

- Tabs: pinned tabs, named groups with collapse, duplicate, reopen closed
  tab/group, session restore with background tabs asleep, per-site zoom,
  tab mute, find in page.
- Private tabs (Ctrl+Shift+N, incognito, no history) and
  disposable tabs (Ctrl+Shift+E: isolated data folder deleted on close,
  auto-close timer). Links opened from a private or disposable tab stay
  in that kind, so history and cookies never leak into the normal
  profile through a new-tab link.
- Bookmarks and history stored locally as JSON, with search, sorting,
  single-entry delete, Netscape HTML import/export, and address
  suggestions. A corrupted data file is quarantined instead of crashing
  or being silently overwritten; a failed save is reported, not hidden.
- Ad and tracker blocking for listed domains, including subresources,
  with a settings toggle that applies to live tabs.
- Popup and popunder defense: popups not initiated by the user and
  popups to known ad networks are blocked; a cross-site open that did
  not come from clicking a link (the classic video-player popunder)
  opens in a background tab without stealing focus, and repeated
  background opens are blocked. Clicked links and same-site opens
  behave normally.
- Crash recovery: if a tab's renderer dies the page reloads; if the
  browser engine process dies the active tab is rebuilt from its
  saved URL instead of staying black, and background tabs rebuild when
  activated. Repeated crashes stop auto-recovering and offer Ctrl+R.
- Reader mode, picture-in-picture, print to PDF, screenshot, QR code for
  the current address, copy clean/Markdown links with tracking
  parameters removed.
- Site permission prompts (camera, microphone, location, and similar)
  decided per origin and stored only in Hampa's own settings; private
  and disposable tabs are always asked and never stored.
- Downloads panel with pause/resume/cancel where the server supports it.
- Unpacked-folder extensions (normal tabs only), search engine choice,
  DNS-over-HTTPS setting, dark/light themes, Indonesian and English UI.
- Address-bar hygiene: embedded passwords are never shown on reading
  surfaces or copied, deceptive user names (`bank.example@real-host`)
  get a persistent real-host marker, and internationalized hosts are
  stored as canonical punycode with a conservative Unicode display
  guard. A lock icon marks HTTPS without a host certificate error;
  HTTP and certificate problems get a warning icon instead, and
  clicking either opens site info.

## How it works

Rust with tao and wry on top of WebView2; the interface is native Win32
drawn with GDI, with one native edit control for the address bar. Tab
state, settings, bookmarks, reading list, and history are local JSON
inside a Windows DPAPI envelope (current-user scope), migrated in place
from older plaintext files on load. Pure
decision logic (URL classification, sleep policy, popup and crash
recovery rules, sanitizers) lives in `src/logic.rs` with unit tests that
run on any platform; Windows-only wiring lives in `src/main.rs` and
`src/native.rs`. All webviews share one WebView2 user data folder and
one identical browser-argument string, so DNS and extension changes
apply on restart.

## Limitations

- Not yet verified as a daily driver on real Windows hardware for every
  path; some features have unit tests and a cross-compile check only.
- No code signing yet (SmartScreen may warn); the installer verifies
  the release SHA-256.
- Extensions are unpacked folders only; extension popups and options
  pages are not hosted yet.
- A paused or interrupted download resumes only when the server
  supports it.
- DNS settings are best-effort Chromium DoH flags and apply after a
  restart.
- Profile JSON is DPAPI-protected for the current Windows user, so a
  copied profile does not open under another account or machine; the
  WebView2 user data folder (cookies, site storage) keeps WebView2's own
  protection, and user-chosen exports stay plaintext with a warning.

## License

MIT. See [LICENSE](LICENSE).
