<p align="center"><img src="assets/logo.svg" width="96" alt="Hampa logo"></p>

# Hampa

A lightweight Windows browser with a space theme, built for 8 GB laptops: a small Rust shell on top of WebView2, the Chromium engine that ships with Windows. The web engine is not custom built and is not claimed to be.

![License: MIT](https://img.shields.io/badge/license-MIT-green)
![Language: Rust](https://img.shields.io/badge/language-Rust-orange)
![Platform: Windows](https://img.shields.io/badge/platform-Windows-blue)

The visual identity is deep space: a near-black blue background, static stars drawn once (no running animation), thin orbit lines, and a cyan accent. A light mode with the same blue accent is included.

## Install (Windows)

Download `hampa.exe` from the [latest release](https://github.com/yiaw/hampa/releases/latest), or run the one-line installer in PowerShell:

```powershell
irm https://raw.githubusercontent.com/yiaw/hampa/main/install.ps1 | iex
```

Bookmarks and history are stored locally as JSON; a corrupted data file falls back to defaults instead of crashing.

## Features

- Sleeping tabs: idle background tabs have their renderer shut down while the URL and title are kept, freeing their RAM. Click a tab to wake it.
- Memory cap: when process memory passes the configured limit, inactive tabs are put to sleep automatically. At most 3 tabs stay awake; the least recently used background tab sleeps first.
- One shared WebView2 environment for the toolbar, normal tabs, and private tabs (InPrivate), instead of a separate process group per tab kind. One-time tabs keep their own isolated folder while awake.
- RAM meter in the toolbar showing the private memory of Hampa and its own WebView2 processes only, not every WebView2 process on the system. Click the meter to sleep the other tabs.
- Separate data profiles per tab type, so the app can run on a secondary Windows desktop without disturbing the main one.
- Tab bar and toolbar: add, close, and switch tabs, page titles, and local JSON session restore with background tabs asleep from the start.
- Work dashboard home page: clock, RAM usage and its cap, open and sleeping tab counts, search, and site shortcuts drawn as small orbiting planets. Internal address: `hampa://beranda`.
- Disposable tabs (Ctrl+Shift+E): no history, a separate data folder deleted when the tab closes, and an auto-close timer of 5 to 60 minutes with a countdown on the tab.
- Private WebView2 incognito tabs (Ctrl+Shift+N) with no history.
- Shortcuts: Ctrl+T/W/Shift+T, Ctrl+Tab, Ctrl+L, Ctrl+D, Ctrl+Shift+O, Ctrl+H, Ctrl+J, Ctrl+F, Ctrl+P, F11.
- Bookmarks, history, find in page, zoom, and print.
- Bookmark import from a Chrome, Edge, or Firefox HTML export file (Bookmarks panel, file picker): folders are flattened, duplicates and non-http(s) links such as `javascript:` are skipped, at most 1,000 bookmarks per import, no extra dependency added.
- Dark and light themes, three-dot menu, Indonesian and English UI.
- Ad and tracker blocking for main-frame navigation to listed domains.
- Encrypted DNS choices (System, Google, Cloudflare, Quad9, AdGuard, OpenDNS, CleanBrowsing, or custom), applied as WebView2 browser arguments.
- Downloads to the Downloads folder with a pill indicator and a download list.
- Local data only, in `%APPDATA%\Hampa` (settings, bookmarks, history, session JSON) and `%LOCALAPPDATA%\Hampa` (WebView2 data). No telemetry, no account.

![Hampa home page](assets/tangkapan-beranda.png)

## Measured memory

Measured on an i5-8265U laptop with 8 GB RAM on 26 December 2026, counting the private memory of the Hampa process tree (shell plus its own WebView2 processes), the same number the toolbar RAM meter shows. Both versions opened the same session: home page plus Wikipedia, GitHub, and Mozilla tabs, each tab clicked awake and left to settle.

| | v0.1.0 | v0.2.0 |
| --- | ---: | ---: |
| Executable size | 640 KB | 645.5 KB |
| Home page, 3 tabs asleep | 261 MB, 13 processes | 176 MB, 8 processes |
| All tabs clicked awake, settled | 535 MB, 16 processes | 453–459 MB, 10 processes |
| Window startup | about 1.6 s | about 1.7 s |

In v0.2.0 at most 3 tabs stay awake, so the home tab went back to sleep while the three sites stayed open; v0.1.0 kept all four awake. The shell itself uses about 4 MB of private memory; the rest is WebView2.

The same session was also measured in Madify 1.2.2 (portable build from its official GitHub release) on the same laptop, with the same private-memory process-tree method, three readings each:

| | Hampa v0.2.0 | Madify 1.2.2 |
| --- | ---: | ---: |
| Executable size | 645.5 KB | 1,687 KB |
| Home page only | 170–172 MB, 8 processes (3 more tabs asleep) | 7 MB, 1 process (fresh profile, engine not started yet) |
| Home + Wikipedia, GitHub, Mozilla awake | 426–471 MB private, 767–838 MB working set, 10 processes | 271–275 MB private, 577–610 MB working set, 9 processes |
| After 60 s idle, same tabs | not measured | 267 MB private, about 30 MB working set (background tabs suspended) |
| Window startup | about 1.7 s | about 1.3 s by the same remote-launch timing |

In this test Madify used less memory with the three sites open, mainly because its interface is native and its engine starts only when a site opens, while Hampa's interface and home page run in WebView2. Hampa's executable is smaller. Madify's installer is 2,260,992 bytes and its portable zip is 1,252,891 bytes.

## Installation

Requirements: Windows 10 or 11 with the WebView2 Runtime (included with Windows 11). Hampa is currently a portable executable prototype, with no installer yet. Maintainers can build a portable zip plus SHA-256 checksum with `package-portable.ps1`; the zip contains only `hampa.exe`, `LICENSE`, and this README.

## Usage

Build and run from source:

```sh
cargo test
cargo build --release
# result: target/release/hampa.exe
```

Cross-compile from Linux:

```sh
cargo xwin build --release --target x86_64-pc-windows-msvc --xwin-arch x86_64
# result: target/x86_64-pc-windows-msvc/release/hampa.exe
```

## How it works

The shell is written in Rust with tao and wry on top of WebView2. Tab state, settings, bookmarks, and history are stored as local JSON. Sleeping a tab destroys its webview and keeps only the URL and title, which is where the memory saving comes from. All webviews share one WebView2 user data folder and one identical browser-argument string (no spare renderer, process-per-site, capped renderer count and disk cache); differing arguments in one folder make WebView2 refuse to create webviews, so DNS changes apply on restart.

## Limitations

- Subresource blocking is not available yet: wry does not expose WebResourceRequested, so scripts and images inside a page are not blocked. The domain list and integration point live in `src/logic.rs`.
- Downloads have no progress percentage, speed, or pause and resume, because wry only exposes start and finish events.
- DNS settings are best-effort Chromium DoH flags and apply to new webviews. Restart the app after changing DNS.
- No installer and no code signing yet.
- Spanish and Mandarin UI translations are planned, not included.

## License

MIT. See [LICENSE](LICENSE).
