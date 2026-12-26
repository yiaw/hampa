<p align="center"><img src="assets/logo.svg" width="120" alt="Logo Hampa"></p>

# Hampa

Browser Windows ringan bertema luar angkasa, dibuat buat laptop RAM 8 GB:
shell Rust kecil + WebView2 (Chromium bawaan Windows) lewat tao/wry.
Mesin web bukan buatan sendiri dan tidak diklaim begitu.

Identitas visualnya antariksa: latar hitam kebiruan pekat, bintang statis
sekali gambar (tanpa animasi berjalan), garis orbit tipis, aksen biru cyan.
Mode terang tetap ada dengan aksen biru yang sama.

## Kenapa ringan

- Tab tidur: tab latar yang idle renderer-nya dimatikan, URL dan judulnya
  disimpan, RAM-nya bebas. Klik tab-nya buat membangunkan.
- Batas memori: kalau RAM proses melewati batas yang diatur, tab bukan
  aktif ditidurkan otomatis.
- Meter RAM di toolbar menunjukkan RAM privat Hampa + WebView2-nya saja
  (PrivateUsage proses sendiri dan turunannya, bukan semua proses
  msedgewebview2 di sistem). Klik meter-nya buat menidurkan tab lain.
- Profil data terpisah per jenis tab, dan aplikasi bisa jalan di desktop
  2-3 tanpa mengganggu desktop utama.

## Fitur

- Tab bar + toolbar, tab tambah/tutup/pindah, judul dari halaman,
  session restore JSON lokal (tab latar tidur sejak lahir).
- Beranda dashboard kerja: jam, RAM + batasnya, jumlah tab terbuka dan
  tab tidur, pencarian, shortcut situs berbentuk planet kecil berorbit.
  Alamat internalnya `hampa://beranda`.
- Tab Sekali Pakai (Ctrl+Shift+E): tanpa riwayat, folder data terpisah
  yang dihapus saat tab ditutup, timer auto-tutup 5-60 menit dengan
  hitung mundur di tab.
- Tab privat incognito WebView2 (Ctrl+Shift+N), tanpa riwayat.
- Shortcut: Ctrl+T/W/Shift+T, Ctrl+Tab, Ctrl+L, Ctrl+D, Ctrl+Shift+O,
  Ctrl+H, Ctrl+J, Ctrl+F, Ctrl+P, F11.
- Bookmark, riwayat, find in page, zoom, print.
- Gelap/terang, menu titik tiga, bahasa UI Indonesia/Inggris.
- Ad/tracker blocking: navigasi main-frame ke domain daftar diblokir.
  Batas jujur: wry tidak mengekspos WebResourceRequested, jadi request
  subresource (script/gambar iklan di dalam halaman) belum terblokir;
  daftar domain + titik integrasi ada di `src/logic.rs`.
- DNS terenkripsi pilihan Sistem/Google/Cloudflare/Quad9/AdGuard/OpenDNS/
  CleanBrowsing/custom, diterapkan sebagai argumen browser WebView2
  (flag Chromium DoH, best-effort, berlaku untuk webview baru; ganti DNS
  sebaiknya restart aplikasi).
- Download ke folder Downloads dengan pill + daftar unduhan.
  Batas jujur: wry hanya menyediakan event mulai/selesai, jadi progres %,
  kecepatan, pause/resume belum ada.
- Data lokal saja di `%APPDATA%\Hampa`
  (settings/bookmark/riwayat/sesi JSON) dan `%LOCALAPPDATA%\Hampa`
  (data WebView2). Tanpa telemetri/akun.

## Tangkapan layar

![Beranda Hampa](assets/tangkapan-beranda.png)

## Build

```sh
cargo test
cargo xwin build --release --target x86_64-pc-windows-msvc --xwin-arch x86_64
# hasil: target/x86_64-pc-windows-msvc/release/hampa.exe
```

Di Windows native cukup `cargo build --release`. Syarat jalan: Windows 10/11
dengan WebView2 Runtime (bawaan Windows 11).

## Belum beres

- Blocking subresource, progres/pause unduhan (batas API wry, di atas).
- Installer tanpa admin + code signing menyusul; prototipe portable exe.
- Spanyol/Mandarin menyusul.
