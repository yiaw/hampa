<p align="center"><img src="assets/logo.svg" width="96" alt="Hampa logo"></p>

# Hampa

A lightweight Windows browser with a space theme, built for 8 GB laptops: a small native Rust shell (Win32 toolbar, tabs, and home page) on top of WebView2, the Chromium engine that ships with Windows. The interface is native, so opening Hampa does not start the web engine at all; WebView2 starts only when the first site opens. The web engine is not custom built and is not claimed to be.

![License: MIT](https://img.shields.io/badge/license-MIT-green)
![Language: Rust](https://img.shields.io/badge/language-Rust-orange)
![Platform: Windows](https://img.shields.io/badge/platform-Windows-blue)

The visual identity is deep space: a near-black blue background, static stars drawn once (no running animation), thin orbit lines, and a cyan accent. A light mode with the same blue accent is included.

## Install (Windows)

Run the one-line per-user installer in PowerShell (no admin rights, total download under 1 MB). It verifies the release SHA-256, installs to `%LOCALAPPDATA%\Programs\Hampa`, creates Desktop and Start Menu shortcuts, and registers an uninstall entry in Settings > Apps. Your data in `%APPDATA%\Hampa` is never touched by install, update, or uninstall:

```powershell
irm https://raw.githubusercontent.com/yiaw/hampa/main/install.ps1 | iex
```

Add `-RegisterBrowser` (download `install.ps1` from the release and run it with that flag) to register Hampa as an available browser; Windows still asks you to confirm the default in Settings, nothing is forced. A portable `hampa.exe` is also on the [latest release](https://github.com/yiaw/hampa/releases/latest) if you prefer no installer.

Bookmarks and history are stored locally as JSON; a corrupted data file falls back to defaults instead of crashing.

## Features

- Sleeping tabs: idle background tabs have their renderer shut down while the URL and title are kept, freeing their RAM. Click a tab to wake it.
- Memory cap: when process memory passes the configured limit, inactive tabs are put to sleep automatically. At most 3 tabs stay awake; the least recently used background tab sleeps first.
- Native Win32 interface: toolbar, tab bar, address field, home page, and panels are drawn by the Rust shell itself, not by a webview. The home page runs with no WebView2 process at all.
- One shared WebView2 environment for normal and private tabs (InPrivate), created lazily on the first site, instead of a separate process group per tab kind. One-time tabs keep their own isolated folder while awake.
- Background tabs are suspended (WebView2 TrySuspend plus low memory target) and put to sleep after 25 seconds in the background, so only the tab you are reading keeps a live renderer.
- RAM meter in the toolbar showing the private memory of Hampa and its own WebView2 processes only, not every WebView2 process on the system. Click the meter to sleep the other tabs.
- Separate data profiles per tab type, so the app can run on a secondary Windows desktop without disturbing the main one.
- Tab bar and toolbar: add, close, and switch tabs, page titles, and local JSON session restore with background tabs asleep from the start.
- Work dashboard home page: clock, RAM usage and its cap, open and sleeping tab counts, search, and site shortcuts drawn as small orbiting planets. Internal address: `hampa://beranda`.
- Disposable tabs (Ctrl+Shift+E): no history, a separate data folder deleted when the tab closes, and an auto-close timer of 5 to 60 minutes with a countdown on the tab.
- Private WebView2 incognito tabs (Ctrl+Shift+N) with no history.
- Shortcuts: Ctrl+T/W/Shift+T, Ctrl+Tab, Ctrl+L, Ctrl+D, Ctrl+Shift+O, Ctrl+Shift+D (bookmark all tabs), Ctrl+Shift+K (duplicate tab), Ctrl+Shift+P (pin tab), Ctrl+Shift+G (new tab group), Ctrl+Shift+L (collapse or expand the active tab's group), Ctrl+PageUp/PageDown (previous/next visible tab, wrapping at the ends; collapsed group members are skipped like Ctrl+Tab, a single tab stays put, and Ctrl+Alt+PageUp/PageDown does not switch), Ctrl+Shift+PageUp/PageDown (move the active tab left or right), Ctrl+M (mute tab), Alt+Left/Alt+Right (back/forward in the active tab's history), Ctrl+Shift+C (copy address), Ctrl+Shift+V (paste and go), Ctrl+U (view page source), Ctrl+R/F5 (reload), Ctrl+Shift+R/Ctrl+F5 (reload bypassing cache), Esc (stop loading), Ctrl+H, Ctrl+J, Ctrl+F, Ctrl+P, F11, Ctrl+1 to Ctrl+8 (jump to that tab in display order, pinned, home, private, and disposable tabs included; a number past the tab count does nothing), Ctrl+9 (last tab).
- Bookmarks, history, find in page, zoom, and print.
- Duplicate tab (Ctrl+Shift+K): the copy opens right after the current tab with the same address, title, and zoom, and keeps its kind, so a private tab stays private and a disposable tab gets its own new folder. Loading the copy does not add a second history entry.
- Close other tabs / close tabs to the right (menu, with the exact count in the label; the items are hidden when there is nothing to close): only tabs of the same kind as the active tab are closed, so a bulk close never crosses the private or single-use boundary, and pinned tabs are never closed this way. Sleeping tabs are closed without being woken and no new process is created; the active tab stays active. Closed normal tabs go to the reopen stack right-to-left, so Ctrl+Shift+T brings back the one nearest the kept tab first; private and single-use tabs are never kept in that stack, and a single-use tab's folder is deleted after its renderer is gone.
- Reopen closed tab (Ctrl+Shift+T, also in the menu): the last 25 closed normal tabs can be reopened in their original position with the same title and zoom, and reloading does not add a second history entry. The stack lives in memory for the current session only and is never written to disk, so private and disposable tabs are not kept and a restart starts with an empty stack.
- Named tab groups (Ctrl+Shift+G or the menu): create a group from the active tab (named Grup 1, Grup 2, and so on, up to 20 groups), move the active tab into an existing group from the menu so members sit side by side, remove it, or dissolve the group while its tabs stay open in the same order. The group name prefixes each member tab label. A group is only a label on tabs that already exist: no new process or renderer is created and sleeping tabs stay asleep. Only normal tabs can be grouped; pinned, private, disposable, and home tabs are refused, and pinning a grouped tab removes it from its group. Groups are kept in the saved session for normal tabs and restored on the next start; older sessions without group data load as ungrouped, and a damaged group value loads that tab ungrouped. Duplicating a grouped tab puts the copy in the same group, and reopening a closed grouped tab returns it to its group while the group still exists. A group can be renamed from the menu ("Rename Grup 1"): the address bar becomes the name editor with the old name selected, Enter applies and Esc cancels; empty or control-character names are refused, names are capped at 24 characters, and a name already used by another group is refused so two groups never merge silently. A collapsed group keeps its collapsed state under the new name. A group can be collapsed from the menu or with Ctrl+Shift+L: its members hide behind one label showing the group name and member count, without waking sleeping tabs or creating any process, and clicking the label expands it again. While a group is collapsed, Ctrl+Tab and Ctrl+1 to Ctrl+9 count only visible tabs (the label counts as one), close-other and close-to-the-right never close hidden members, and duplicating, reopening, or moving a tab into the group expands it so the result is visible. The whole group can be closed from the menu ("Close all tabs in Grup 1"), including collapsed members, without waking sleeping members or creating any process; focus moves to the nearest tab outside the group on the right, then the left, and a native home tab opens when no other tab remains. Closed members enter the reopen stack like individually closed tabs and reopen as plain tabs, since their group no longer exists. Collapsed state is kept in the saved session; older sessions load with every group expanded, and a group containing the active tab is expanded on restore so the active tab is never hidden.
- Switch to the previous or next visible tab with Ctrl+PageUp/PageDown or the menu, in the same visible order as Ctrl+Tab/Ctrl+Shift+Tab: collapsed group members are skipped without expanding the group, the ends wrap around, a single tab stays put, the native home tab takes part without starting WebView2, and a sleeping tab wakes exactly as if clicked. No new process or renderer is created. This is focus switching only; with Shift (Ctrl+Shift+PageUp/PageDown) the tab itself moves instead and stops at the edges.
- Move the active tab left or right with Ctrl+Shift+PageUp/PageDown or the menu. A pinned tab only swaps inside the pinned group and an unpinned tab cannot move into it; a grouped tab only swaps inside its own group; any other tab swaps with an unpinned, ungrouped neighbour and hops over a whole neighbouring group block, collapsed or expanded, without joining it or expanding it. At either end the tab stays put instead of wrapping. Moving never reloads a page, wakes a sleeping tab, or creates a process or renderer, and the new order of normal tabs is kept in the saved session.
- Pinned tabs (Ctrl+Shift+P): pinning a normal tab moves it into a group at the left of the tab bar, marked with a "Pin" label, and a pinned tab cannot be closed until it is unpinned with the same shortcut; unpinning moves it to just after the pinned group. Pinned state is kept in the saved session and restored on the next start. Private, disposable, and home tabs cannot be pinned, and duplicating a pinned tab creates an unpinned copy right after the pinned group.
- Bookmark all tabs (Ctrl+Shift+D, also in the menu): every normal tab, pinned and sleeping included, is bookmarked in tab order and the Bookmarks panel opens so the result is visible. Private, single-use, and home tabs are never included, URLs already bookmarked are skipped (the same de-duplication as import), sleeping tabs are not woken, and the store is capped at 1,000 bookmarks.
- Reload (Ctrl+R or F5, also in the menu) reloads the active tab without adding a second history entry. Reload bypassing cache (Ctrl+Shift+R or Ctrl+F5, also in the menu) asks WebView2 for a fresh copy of that tab's page and assets, leaving other sites' caches untouched; if that request is refused it falls back to an ordinary reload instead of doing nothing. The native home tab has nothing to reload and never starts WebView2 for it, sleeping background tabs are not woken, and no new process is created.
- Back and forward (Alt+Left/Alt+Right, also the toolbar buttons) move within the active tab's own history, through the same path as the toolbar. The native home tab does nothing and never starts WebView2 for it, sleeping background tabs are not woken, no new process is created, and at either end of the history nothing happens. In the address bar, the group rename editor, and the find field, Alt+Left/Alt+Right move the cursor word by word instead of navigating, and text fields on a page keep their own keys; Ctrl+Alt+Arrow and Alt+Shift+Arrow do not navigate. Private and disposable tabs move within their own history only, and the shortcut itself writes nothing to the session or history store.
- Copy address (Ctrl+Shift+C, also in the menu) copies the active tab's committed URL exactly to the Windows clipboard, from the page and from the native chrome, with a short "Address copied" note in the native chrome that disappears on its own. The copied address is the committed URL after redirects, not an address-bar draft. The native home tab, `about:blank`, and other internal URLs copy nothing and leave the previous clipboard contents untouched. Private and single-use tabs can be copied because it is a deliberate action, and copying writes the URL to no history, session, or log. In a focused text editor with text selected, Ctrl+Shift+C copies the selected text instead; the menu item still copies the address. No new process or renderer is created and sleeping tabs are not woken.
- Paste and go (Ctrl+Shift+V, also in the menu) opens the Windows clipboard text in a new tab right after the current one, classified exactly like address-bar input with the profile's search engine: a URL, host, or intranet address opens as an address, and free text becomes a search. Only the first non-empty line is used. The new tab keeps the current tab's kind, so a private tab stays private and a disposable tab gets its own new folder; a pinned tab's paste lands unpinned after the pinned group, and pasting from a collapsed group opens outside the group. Clipboard text with a `javascript:`, `data:`, `file:`, `vbscript:`, `blob:`, or `view-source:` scheme is refused with a short note instead of being opened or searched. An empty or non-text clipboard does nothing and is left untouched; reading never changes the clipboard and creates no new process. Very long lines are cut down with a short note (addresses to 2,048 characters, searches to 500), and clipboard text over 256 KiB is ignored. In a focused text editor Ctrl+Shift+V still pastes normally; the menu item still pastes and goes. Normal tabs record history like an ordinary navigation; private and disposable tabs do not.
- View source (Ctrl+U, also in the menu) opens the active tab's page source in a new tab right after it, at the committed address after redirects, not an address-bar draft. Only http and https pages have a source view: the native home tab, `about:blank`, and internal, `data:`, `javascript:`, `file:`, `blob:`, `vbscript:`, or already-`view-source:` addresses are refused with a short note, the tab does not change, and the home tab never starts WebView2 for it. The source tab keeps the current tab's kind, so a private tab stays private and a disposable tab gets its own new folder; a pinned tab's source lands unpinned after the pinned group, and viewing source from a collapsed group opens outside the group. Loading the source does not add a history entry, very long addresses are not cut down, sleeping tabs are not woken, and no process is created beyond the new tab's own renderer. In a focused text editor on the page, in the address bar, in the group rename editor, or in the find field, Ctrl+U is left to the editor; the menu item still views the source. Typing `view-source:` followed by an http or https address in the address bar opens that source view directly.
- Stop loading (Esc while a page is loading, also in the menu) stops the active tab's page load at the WebView2 level, so a heavy page that hangs stops using network and CPU; the half-loaded page stays as it is, the tab's URL and title do not change, and nothing is added to history. Esc first closes an open panel, find, or group rename, and a finished page keeps its own Esc. Explicit file downloads already running are not cancelled. The native home tab never starts WebView2 for it and sleeping tabs are not woken.
- Mute tab (Ctrl+M, also in the menu): muting uses the browser-level WebView2 mute, so media that starts later on the same tab, including WebAudio, stays silent and the page cannot undo it. The muted state belongs to the tab: it survives navigation and sleep/wake, duplicates and reopened tabs inherit it, and normal tabs restore it from the saved session. The tab label shows a muted marker. Home tabs cannot be muted, and mute state for private or single-use tabs is never written to the session.
- Per-site zoom: zooming a normal tab remembers the level for that exact origin (scheme, host, and port) in the active profile, up to 200 sites with the least recently used dropped first. Navigating to a site applies its remembered zoom at the start of the navigation, waking a sleeping tab uses the latest remembered level, and resetting to 100% forgets the entry. Private and disposable tabs neither read nor write these entries; their zoom lasts only for the tab.
- Bookmark import and export in the standard Netscape HTML format (Bookmarks panel, file picker): import flattens folders, skips duplicates and non-http(s) links such as `javascript:`, at most 1,000 bookmarks per import; export writes a file Chrome, Edge, and Firefox can import back. No extra dependency added.
- Dark and light themes, three-dot menu, Indonesian and English UI.
- Ad and tracker blocking for main-frame navigation to listed domains.
- Search engine choice in Settings: DuckDuckGo (default), Bing, Google, or Brave for address-bar searches, remembered per profile and applied immediately without a restart. Existing installs keep DuckDuckGo until the row is clicked. Private and disposable tabs use the same choice as the profile; the engine is never swapped silently. Queries are fully percent-encoded, so symbols like `&`, `+`, and quotes cannot break the search URL. Choosing a different engine sends your searches to that provider, under its own privacy policy.
- Address-bar classification: file names (`file.txt`, `archive.tar.gz`), dotted numbers, and single words become searches with the chosen engine instead of broken host guesses, while real hosts still open directly, including `localhost` and private IPs over http, intranet hosts with a port (`myserver:8080`), IPv6 literals, and domains with a trailing dot. Typed schemes other than http, https, about, and `view-source:` wrapping http/https (for example `javascript:` or `file:`) are searched, never handed to the webview; `view-source:` wrapping any other scheme is refused outright instead of being searched.
- Address suggestions while typing: up to 8 matches from the active profile's own bookmarks and history appear under the address bar, bookmarks first (marked with a star), then by host, title, and path match, with recent history first on ties. Suggestions are computed locally from the profile's JSON data only: no network request, no search-engine suggestions, and no new process or renderer; at most 1,000 bookmarks and the 2,000 most recent history entries are scanned per keystroke. Nothing is suggested for empty or spaces-only text. Private and single-use tabs get no suggestions at all, bookmarks included, and the find field and group rename editor never show them. Arrow keys cycle through the list and back to your typed text, Enter opens the highlighted suggestion in the same tab (or your typed text when nothing is highlighted), Esc closes the list and restores your typed text unchanged, and clicking a suggestion opens it in the same tab; clicking elsewhere, losing focus, or switching tabs closes the list. Suggestions never open a new tab on their own. There are no site icons in the list yet. This has unit tests and a Windows cross-compile check; a real Windows click-through has not been verified yet.
- Site icons (favicons) in tabs: each tab shows the site's 16x16 icon left of its title, taken from the icon WebView2 already fetched for that page (no separate download, no `/favicon.ico` fetch, no HTML parsing, no new process). Only PNG and ICO icons up to 64 KiB and 256x256 are accepted; anything else, or a broken icon, shows a neutral letter marker and the tab keeps working. Normal tabs reuse icons from a memory-only cache of at most 128 entries per profile, dropped when full and never written to disk, session, or history. Private and single-use tabs show the icon only while the tab lives and never enter the cache. Sleeping tabs keep their icon in memory; after a restart tabs start with the neutral marker again. Navigating to a different origin clears the old icon until the new site's icon arrives. This has unit tests and a Windows cross-compile check; a real Windows click-through has not been verified yet.
- Password saving and form autofill: normal tabs can save passwords and autofill forms through WebView2's own profile storage; Hampa keeps no password store of its own and adds no process or renderer for it. The Settings switch is on by default (existing settings files without the field load as on) and applies immediately to tabs that are already open, without reloading them; turning it off stops further saving and autofilling, including in those open tabs, and does not delete what is already saved. Private and single-use tabs always have both off, whatever the switch says, and a sleeping tab picks up the current switch when it wakes. This has unit tests and a Windows cross-compile check; a real Windows click-through has not been verified yet.
- Encrypted DNS choices (System, Google, Cloudflare, Quad9, AdGuard, OpenDNS, CleanBrowsing, or custom), applied as WebView2 browser arguments.
- Downloads to the Downloads folder with a pill indicator and a download list.
- Local data only, in `%APPDATA%\Hampa` (settings, bookmarks, history, session JSON) and `%LOCALAPPDATA%\Hampa` (WebView2 data). No telemetry, no account.

![Hampa home page](assets/tangkapan-beranda.png)

- Subresource ad/tracker blocking: scripts, images, fetches, and frames from known ad and tracker domains are answered with an empty 403 by a WebView2 `WebResourceRequested` interceptor before they reach the network. Filters are registered per blocked domain only, so ordinary site requests never enter the handler. Toggle in Settings.
- Separate profiles (Utama, Kerja, Pribadi, Belajar): bookmarks, history, session, settings, and the WebView2 folder are kept apart per profile. Switching applies on restart.
- Page translation from the menu (auto-detect to the interface language). Note: translation sends the page address to Google Translate.
- Extensions panel (menu > Extensions): install an unpacked extension from its folder (pick its `manifest.json`; the folder is copied in, capped at 2,000 files / 64 MB, symlinks skipped), see each extension's name, version, and declared permissions including content-script host matches, and turn extensions on or off one by one. The master switch is off by default and changes apply on restart. A broken manifest is listed with its error and never loaded. Warning: unpacked extensions are unsigned and can read and change every page; only install folders from sources you trust. Installing from the Chrome Web Store or `.crx` files is not supported: WebView2 does not provide that path, and Hampa does not pretend otherwise.
- Panels scroll with the mouse wheel and highlight the hovered row; home cards, shortcuts, the address field, and the RAM meter use rounded native drawing.
- Opening a link from another app works when Hampa is the default browser: the link opens as the active tab and the previous session is restored behind it.
- Clear browsing history from Settings: the row shows how many entries the active profile holds, the first click asks for confirmation on the same row, and the second click deletes that profile's history file. Bookmarks, the tab session, downloads, cookies, and cache are not touched; the row label says so.
- Clear cookies, cache, and site storage from Settings, with the same two-click confirmation. This signs sites out and removes their offline data and locally saved drafts for the active profile only; bookmarks and downloaded files are kept, and disposable tabs (their own folder) are not touched. If no site tab is open yet, the row says the deletion is marked and it runs before the first site tab loads, instead of claiming the data is already gone.

## Measured memory

Measured on an i5-8265U laptop with 8 GB RAM on 26 December 2026, counting the private memory of the process tree (shell plus its own WebView2 processes), the same number the toolbar RAM meter shows. Session: home page plus Wikipedia, GitHub, and Mozilla tabs, each tab clicked awake in turn.

| | v0.2.0 (web interface) | v0.3.0 (native interface) |
| --- | ---: | ---: |
| Executable size | 645.5 KB | 654.0 KB |
| Home page only | 170–172 MB, 8 processes | 2.7 MB, 1 process |
| Three sites clicked awake | 426–471 MB, 10 processes | 267 MB, 7 processes |
| Same tabs after 30 s idle | not measured | 131 MB, 6 processes (background tabs asleep) |

The same session was also measured in Madify 1.2.2 (portable build from its official GitHub release) on the same laptop with the same method, three readings each:

| | Hampa v0.3.0 | Madify 1.2.2 |
| --- | ---: | ---: |
| Executable size | 654.0 KB | 1,687 KB |
| Home page only | 2.7 MB, 1 process | 7 MB, 1 process |
| Home + Wikipedia, GitHub, Mozilla clicked awake | 267 MB private, 7 processes | 271–275 MB private, 9 processes |
| After idle, background tabs suspended/asleep | 131 MB private after 30 s | 267 MB private after 60 s |

Hampa's interface and home page are native Win32, its WebView2 environment starts only when a site opens, background tabs suspend and then sleep after 25 seconds, and the engine runs with the GPU process folded in (`--disable-gpu --in-process-gpu`). Madify's installer is 2,260,992 bytes and its portable zip is 1,252,891 bytes.

## Installation

Requirements: Windows 10 or 11 with the WebView2 Runtime (included with Windows 11). Maintainers can build a portable zip plus SHA-256 checksum with `package-portable.ps1`; the zip contains only `hampa.exe`, `LICENSE`, and this README. Releases are built by GitHub Actions on version tags and include `hampa.exe`, its SHA-256, the portable zip, and `install.ps1`.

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

The shell is written in Rust with tao and wry on top of WebView2; the toolbar, tabs, address field, home page, and panels are native Win32 drawn with GDI, with one native edit control for the address bar. Tab state, settings, bookmarks, and history are stored as local JSON. Sleeping a tab destroys its webview and keeps only the URL and title, which is where the memory saving comes from. All webviews share one WebView2 user data folder and one identical browser-argument string (no spare renderer, process-per-site, capped renderer count and disk cache); differing arguments in one folder make WebView2 refuse to create webviews, so DNS changes apply on restart.

## Limitations

- Downloads have no progress percentage, speed, or pause and resume, because wry only exposes start and finish events.
- DNS settings are best-effort Chromium DoH flags and apply to new webviews. Restart the app after changing DNS.
- No code signing yet, so Windows SmartScreen may warn on first run. The installer verifies the release SHA-256 instead.
- Extensions are unpacked folders only (see above); extension popups and options pages are not hosted yet.
- Spanish and Mandarin UI translations are planned, not included.

## License

MIT. See [LICENSE](LICENSE).
