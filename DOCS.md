# Hampa documentation

Detail moved out of the README so the front page stays short. This
describes the current `main` branch and the v0.19.60 release.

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
  no web-engine process. Normal and private tabs use separate
  engine environments (disposable tabs get their own folder), each
  created lazily on the first site of its kind, not at startup.
- **Sleeping tabs.** Background tabs are suspended, then put to sleep
  after the configured idle time (default 10 minutes): the renderer
  is shut down and only the URL and title are kept. The target is
  at most 3 clean tabs awake (active plus two most recent); busy
  tabs (unsaved form, playing media), the picture-in-picture tab,
  and tabs only briefly in the background are exempt, so more can
  stay awake. Under memory pressure the least recently used
  background tab sleeps first. Clicking a tab wakes it at its
  previous scroll position.
- **Honest RAM meter.** The toolbar shows the private memory of
  Hampa's own process tree only. Clicking the meter sleeps the other
  tabs.

No current RAM benchmark is claimed: the last measurement was on
v0.3.0 (26 December 2026) and the browser has changed a lot since,
so those numbers were removed instead of being repeated as if
current. The toolbar meter shows the live number on your machine.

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
- Ad and tracker blocking for a built-in curated list of 281
  ad/tracker/popunder domains (ad networks, analytics, session
  replay, fingerprinting, social trackers, popunders), including
  subresources and ad iframes, with a settings toggle that applies
  to live tabs. The list follows the same categories as
  EasyPrivacy/Disconnect but is not a full EasyList copy and is
  never downloaded at runtime, so it stays light and works
  offline; coverage is narrower than a full list blocker and
  first-party ads on a site's own domain are not blocked.
  Platform home domains, CDN/fonts, captcha, payments, support
  chat, and consent managers are deliberately left out, but
  blocking is not free of functional tradeoffs: some listed
  domains also carry site function, such as the Facebook SDK
  (facebook.net login/comment embeds), Google Tag Manager
  (site tags, including functional ones), OneSignal/Pushwoosh
  push prompts, Eloqua/Pardot marketing forms, Clearbit
  logos/enrichment, Cxense paywall metering, Playwire video,
  and Adjust/AppsFlyer deep-link attribution. A site that
  breaks this way can be excepted per site (below), which is
  the intended remedy. Site information shows whether
  blocking is on for the current site and how many requests
  were blocked in this tab on the current page, and a normal
  tab can click that row to except the site (host plus its
  subdomains) or remove the exception; saved exceptions
  never apply in private or disposable tabs. An excepted
  site may load and open listed ad/tracker destinations, an
  excepted listed domain can itself be opened directly from
  the address bar, a bookmark, or a popup, and reloading or
  navigating within a listed host reached through an
  exception keeps working until the tab leaves that host.
  Affiliate and cashback click-through links can need such
  an exception. Interception filters are WebView2 glob
  patterns covering scheme, non-default port, userinfo, and
  trailing-dot host variants, with the exact host rechecked
  before anything is blocked. On current WebView2 runtimes the
  filters are registered for all request sources, so cross-origin
  iframes and workers are covered too; older runtimes fall back to
  the document-only filter. Whether the host raises the
  interception event for WebSocket handshakes is not yet
  verified on real Windows hardware.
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
  choice, DNS-over-HTTPS setting, Indonesian and English UI.
- Seven themes (Night, Void, Pure black, Dusk, Forest, Light, Paper) color
  the whole shell: tab strip, toolbar, address bar, panels, and the
  home page. The home sky is alive: its phase follows the local
  clock (dawn, day, dusk, night), the sun crosses with the hour
  at dawn, day, and dusk, stars fade and the horizon glow rises as measured RAM
  fills the configured limit, and a 24-segment ring around the
  crescent above the logo shows the RAM share. The exact numbers
  stay in the toolbar meter and the home status line. An optional
  wallpaper image (PNG/JPG/BMP, max 12 MB and 24 megapixels, validated
  before it is saved) can replace the sky;
  it is copied into the profile folder, decoded once, and shown
  under a strong theme-tinted layer so text stays readable. A missing or
  unreadable wallpaper falls back to the sky. Void is the empty
  one: near-black shell, a procedural tilted galaxy on the home
  page, minimal stars, no sun, no crescent or RAM ring, and no
  clock-tinted sky. The six home shortcuts
  (YouTube, Google, GitHub, Wikipedia, DuckDuckGo, Instagram) show
  each site's real icon, bundled in the executable so the home page
  needs no network; a letter marker remains the fallback. The home
  "Search the web" pill is a real form: clicking it moves the native
  edit control into the pill, typing shows there, Enter searches,
  Esc cancels. On the home tab the address bar itself is empty with
  a placeholder, like a new tab in other browsers; the internal
  home address is never shown.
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
