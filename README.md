<p align="center"><img src="assets/logo.svg" width="96" alt="Hampa logo"></p>

# Hampa

A lightweight Windows browser in Rust. The interface is native Win32
drawn by the Rust process itself, and the web engine starts only when
the first site opens.

![License: MIT](https://img.shields.io/badge/license-MIT-green)
![Language: Rust](https://img.shields.io/badge/language-Rust-orange)
![Platform: Windows](https://img.shields.io/badge/platform-Windows-blue)

## Status

Hampa is pre-1.0 and developed in the open. It is usable, but it has
not yet earned a daily driver claim for every path. There is no code
signing yet, so Windows SmartScreen may warn on first run. The
installer verifies the release SHA-256 before installing.

## Install

Windows 10 or 11. One-line per-user installer in PowerShell, no admin
rights:

```powershell
irm https://raw.githubusercontent.com/yiaw/hampa/main/install.ps1 | iex
```

It installs to `%LOCALAPPDATA%\Programs\Hampa`, creates Desktop and
Start Menu shortcuts, and registers an uninstall entry. Your data in
`%APPDATA%\Hampa` is never touched by install, update, or uninstall.

A portable `hampa.exe` and its `.sha256` checksum are on the
[latest release](https://github.com/yiaw/hampa/releases/latest).

Build from source:

```sh
cargo test
cargo build --release
```

## Why it stays light

- Native shell, lazy engine. The home page runs with no web-engine
  process.
- Sleeping tabs. Idle background tabs release their renderer and
  wake at the previous scroll position.
- Honest RAM meter. The toolbar shows the private memory of Hampa's
  own process tree.
- A living home sky. Seven themes color the shell around pages; the home
  sky reacts to the local clock and measured RAM (Void stays a
  black galaxy with no sun and no crescent), and you can set
  your own wallpaper image instead. Home shortcuts show each
  site's real icon, bundled in the executable, no network needed.

## Features

Tabs with groups and session restore, private and disposable tabs,
bookmarks and history, ad and tracker blocking with a per-site
exception and blocked count in site information, popup and popunder
defense, crash recovery, reader mode, picture-in-picture, downloads,
unpacked-folder extensions, and Indonesian and English UI. Reader
mode can save the article as a plain-text file for offline reading,
or copy it to the clipboard. Site information in the menu shows the
real host and connection type of the active tab, including local and
internal pages; an encrypted connection does not prove a site is
honest, and certificate details are not shown. Its Copy host row
copies only the parsed host, plus a non-default port when there is
one — no scheme, userinfo, path, query, or fragment. The Copy
origin row below it copies only `scheme://host`, plus a
non-default port when there is one; an internationalized host is
copied in its canonical punycode form, not its Unicode look-alike
form, and pages without an HTTP/HTTPS origin show the row disabled
with the reason. The Copy full address row below it copies the
tab's address exactly as it is, including path, query, and
fragment — only userinfo is removed, and its label warns before
the click that the query can contain tokens. The Copy clean
address row below that removes only known tracking/sensitive
parameters and userinfo; the path and other query/fragment
parts stay, so secrets in the path or under unknown parameter
names still copy, and its label says so before the click — it
is not a safety guarantee. Copying a host, an origin, or an
address is not proof that a site is safe, official, or
trusted.

Full feature list, how it works, measurements, and limitations:
[DOCS.md](DOCS.md).

## License

MIT. See [LICENSE](LICENSE).
