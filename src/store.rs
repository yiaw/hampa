//! Penyimpanan JSON lokal: settings, bookmark, riwayat, sesi.
use crate::logic::{
    bookmark_dedupe_key, canonicalize_stored_url, clean_untrusted_text,
    export_bookmarks_html, export_history_html,
    host_of,
    parse_bookmark_import, parse_settings, reading_list_url_ok, resolve_bookmark_index,
    resolve_history_index, resolve_reading_index, validate_bookmark_edit,
    BookmarkEditError, Settings, MAX_READING_ENTRIES, MAX_READING_TITLE_CHARS,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
}

/// Satu entri daftar bacaan profil ini: judul, URL, waktu
/// tambah, status sudah dibaca (manual). Tanpa isi
/// halaman, snapshot, atau favicon unduhan, jadi berkasnya
/// kecil dan tidak ada proses/renderer baru buat panelnya.
/// Field hilang di berkas lama/edit tangan: judul kosong
/// jadi host, waktu 0, belum dibaca.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReadingEntry {
    #[serde(default)]
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub added_unix: u64,
    #[serde(default)]
    pub read: bool,
}

/// Hasil menambah ke daftar bacaan, buat label jujur di UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddReading {
    Added,
    /// URL sama persis sudah ada: entri lama pindah ke
    /// atas, judul diperbarui, status kembali belum dibaca.
    Updated,
    /// Penuh 500 dan semua belum dibaca: ditolak, tidak
    /// ada entri belum-dibaca yang dibuang diam-diam.
    FullUnread,
    /// URL bukan http/https sah tanpa kredensial.
    Rejected,
}

/// Judul daftar bacaan yang aman disimpan/ditampilkan:
/// teks polos terpotong 300 karakter, kontrol diratakan.
/// Masukan dipotong dulu supaya judul halaman raksasa
/// tidak dipindai tanpa batas. Kosong jadi host URL.
fn clean_reading_title(title: &str, url: &str) -> String {
    let head: String = title.chars().take(2000).collect();
    let clean = clean_untrusted_text(&head, MAX_READING_TITLE_CHARS);
    if clean.is_empty() {
        host_of(url).unwrap_or_else(|| url.to_string())
    } else {
        clean
    }
}

/// Muat daftar bacaan toleran per entri: berkas belum ada
/// (profil lama) atau bukan daftar JSON berarti kosong;
/// entri rusak, URL tidak sah/berkredensial, dan duplikat
/// URL persis dilewati satu-satu tanpa menggagalkan
/// sisanya. Judul dibersihkan/dipotong ulang, urutan
/// tersimpan (terbaru dulu) dipertahankan, maks 500.
fn load_reading_list(path: &Path) -> Vec<ReadingEntry> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(entries) =
        serde_json::from_str::<Vec<&serde_json::value::RawValue>>(&text)
    else {
        return Vec::new();
    };
    let mut out: Vec<ReadingEntry> = Vec::new();
    for raw in entries {
        if out.len() >= MAX_READING_ENTRIES {
            break;
        }
        let Ok(mut entry) = serde_json::from_str::<ReadingEntry>(raw.get()) else {
            continue;
        };
        entry.url = canonicalize_stored_url(&entry.url);
        if !reading_list_url_ok(&entry.url)
            || out.iter().any(|e| e.url == entry.url)
        {
            continue;
        }
        entry.title = clean_reading_title(&entry.title, &entry.url);
        out.push(entry);
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HistoryEntry {
    pub title: String,
    pub url: String,
    pub at_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Session {
    pub tabs: Vec<SessionTab>,
    pub active: usize,
    /// Nama grup tab yang dilipat; sesi lama tanpa field ini
    /// muat semua grup terbuka. Dibersihkan saat dipulihkan.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed_groups: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionTab {
    pub title: String,
    pub url: String,
    /// Sesi lama belum punya field ini: anggap tidak ter-pin.
    #[serde(default)]
    pub pinned: bool,
    /// Sesi lama belum punya field ini: anggap tidak bisu.
    /// Hanya tab normal yang masuk sesi, jadi bisu tab privat
    /// dan sekali pakai tidak pernah tersimpan.
    #[serde(default)]
    pub muted: bool,
    /// Nama grup tab; sesi lama tanpa field ini muat sebagai
    /// tidak bergrup. Hanya tab normal bukan beranda yang
    /// menyimpan grup, dibersihkan saat dipulihkan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

/// Keadaan awal profil ini saat aplikasi dibuka: sesi
/// sebelumnya tidak ditutup bersih (crash), sesi dipulihkan
/// dari cadangan, atau berkas sesi rusak dua-duanya. Dipakai
/// buat pemberitahuan sekali per launch; penanda profil lain
/// tidak pernah dibaca di sini.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StartupInfo {
    pub crashed: bool,
    pub from_backup: bool,
    pub corrupt: bool,
}

/// Penanda berjalan per profil: isinya run id + waktu saja,
/// tanpa URL/judul. Ada saat start = sesi sebelumnya tidak
/// ditutup bersih, kecuali isinya tanda clean (hapus penanda
/// saat tutup bersih gagal; start berikutnya tetap bersih
/// dan hapusnya diulang).
const RUNNING_MARKER: &str = "running";
const SESSION_BACKUP: &str = "session.json.bak";
const SESSION_CORRUPT: &str = "session.json.corrupt";
/// Cadangan session.json diputar paling sering sekali per
/// 5 menit, plus saat tutup bersih.
const BACKUP_MIN_INTERVAL_SECS: u64 = 300;

#[derive(Debug, Default)]
pub struct Store {
    pub dir: PathBuf,
    pub settings: Settings,
    pub bookmarks: Vec<Bookmark>,
    pub history: Vec<HistoryEntry>,
    /// Daftar bacaan profil ini, terbaru dulu.
    pub reading_list: Vec<ReadingEntry>,
    pub session: Session,
    pub startup: StartupInfo,
    /// Waktu cadangan sesi terakhir diputar (unix). Di awal
    /// launch dianggap baru saja diputar, jadi cadangan sesi
    /// sebelumnya tidak ditimpa simpan-simpan awal restore
    /// yang isinya masih parsial; tutup bersih tetap memaksa.
    last_backup_unix: u64,
}

/// Isi penanda lama berarti crash? Tidak ada penanda atau
/// tanda clean berarti tutup bersih sebelumnya.
fn marker_means_crash(content: Option<&str>) -> bool {
    match content {
        None => false,
        Some(c) => !c.trim_start().starts_with("clean"),
    }
}

/// Cadangan hanya diputar bila isinya benar-benar berubah
/// dan jeda minimum lewat, atau dipaksa saat tutup bersih.
fn should_rotate_backup(now: u64, last_backup_unix: u64, changed: bool, force: bool) -> bool {
    changed
        && (force
            || last_backup_unix == 0
            || now.saturating_sub(last_backup_unix) >= BACKUP_MIN_INTERVAL_SECS)
}

/// Pemberitahuan awal sekali per launch, pendek buat toast
/// chrome native. None = start bersih tanpa masalah sesi.
pub fn startup_notice(info: StartupInfo, restored_tabs: usize, lang: &str) -> Option<&'static str> {
    let en = lang == "en";
    if info.corrupt {
        Some(if en {
            "Session file damaged"
        } else {
            "Berkas sesi rusak"
        })
    } else if info.from_backup && info.crashed {
        Some(if en {
            "Crash: session from backup"
        } else {
            "Crash: sesi dari cadangan"
        })
    } else if info.from_backup {
        Some(if en {
            "Session restored from backup"
        } else {
            "Sesi dipulihkan dari cadangan"
        })
    } else if info.crashed && restored_tabs > 0 {
        Some(if en {
            "Session restored after a crash"
        } else {
            "Sesi dipulihkan sesudah crash"
        })
    } else if info.crashed {
        Some(if en {
            "Hampa did not close cleanly"
        } else {
            "Hampa tidak ditutup bersih"
        })
    } else {
        None
    }
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Tulis kecil atomik: berkas sementara di folder sama lalu
/// rename, jadi pembaca tidak pernah melihat isi separuh.
fn write_text_atomic(path: &Path, text: &str) -> bool {
    if let Some(parent) = path.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    let tmp = path.with_file_name(format!(
        "{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy()
    ));
    std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, path).is_ok()
}

/// Tulis berkas ekspor pilihan pengguna (masukan Maat):
/// isi ditulis utuh ke berkas sementara di folder yang
/// sama lalu rename menimpa tujuan, jadi gagal di
/// tengah tidak pernah meninggalkan berkas tujuan
/// setengah jadi dan berkas lama yang mau ditimpa
/// tetap utuh. Folder tujuan tidak dibuat diam-diam:
/// path dari dialog simpan memang sudah ada, folder
/// yang hilang berarti gagal jujur. Berkas sementara
/// dibersihkan pada jalur gagal; true hanya sesudah
/// rename berhasil, pemanggil tidak mengklaim beres
/// sebelum itu.
pub fn write_export_file(path: &Path, text: &str) -> bool {
    let Some(file_name) = path.file_name() else {
        return false;
    };
    let tmp = path.with_file_name(format!(
        "{}.hampa-tmp-{}",
        file_name.to_string_lossy(),
        std::process::id()
    ));
    if std::fs::write(&tmp, text).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    true
}

fn read_json<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Tulis JSON atomik; true hanya kalau berkas tujuan
/// benar-benar terganti, supaya pemanggil yang mengklaim
/// "tersimpan" ke pengguna tidak berbohong saat disk gagal.
fn write_json<T: Serialize>(path: &Path, value: &T) -> bool {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match serde_json::to_string_pretty(value) {
        Ok(s) => {
            let tmp = path.with_extension("json.tmp");
            std::fs::write(&tmp, s).is_ok() && std::fs::rename(&tmp, path).is_ok()
        }
        Err(_) => false,
    }
}

/// Muat sesi: utama sah dipakai; utama rusak memakai
/// cadangan sah (from_backup); dua-duanya rusak mulai sesi
/// kosong (corrupt) tanpa mengarang tab. Berkas utama rusak
/// dikarantina maks satu salinan, tidak dihapus diam-diam;
/// slot karantina sudah terisi berarti berkas rusak dibiarkan
/// dan pemanggil memberi tahu sekali. Utama tidak ada sama
/// sekali = profil baru, bukan kerusakan.
fn load_session(dir: &Path) -> (Session, bool, bool) {
    let primary = dir.join("session.json");
    let text = match std::fs::read_to_string(&primary) {
        Ok(t) => t,
        Err(_) if !primary.exists() => return (Session::default(), false, false),
        Err(_) => String::new(),
    };
    if let Ok(session) = serde_json::from_str::<Session>(&text) {
        return (session, false, false);
    }
    let quarantine = dir.join(SESSION_CORRUPT);
    if !quarantine.exists() {
        let _ = std::fs::rename(&primary, &quarantine);
    }
    match std::fs::read_to_string(dir.join(SESSION_BACKUP))
        .ok()
        .and_then(|t| serde_json::from_str::<Session>(&t).ok())
    {
        Some(session) => (session, true, false),
        None => (Session::default(), false, true),
    }
}

/// Bookmark lama dikanonisasi host IDN-nya, lalu ganda
/// menurut kunci dedupe bookmark yang sama seperti impor
/// (URL kanonis penuh, garis miring ekor dibuang) digabung
/// ke posisi paling awal supaya susunan user tidak berubah.
/// Judul kosong di posisi awal diisi judul non-kosong dari
/// gandanya; judul non-kosong tidak pernah ditimpa.
fn canonicalize_loaded_bookmarks(bookmarks: Vec<Bookmark>) -> Vec<Bookmark> {
    let mut out: Vec<Bookmark> = Vec::with_capacity(bookmarks.len());
    for mut bookmark in bookmarks {
        bookmark.url = canonicalize_stored_url(&bookmark.url);
        let key = bookmark_dedupe_key(&bookmark.url);
        if let Some(kept) = out
            .iter_mut()
            .find(|b| bookmark_dedupe_key(&b.url) == key)
        {
            if kept.title.trim().is_empty() && !bookmark.title.trim().is_empty() {
                kept.title = bookmark.title;
            }
            continue;
        }
        out.push(bookmark);
    }
    out
}

/// Riwayat lama dikanonisasi host IDN-nya, lalu kunjungan
/// berurutan ke URL kanonis yang sama digabung persis
/// aturan add_history (judul non-kosong terakhir menang,
/// waktu kunjungan terakhir dipakai). Kunjungan yang
/// terpisah entri lain tetap entri sendiri: itu catatan
/// kunjungan, bukan ganda yang harus dihapus.
fn canonicalize_loaded_history(history: Vec<HistoryEntry>) -> Vec<HistoryEntry> {
    let mut out: Vec<HistoryEntry> = Vec::with_capacity(history.len());
    for mut entry in history {
        entry.url = canonicalize_stored_url(&entry.url);
        if let Some(last) = out.last_mut().filter(|h| h.url == entry.url) {
            if !entry.title.trim().is_empty() {
                last.title = entry.title;
            }
            last.at_unix = last.at_unix.max(entry.at_unix);
            continue;
        }
        out.push(entry);
    }
    out
}

impl Store {
    pub fn load(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        // Urutan start: baca penanda lama, tulis penanda run
        // baru, baru muat sesi. Penanda gagal ditulis berarti
        // lanjut tanpa deteksi crash, browsing tidak diblokir
        // dan tidak ada retry berputar.
        let marker = dir.join(RUNNING_MARKER);
        let old_marker = if marker.exists() {
            Some(std::fs::read_to_string(&marker).unwrap_or_default())
        } else {
            None
        };
        let crashed = marker_means_crash(old_marker.as_deref());
        if old_marker
            .as_deref()
            .is_some_and(|c| c.trim_start().starts_with("clean"))
        {
            // Hapus penanda clean yang tertinggal diulang;
            // penanda run baru di bawah menimpanya juga bila
            // hapus ini gagal lagi.
            let _ = std::fs::remove_file(&marker);
        }
        let now = now_unix();
        let _ = write_text_atomic(
            &marker,
            &format!("run {}-{}\n{}\n", std::process::id(), now, now),
        );
        let (mut session, from_backup, corrupt) = load_session(&dir);
        // Data lama yang masih menyimpan host IDN unicode
        // mentah dikanonisasi jadi xn-- saat dimuat, dan
        // ganda unicode lawan xn-- untuk URL kanonis yang
        // sama digabung satu (bookmark: posisi paling awal
        // dipertahankan; riwayat: hanya kunjungan berurutan
        // yang digabung, kunjungan terpisah tetap catatan
        // kunjungan sendiri). Host tidak sah dibiarkan utuh.
        // Migrasi ini idempoten dan tanpa fetch; berkas di
        // disk ikut bentuk kanonis pada simpan berikutnya.
        for tab in &mut session.tabs {
            tab.url = canonicalize_stored_url(&tab.url);
        }
        let last_backup_unix = now;
        // parse_settings toleran per entri site_zoom rusak
        // (termasuk token NaN/Infinity), bukan default se-file.
        let settings = std::fs::read_to_string(dir.join("settings.json"))
            .map(|t| parse_settings(&t))
            .unwrap_or_default();
        Self {
            settings,
            bookmarks: canonicalize_loaded_bookmarks(read_json(
                &dir.join("bookmarks.json"),
            )),
            history: canonicalize_loaded_history(read_json(
                &dir.join("history.json"),
            )),
            reading_list: load_reading_list(&dir.join("reading-list.json")),
            session,
            startup: StartupInfo {
                crashed,
                from_backup,
                corrupt,
            },
            last_backup_unix,
            dir,
        }
    }

    pub fn save_settings(&self) {
        write_json(&self.dir.join("settings.json"), &self.settings);
    }
    pub fn save_bookmarks(&self) -> bool {
        write_json(&self.dir.join("bookmarks.json"), &self.bookmarks)
    }
    pub fn save_history(&self) -> bool {
        write_json(&self.dir.join("history.json"), &self.history)
    }
    pub fn save_reading_list(&self) -> bool {
        write_json(&self.dir.join("reading-list.json"), &self.reading_list)
    }
    pub fn save_session(&mut self) {
        self.save_session_at(now_unix(), false);
    }

    /// Tutup bersih: simpan sesi (cadangan diputar paksa bila
    /// berubah), lalu tandai penanda clean dan hapus. Hapus
    /// gagal tapi tanda clean ada berarti start berikutnya
    /// bersih dan hapusnya diulang, bukan crash palsu.
    pub fn save_session_clean(&mut self) {
        self.save_session_at(now_unix(), true);
        self.mark_clean_shutdown();
    }

    /// Tandai tutup bersih tanpa menyimpan sesi; buat jalur
    /// gagal start sebelum sesi dimuat tampil.
    pub fn mark_clean_shutdown(&self) {
        if self.dir.as_os_str().is_empty() {
            return;
        }
        let marker = self.dir.join(RUNNING_MARKER);
        if !write_text_atomic(&marker, "clean\n") {
            let _ = std::fs::remove_file(&marker);
            return;
        }
        let _ = std::fs::remove_file(&marker);
    }

    fn save_session_at(&mut self, now: u64, force_backup: bool) {
        if self.dir.as_os_str().is_empty() {
            return;
        }
        let Ok(text) = serde_json::to_string_pretty(&self.session) else {
            return;
        };
        // Utama ditulis atomik dulu; cadangan hanya diputar
        // dari isi utama sah yang baru tertulis itu, bila
        // isinya berubah dari cadangan sekarang dan jeda
        // 5 menit lewat (atau tutup bersih). Bukan tiap
        // save_session, jadi disk dan RAM tetap hemat dan
        // tidak ada proses/renderer baru.
        if !write_text_atomic(&self.dir.join("session.json"), &text) {
            return;
        }
        let backup = self.dir.join(SESSION_BACKUP);
        let changed = std::fs::read_to_string(&backup).ok().as_deref() != Some(text.as_str());
        if should_rotate_backup(now, self.last_backup_unix, changed, force_backup)
            && write_text_atomic(&backup, &text)
        {
            self.last_backup_unix = now;
        }
    }

    pub fn add_history(&mut self, title: &str, url: &str, at_unix: u64) {
        if url.starts_with("hampa:") || url.starts_with("about:") || url.starts_with("data:") {
            return;
        }
        // Host IDN selalu tersimpan kanonis xn--, apa pun
        // bentuk yang dilaporkan pemanggil.
        let url = canonicalize_stored_url(url);
        let url = url.as_str();
        if self.history.last().map(|h| h.url.as_str()) == Some(url) {
            if let Some(last) = self.history.last_mut() {
                if !title.is_empty() {
                    last.title = title.to_string();
                }
                last.at_unix = at_unix;
            }
            return;
        }
        self.history.push(HistoryEntry {
            title: if title.is_empty() { url.into() } else { title.into() },
            url: url.into(),
            at_unix,
        });
        if self.history.len() > 500 {
            let drop = self.history.len() - 500;
            self.history.drain(..drop);
        }
    }

    /// Toggle bookmark, true bila sekarang ter-bookmark.
    pub fn toggle_bookmark(&mut self, title: &str, url: &str) -> bool {
        let url = canonicalize_stored_url(url);
        let url = url.as_str();
        if let Some(pos) = self.bookmarks.iter().position(|b| b.url == url) {
            self.bookmarks.remove(pos);
            false
        } else {
            self.bookmarks.push(Bookmark {
                title: if title.is_empty() { url.into() } else { title.into() },
                url: url.into(),
            });
            true
        }
    }

    /// Bookmark semua tab normal sekaligus (urutan tab kiri ke
    /// kanan, masukan Athena): URL yang sudah ada dilewati dengan
    /// kunci dedupe yang sama seperti impor (huruf kecil, garis
    /// miring ekor dibuang), judul kosong jadi URL, batas total
    /// 1.000 bookmark sama seperti batas impor. Mengembalikan
    /// (ditambah, dilewati) supaya hasilnya dilaporkan jujur.
    /// Pemanggil menyaring tab privat/sekali pakai/beranda;
    /// tab tidur cukup URL+judulnya, tidak dibangunkan.
    pub fn bookmark_tabs(&mut self, tabs: &[(String, String)]) -> (usize, usize) {
        let (mut added, mut skipped) = (0, 0);
        for (title, url) in tabs {
            if self.bookmarks.len() >= 1000
                || !(url.starts_with("https://") || url.starts_with("http://"))
                || self.bookmarks.iter().any(|b| bookmark_dedupe_key(&b.url) == bookmark_dedupe_key(url))
            {
                skipped += 1;
                continue;
            }
            self.bookmarks.push(Bookmark {
                // Judul kosong pakai host+path (masukan Hoenir),
                // bukan URL penuh berskema.
                title: if title.is_empty() {
                    url.trim_start_matches("https://")
                        .trim_start_matches("http://")
                        .to_string()
                } else {
                    title.clone()
                },
                url: url.clone(),
            });
            added += 1;
        }
        if added > 0 && !self.dir.as_os_str().is_empty() {
            self.save_bookmarks();
        }
        (added, skipped)
    }

    /// Impor bookmark dari file ekspor HTML browser lain.
    /// Yang sudah ada (URL sama, beda garis miring ekor pun)
    /// dilewati. Mengembalikan jumlah yang benar-benar masuk.
    pub fn import_bookmarks(&mut self, html: &str) -> usize {
        let mut added = 0;
        for (title, url) in parse_bookmark_import(html) {
            // Impor host IDN unicode disimpan kanonis xn--,
            // jadi tidak menggandakan bookmark yang sama.
            let url = canonicalize_stored_url(&url);
            if self.bookmarks.iter().any(|b| bookmark_dedupe_key(&b.url) == bookmark_dedupe_key(&url)) {
                continue;
            }
            self.bookmarks.push(Bookmark { title, url });
            added += 1;
        }
        if added > 0 {
            self.save_bookmarks();
        }
        added
    }

    /// Edit judul+alamat bookmark di `index` profil aktif
    /// ini saja: posisi/urutan tidak berubah, profil lain
    /// tidak disentuh (store ini memang satu profil).
    /// Validasi penuh di logic::validate_bookmark_edit;
    /// penolakan apa pun berarti tidak ada yang berubah
    /// dan tidak ada yang ditulis. Sukses hanya diklaim
    /// sesudah berkas tertulis: gagal menulis memulihkan
    /// isi lama di memori dan mengembalikan SaveFailed.
    /// Ekspor dan saran alamat membaca daftar yang sama,
    /// jadi nilai baru langsung terpakai tanpa restart.
    pub fn edit_bookmark(
        &mut self,
        index: usize,
        title: &str,
        url: &str,
    ) -> Result<(), BookmarkEditError> {
        let existing: Vec<(&str, &str)> = self
            .bookmarks
            .iter()
            .map(|b| (b.title.as_str(), b.url.as_str()))
            .collect();
        let (title, url) = validate_bookmark_edit(&existing, index, title, url)?;
        let old = self.bookmarks[index].clone();
        self.bookmarks[index] = Bookmark { title, url };
        if !self.dir.as_os_str().is_empty() && !self.save_bookmarks() {
            self.bookmarks[index] = old;
            return Err(BookmarkEditError::SaveFailed);
        }
        Ok(())
    }

    /// Hapus tepat satu bookmark profil aktif ini:
    /// indeks render dipakai hanya bila judul dan
    /// alamatnya masih persis bookmark yang terlihat;
    /// daftar bergeser dicari pasangan persisnya dan
    /// hanya diterima bila tunggal, jadi duplikat
    /// alamat sama judul beda hanya kehilangan yang
    /// dipilih dan target yang sudah hilang/berubah
    /// berarti false tanpa mengubah apa pun. Sukses
    /// hanya diklaim sesudah berkas bookmark profil ini
    /// tertulis: gagal menulis memulihkan bookmark di
    /// memori dan mengembalikan false. Riwayat, cookie,
    /// cache, dan profil lain tidak disentuh (store ini
    /// memang satu profil); ekspor dan saran alamat
    /// membaca daftar yang sama, jadi bookmark terhapus
    /// langsung hilang dari keduanya, saran riwayat
    /// alamat yang sama boleh tetap.
    pub fn remove_bookmark(&mut self, index: usize, title: &str, url: &str) -> bool {
        let refs: Vec<(&str, &str)> = self
            .bookmarks
            .iter()
            .map(|b| (b.title.as_str(), b.url.as_str()))
            .collect();
        let Some(pos) = resolve_bookmark_index(&refs, index, title, url) else {
            return false;
        };
        let removed = self.bookmarks.remove(pos);
        if !self.dir.as_os_str().is_empty() && !self.save_bookmarks() {
            self.bookmarks.insert(pos, removed);
            return false;
        }
        true
    }

    /// Ekspor semua bookmark ke HTML Netscape siap impor browser lain.
    pub fn export_bookmarks(&self) -> String {
        let pairs: Vec<(String, String)> = self
            .bookmarks
            .iter()
            .map(|b| (b.title.clone(), b.url.clone()))
            .collect();
        let add_date = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        export_bookmarks_html(&pairs, add_date)
    }

    /// Snapshot ekspor riwayat profil aktif ini saja ke
    /// HTML Netscape siap impor browser lain, beserta
    /// jumlah entrinya buat label hasil yang jujur.
    /// Dibaca dari riwayat tersimpan yang sudah ada di
    /// memori: nol renderer/proses/fetch baru (masukan
    /// Hel). Tab privat/sekali pakai tidak pernah masuk
    /// riwayat tersimpan dan profil lain punya store
    /// sendiri, jadi keduanya tidak ikut diam-diam
    /// (masukan Baldur). Saringan panel yang sedang
    /// aktif tidak mengubah ekspor: yang diekspor
    /// seluruh riwayat profil ini, urutan tersimpan
    /// lama ke baru, tiap kejadian dipertahankan.
    pub fn export_history(&self) -> (String, usize) {
        let refs: Vec<(&str, &str, u64)> = self
            .history
            .iter()
            .map(|x| (x.title.as_str(), x.url.as_str(), x.at_unix))
            .collect();
        (export_history_html(&refs), refs.len())
    }

    /// Hapus tepat satu entri riwayat profil aktif ini:
    /// indeks render dipakai hanya bila judul, alamat,
    /// dan waktunya masih persis entri yang terlihat;
    /// daftar bergeser dicari tigaan persisnya, duplikat
    /// persis hanya satu yang hilang, dan target yang
    /// sudah hilang berarti false tanpa mengubah apa
    /// pun. Sukses hanya diklaim sesudah berkas riwayat
    /// profil ini tertulis: gagal menulis memulihkan
    /// entri di memori dan mengembalikan false. Cookie,
    /// cache, bookmark, dan profil lain tidak disentuh
    /// (store ini memang satu profil); saran alamat
    /// membaca daftar yang sama, jadi entri terhapus
    /// langsung hilang dari saran riwayat.
    pub fn remove_history_entry(
        &mut self,
        index: usize,
        title: &str,
        url: &str,
        at_unix: u64,
    ) -> bool {
        let refs: Vec<(&str, &str, u64)> = self
            .history
            .iter()
            .map(|x| (x.title.as_str(), x.url.as_str(), x.at_unix))
            .collect();
        let Some(pos) = resolve_history_index(&refs, index, title, url, at_unix) else {
            return false;
        };
        let removed = self.history.remove(pos);
        if !self.dir.as_os_str().is_empty() && !self.save_history() {
            self.history.insert(pos, removed);
            return false;
        }
        true
    }

    /// Hapus semua riwayat profil ini dan simpan. Bookmark,
    /// pengaturan, dan sesi tab tidak disentuh. Mengembalikan
    /// jumlah entri yang terhapus.
    pub fn clear_history(&mut self) -> usize {
        let n = self.history.len();
        self.history.clear();
        self.save_history();
        n
    }

    /// Penanda hapus data situs (cookie/cache) yang menunggu
    /// WebView2 hidup: beranda native tidak pernah membuat
    /// WebView2, jadi hapus dari pengaturan saat belum ada tab
    /// situs tidak bisa langsung menyentuh data di disk. Penanda
    /// disimpan per profil dan dijalankan sebelum tab situs
    /// pertama dimuat, bukan diklaim sudah terhapus.
    pub fn mark_clear_site_data_pending(&self) {
        let _ = std::fs::create_dir_all(&self.dir);
        let _ = std::fs::write(self.dir.join("clear-site-data-pending"), "1");
    }
    pub fn clear_site_data_pending(&self) -> bool {
        self.dir.join("clear-site-data-pending").exists()
    }
    pub fn take_clear_site_data_pending(&self) -> bool {
        let f = self.dir.join("clear-site-data-pending");
        if f.exists() {
            let _ = std::fs::remove_file(&f);
            true
        } else {
            false
        }
    }

    /// Tambah halaman ke daftar bacaan profil ini (terbaru
    /// di atas). Hanya http/https sah tanpa kredensial;
    /// pemanggil menyaring tab privat/sekali pakai/beranda
    /// sebelum sampai sini. URL sama persis tidak dobel:
    /// entri lama pindah ke atas, judul diperbarui, status
    /// kembali belum dibaca, waktu tambah diperbarui.
    /// Penuh 500: entri sudah-dibaca tertua dibuang;
    /// semua belum dibaca berarti ditolak jujur.
    pub fn add_reading(&mut self, title: &str, url: &str, at_unix: u64) -> AddReading {
        if !reading_list_url_ok(url) {
            return AddReading::Rejected;
        }
        let entry = ReadingEntry {
            title: clean_reading_title(title, url),
            url: url.to_string(),
            added_unix: at_unix,
            read: false,
        };
        let result = if let Some(pos) = self.reading_list.iter().position(|e| e.url == url) {
            self.reading_list.remove(pos);
            self.reading_list.insert(0, entry);
            AddReading::Updated
        } else if self.reading_list.len() >= MAX_READING_ENTRIES {
            // Terbaru dulu, jadi sudah-dibaca tertua adalah
            // yang paling belakang di antara yang sudah dibaca.
            match self.reading_list.iter().rposition(|e| e.read) {
                Some(oldest_read) => {
                    self.reading_list.remove(oldest_read);
                    self.reading_list.insert(0, entry);
                    AddReading::Added
                }
                None => return AddReading::FullUnread,
            }
        } else {
            self.reading_list.insert(0, entry);
            AddReading::Added
        };
        if !self.dir.as_os_str().is_empty() {
            self.save_reading_list();
        }
        result
    }

    /// Tandai entri sudah/belum dibaca, manual dari panel
    /// saja: membuka entri tidak pernah mengubah status.
    /// Kunci URL persis; false bila entri sudah tidak ada.
    pub fn set_reading_read(&mut self, url: &str, read: bool) -> bool {
        let Some(entry) = self.reading_list.iter_mut().find(|e| e.url == url) else {
            return false;
        };
        entry.read = read;
        if !self.dir.as_os_str().is_empty() {
            self.save_reading_list();
        }
        true
    }

    /// Tandai tepat satu entri daftar bacaan yang
    /// terlihat di panel (hasil saringan termasuk):
    /// indeks render dipakai hanya bila judul, alamat,
    /// waktu tambah, dan statusnya masih persis entri
    /// itu; daftar bergeser dicari empatan persisnya
    /// dan hanya diterima bila tunggal, pola hapus
    /// bookmark. Target yang sudah hilang/berubah
    /// berarti false tanpa mengubah apa pun. Sukses
    /// hanya diklaim sesudah berkas daftar bacaan
    /// profil ini tertulis: gagal menulis memulihkan
    /// status di memori dan mengembalikan false.
    pub fn set_reading_read_exact(
        &mut self,
        index: usize,
        title: &str,
        url: &str,
        added_unix: u64,
        read: bool,
        new_read: bool,
    ) -> bool {
        let refs: Vec<(&str, &str, u64, bool)> = self
            .reading_list
            .iter()
            .map(|e| (e.title.as_str(), e.url.as_str(), e.added_unix, e.read))
            .collect();
        let Some(pos) =
            resolve_reading_index(&refs, index, title, url, added_unix, read)
        else {
            return false;
        };
        self.reading_list[pos].read = new_read;
        if !self.dir.as_os_str().is_empty() && !self.save_reading_list() {
            self.reading_list[pos].read = read;
            return false;
        }
        true
    }

    /// Hapus tepat satu entri daftar bacaan yang
    /// terlihat di panel (hasil saringan termasuk),
    /// identitas persis yang sama dengan
    /// set_reading_read_exact: daftar bergeser tidak
    /// menghapus entri lain, target hilang/berubah
    /// berarti false tanpa mengubah apa pun, dan gagal
    /// menulis memulihkan entri di memori.
    pub fn remove_reading_exact(
        &mut self,
        index: usize,
        title: &str,
        url: &str,
        added_unix: u64,
        read: bool,
    ) -> bool {
        let refs: Vec<(&str, &str, u64, bool)> = self
            .reading_list
            .iter()
            .map(|e| (e.title.as_str(), e.url.as_str(), e.added_unix, e.read))
            .collect();
        let Some(pos) =
            resolve_reading_index(&refs, index, title, url, added_unix, read)
        else {
            return false;
        };
        let removed = self.reading_list.remove(pos);
        if !self.dir.as_os_str().is_empty() && !self.save_reading_list() {
            self.reading_list.insert(pos, removed);
            return false;
        }
        true
    }

    /// Hapus satu entri daftar bacaan (kunci URL persis).
    pub fn remove_reading(&mut self, url: &str) -> bool {
        let Some(pos) = self.reading_list.iter().position(|e| e.url == url) else {
            return false;
        };
        self.reading_list.remove(pos);
        if !self.dir.as_os_str().is_empty() {
            self.save_reading_list();
        }
        true
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        let url = canonicalize_stored_url(url);
        self.bookmarks.iter().any(|b| b.url == url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_dedupe_dan_home_dilewati() {
        let mut s = Store::default();
        s.add_history("A", "https://a.com", 1);
        s.add_history("A2", "https://a.com", 2);
        s.add_history("Home", "hampa://beranda", 3);
        s.add_history("Home", "data:text/html;base64,AAAA", 4);
        assert_eq!(s.history.len(), 1);
        assert_eq!(s.history[0].title, "A2");
    }

    #[test]
    fn data_lama_idn_unicode_xn_dedupe_saat_dimuat() {
        let dir =
            std::env::temp_dir().join(format!("hampa-idn-lama-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Bookmark ganda unicode lawan xn-- URL kanonis
        // sama: satu entri, posisi awal, judul terisi dari
        // gandanya. Path beda tetap entri beda, xn-- rusak
        // dibiarkan utuh dan tidak ikut tergabung.
        std::fs::write(
            dir.join("bookmarks.json"),
            r#"[
              {"title":"","url":"https://münchen.de/"},
              {"title":"Kota","url":"https://xn--mnchen-3ya.de/"},
              {"title":"Artikel","url":"https://münchen.de/artikel"},
              {"title":"Rusak","url":"https://xn--a.de/"}
            ]"#,
        )
        .unwrap();
        // Riwayat berurutan unicode lalu xn-- digabung;
        // kunjungan terpisah sesudah entri lain tetap ada.
        std::fs::write(
            dir.join("history.json"),
            r#"[
              {"title":"Satu","url":"https://münchen.de/","at_unix":10},
              {"title":"Dua","url":"https://xn--mnchen-3ya.de/","at_unix":20},
              {"title":"Lain","url":"https://lain.example/","at_unix":30},
              {"title":"Tiga","url":"https://münchen.de/","at_unix":40}
            ]"#,
        )
        .unwrap();
        let s = Store::load(dir.clone());
        assert_eq!(s.bookmarks.len(), 3);
        assert_eq!(s.bookmarks[0].title, "Kota");
        assert_eq!(s.bookmarks[0].url, "https://xn--mnchen-3ya.de/");
        assert_eq!(s.bookmarks[1].url, "https://xn--mnchen-3ya.de/artikel");
        assert_eq!(s.bookmarks[2].url, "https://xn--a.de/");
        assert_eq!(s.history.len(), 3);
        assert_eq!(s.history[0].title, "Dua");
        assert_eq!(s.history[0].url, "https://xn--mnchen-3ya.de/");
        assert_eq!(s.history[0].at_unix, 20);
        assert_eq!(s.history[2].url, "https://xn--mnchen-3ya.de/");
        assert_eq!(s.history[2].at_unix, 40);
        // Idempoten: simpan lalu muat lagi tidak berubah.
        s.save_bookmarks();
        s.save_history();
        let lagi = Store::load(dir.clone());
        assert_eq!(lagi.bookmarks, s.bookmarks);
        assert_eq!(lagi.history, s.history);
        // Jalur simpan baru juga kanonis: toggle/is_bookmarked
        // dan add_history menerima bentuk unicode.
        let mut t = Store::default();
        assert!(t.toggle_bookmark("Kota", "https://münchen.de/"));
        assert_eq!(t.bookmarks[0].url, "https://xn--mnchen-3ya.de/");
        assert!(t.is_bookmarked("https://xn--mnchen-3ya.de/"));
        assert!(t.is_bookmarked("https://münchen.de/"));
        t.add_history("Kota", "https://münchen.de/", 1);
        assert_eq!(t.history[0].url, "https://xn--mnchen-3ya.de/");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ekspor_riwayat_hanya_profil_ini_dan_tulis_atomik() {
        let base =
            std::env::temp_dir().join(format!("hampa-ekspor-riwayat-{}", std::process::id()));
        let dir_a = base.join("a");
        let dir_b = base.join("b");
        let mut a = Store { dir: dir_a.clone(), ..Default::default() };
        let mut b = Store { dir: dir_b.clone(), ..Default::default() };
        // Alamat sama dikunjungi lagi sesudah alamat
        // lain: dua kejadian, dua-duanya diekspor.
        a.add_history("Kopi Pagi", "https://kopi.example/", 100);
        a.add_history("Teh Melati", "https://teh.example/", 200);
        a.add_history("Kopi Pagi", "https://kopi.example/", 300);
        b.add_history("Profil Lain", "https://lain.example/", 400);
        a.save_history();
        b.save_history();

        let (html, count) = a.export_history();
        assert_eq!(count, 3);
        assert_eq!(html.matches("https://kopi.example/").count(), 2);
        assert!(html.contains("ADD_DATE=\"100\""));
        assert!(html.contains("ADD_DATE=\"300\""));
        // Profil lain tidak ikut diam-diam, urutan
        // tersimpan lama ke baru dipertahankan.
        assert!(!html.contains("lain.example"));
        assert!(html.find("ADD_DATE=\"100\"").unwrap() < html.find("ADD_DATE=\"200\"").unwrap());
        assert!(html.find("ADD_DATE=\"200\"").unwrap() < html.find("ADD_DATE=\"300\"").unwrap());
        // Snapshot sesudah restart sama: ekspor membaca
        // riwayat tersimpan yang sudah ada.
        let (html_muat, count_muat) = Store::load(dir_a.clone()).export_history();
        assert_eq!(count_muat, 3);
        assert_eq!(html_muat, html);
        // Riwayat kosong: hitungan nol, berkas tetap sah.
        let (html_kosong, count_kosong) = Store::default().export_history();
        assert_eq!(count_kosong, 0);
        assert!(!html_kosong.contains("<DT>"));

        // Tulis ekspor: menimpa berkas lama utuh, tidak
        // meninggalkan berkas sementara.
        std::fs::create_dir_all(&base).unwrap();
        let tujuan = base.join("hampa-riwayat-20261228-150135.html");
        std::fs::write(&tujuan, "isi lama").unwrap();
        assert!(write_export_file(&tujuan, &html));
        assert_eq!(std::fs::read_to_string(&tujuan).unwrap(), html);
        let sisa: Vec<_> = std::fs::read_dir(&base)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains("hampa-tmp"))
            .collect();
        assert!(sisa.is_empty(), "sisa sementara: {sisa:?}");
        // Folder tujuan tidak ada: gagal jujur, tidak
        // ada folder/berkas yang dibuat diam-diam.
        let gagal = base.join("tidak-ada").join("x.html");
        assert!(!write_export_file(&gagal, &html));
        assert!(!base.join("tidak-ada").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn hapus_riwayat_tidak_menyentuh_bookmark() {
        let dir = std::env::temp_dir().join(format!("hampa-clear-{}", std::process::id()));
        let mut s = Store { dir: dir.clone(), ..Default::default() };
        s.add_history("A", "https://a.com", 1);
        s.add_history("B", "https://b.com", 2);
        s.toggle_bookmark("A", "https://a.com");
        assert_eq!(s.clear_history(), 2);
        assert!(s.history.is_empty());
        assert_eq!(s.bookmarks.len(), 1);
        // file riwayat di disk ikut kosong, bukan cuma di memori
        let muat = Store::load(dir.clone());
        assert!(muat.history.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hapus_satu_riwayat_persis_duplikat_dan_berkas() {
        let base = std::env::temp_dir().join(format!("hampa-del-one-{}", std::process::id()));
        let dir_a = base.join("a");
        let dir_b = base.join("b");
        let mut a = Store { dir: dir_a.clone(), ..Default::default() };
        let mut b = Store { dir: dir_b.clone(), ..Default::default() };
        // Duplikat tigaan persis (judul, alamat, waktu)
        // plus entri lain dan bookmark alamat sama.
        for _ in 0..2 {
            a.history.push(HistoryEntry {
                title: "Sama".into(),
                url: "https://sama.example/".into(),
                at_unix: 50,
            });
        }
        a.history.push(HistoryEntry {
            title: "Lain".into(),
            url: "https://lain.example/".into(),
            at_unix: 60,
        });
        a.toggle_bookmark("Sama", "https://sama.example/");
        a.save_history();
        a.save_bookmarks();
        b.add_history("Sama", "https://sama.example/", 50);
        b.save_history();

        // Hapus duplikat kedua: hanya satu yang hilang,
        // entri lain dan bookmark utuh, berkas profil
        // ini ikut berubah, profil lain tidak disentuh.
        assert!(a.remove_history_entry(1, "Sama", "https://sama.example/", 50));
        assert_eq!(a.history.len(), 2);
        assert_eq!(a.history[0].title, "Sama");
        assert_eq!(a.history[1].title, "Lain");
        assert_eq!(a.bookmarks.len(), 1);
        let muat_a = Store::load(dir_a.clone());
        assert_eq!(muat_a.history.len(), 2);
        assert_eq!(muat_a.bookmarks.len(), 1);
        let muat_b = Store::load(dir_b.clone());
        assert_eq!(muat_b.history.len(), 1);

        // Indeks bergeser: tigaan persis tetap yang
        // dihapus, bukan entri di indeks lama.
        assert!(a.remove_history_entry(9, "Lain", "https://lain.example/", 60));
        assert_eq!(a.history.len(), 1);
        assert_eq!(a.history[0].title, "Sama");

        // Pasangan tidak cocok (waktu beda, judul beda,
        // alamat beda) dan target hilang: false, tidak
        // ada yang berubah di memori maupun berkas.
        assert!(!a.remove_history_entry(0, "Sama", "https://sama.example/", 999));
        assert!(!a.remove_history_entry(0, "Beda", "https://sama.example/", 50));
        assert!(!a.remove_history_entry(0, "Sama", "https://beda.example/", 50));
        assert!(!a.remove_history_entry(0, "Hilang", "https://hilang.example/", 1));
        assert_eq!(a.history.len(), 1);
        let muat_a = Store::load(dir_a.clone());
        assert_eq!(muat_a.history.len(), 1);
        assert_eq!(muat_a.history[0].title, "Sama");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn hapus_satu_bookmark_duplikat_saring_urut_dan_berkas() {
        use crate::logic::{filter_bookmarks, sort_bookmark_indices, BookmarkSort};
        let base =
            std::env::temp_dir().join(format!("hampa-del-bookmark-{}", std::process::id()));
        let dir_a = base.join("a");
        let dir_b = base.join("b");
        let mut a = Store { dir: dir_a.clone(), ..Default::default() };
        let mut b = Store { dir: dir_b.clone(), ..Default::default() };
        // Duplikat alamat sama judul beda plus bookmark
        // lain dan riwayat alamat yang sama.
        for (title, url) in [
            ("Kopi Pagi", "https://sama.example/"),
            ("Kopi Senja", "https://sama.example/"),
            ("Teh Melati", "https://teh.example/"),
        ] {
            a.bookmarks.push(Bookmark { title: title.into(), url: url.into() });
        }
        a.add_history("Kopi Senja", "https://sama.example/", 50);
        a.save_bookmarks();
        a.save_history();
        b.bookmarks.push(Bookmark {
            title: "Kopi Senja".into(),
            url: "https://sama.example/".into(),
        });
        b.save_bookmarks();

        // Lewat saringan + urutan nama Z-A hasil pertama
        // adalah Kopi Senja (indeks asli 1): hapus lewat
        // posisi tampil itu hanya menghilangkan dia,
        // Kopi Pagi alamat sama dan riwayat utuh.
        let refs: Vec<(&str, &str)> =
            a.bookmarks.iter().map(|x| (x.title.as_str(), x.url.as_str())).collect();
        let tampil = sort_bookmark_indices(
            &refs,
            filter_bookmarks(&refs, "kopi"),
            BookmarkSort::NameDesc,
        );
        assert_eq!(tampil, vec![1, 0]);
        let (title, url) = refs[tampil[0]];
        let (title, url) = (title.to_string(), url.to_string());
        assert!(a.remove_bookmark(tampil[0], &title, &url));
        assert_eq!(a.bookmarks.len(), 2);
        assert_eq!(a.bookmarks[0].title, "Kopi Pagi");
        assert_eq!(a.history.len(), 1);
        // Restart: yang terhapus tidak kembali, profil
        // lain utuh, ekspor bersih dari judul terhapus.
        let muat_a = Store::load(dir_a.clone());
        assert_eq!(muat_a.bookmarks.len(), 2);
        assert!(muat_a.bookmarks.iter().all(|x| x.title != "Kopi Senja"));
        assert_eq!(muat_a.history.len(), 1);
        assert!(!muat_a.export_bookmarks().contains("Kopi Senja"));
        assert!(muat_a.export_bookmarks().contains("Kopi Pagi"));
        let muat_b = Store::load(dir_b.clone());
        assert_eq!(muat_b.bookmarks.len(), 1);
        assert_eq!(muat_b.bookmarks[0].title, "Kopi Senja");

        // Indeks bergeser: pasangan persis tunggal tetap
        // yang dihapus, bukan bookmark di indeks lama.
        assert!(a.remove_bookmark(9, "Teh Melati", "https://teh.example/"));
        assert_eq!(a.bookmarks.len(), 1);

        // Entri berubah/hilang (judul beda, alamat beda,
        // sudah terhapus): false, memori dan berkas utuh.
        assert!(!a.remove_bookmark(0, "Judul Berubah", "https://sama.example/"));
        assert!(!a.remove_bookmark(0, "Kopi Pagi", "https://beda.example/"));
        assert!(!a.remove_bookmark(0, "Kopi Senja", "https://sama.example/"));
        assert_eq!(a.bookmarks.len(), 1);
        let muat_a = Store::load(dir_a.clone());
        assert_eq!(muat_a.bookmarks.len(), 1);
        assert_eq!(muat_a.bookmarks[0].title, "Kopi Pagi");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn penanda_hapus_data_situs_per_profil() {
        let dir = std::env::temp_dir().join(format!("hampa-pending-{}", std::process::id()));
        let s = Store { dir: dir.clone(), ..Default::default() };
        assert!(!s.clear_site_data_pending());
        s.mark_clear_site_data_pending();
        // penanda bertahan sesudah aplikasi ditutup dan dibuka lagi
        let muat = Store::load(dir.clone());
        assert!(muat.clear_site_data_pending());
        assert!(muat.take_clear_site_data_pending());
        assert!(!muat.clear_site_data_pending());
        assert!(!muat.take_clear_site_data_pending());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn izin_situs_per_profil_tidak_bocor() {
        use crate::logic::SitePermissionKind as K;
        let base = std::env::temp_dir().join(format!("hampa-perm-{}", std::process::id()));
        let dir_a = base.join("a");
        let dir_b = base.join("b");
        let mut a = Store { dir: dir_a.clone(), ..Default::default() };
        assert!(a
            .settings
            .set_site_permission("https://a.com", K::Camera, true));
        a.save_settings();
        // Profil lain (folder lain) tidak melihat
        // keputusan profil ini.
        let b = Store::load(dir_b);
        assert_eq!(b.settings.site_permission_peek("https://a.com", K::Camera), None);
        // Profil sama sesudah dibuka lagi tetap ingat,
        // cabut ikut tersimpan.
        let mut a2 = Store::load(dir_a.clone());
        assert_eq!(
            a2.settings.site_permission_peek("https://a.com", K::Camera),
            Some(true)
        );
        assert!(a2.settings.revoke_site_permission("https://a.com", K::Camera));
        a2.save_settings();
        let a3 = Store::load(dir_a);
        assert_eq!(a3.settings.site_permission_peek("https://a.com", K::Camera), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn sesi_lama_tanpa_field_pin_tetap_dimuat() {
        // session.json versi sebelum tab pin: tanpa "pinned"
        let lama: Session = serde_json::from_str(
            r#"{"tabs":[{"title":"A","url":"https://a.com"},{"title":"B","url":"https://b.com"}],"active":1}"#,
        )
        .unwrap();
        assert_eq!(lama.tabs.len(), 2);
        assert!(!lama.tabs[0].pinned);
        assert!(!lama.tabs[1].pinned);
        assert_eq!(lama.active, 1);
        assert!(lama.collapsed_groups.is_empty());
        // sesi baru: pinned tersimpan dan terbaca balik
        let baru = Session {
            tabs: vec![
                SessionTab { title: "A".into(), url: "https://a.com".into(), pinned: true, muted: true, group: None },
                SessionTab { title: "B".into(), url: "https://b.com".into(), pinned: false, muted: false, group: Some("Grup 1".into()) },
            ],
            active: 0,
            collapsed_groups: vec!["Grup 1".into()],
        };
        let json = serde_json::to_string(&baru).unwrap();
        assert!(json.contains(r#""pinned":true"#));
        assert_eq!(serde_json::from_str::<Session>(&json).unwrap(), baru);
    }

    #[test]
    fn bookmark_toggle() {
        let mut s = Store::default();
        assert!(s.toggle_bookmark("A", "https://a.com"));
        assert!(s.is_bookmarked("https://a.com"));
        assert!(!s.toggle_bookmark("A", "https://a.com"));
        assert!(!s.is_bookmarked("https://a.com"));
    }

    #[test]
    fn bookmark_semua_tab_dedupe_urutan_dan_batas() {
        let mut s = Store::default();
        s.toggle_bookmark("Lama", "https://example.com");
        let tabs = vec![
            ("Satu".to_string(), "https://satu.example".to_string()),
            ("Sama".to_string(), "https://example.com/".to_string()),
            ("".to_string(), "https://dua.example".to_string()),
            ("Dobel".to_string(), "https://SATU.example/".to_string()),
            ("Aneh".to_string(), "javascript:alert(1)".to_string()),
            ("Beranda".to_string(), "hampa://beranda".to_string()),
        ];
        assert_eq!(s.bookmark_tabs(&tabs), (2, 4));
        assert_eq!(s.bookmarks.len(), 3);
        assert_eq!(s.bookmarks[1].title, "Satu");
        assert_eq!(s.bookmarks[2].title, "dua.example");
        // batas total 1.000: sisanya dilewati, bukan dipotong diam-diam
        let banyak: Vec<(String, String)> = (0..1200)
            .map(|i| (format!("T{i}"), format!("https://t{i}.example")))
            .collect();
        let (added, skipped) = s.bookmark_tabs(&banyak);
        assert_eq!(s.bookmarks.len(), 1000);
        assert_eq!(added + skipped, 1200);
        assert!(skipped > 0);
    }

    #[test]
    fn settings_parse_rusak_jadi_default() {
        let dir = std::env::temp_dir().join(format!("hampa-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("settings.json"), "{rusak").unwrap();
        let s = Store::load(dir.clone());
        assert_eq!(s.settings.lang, "id");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn impor_bookmark_tidak_menduplikat_yang_lama() {
        let dir = std::env::temp_dir().join(format!("hampa-impor-{}", std::process::id()));
        let mut s = Store { dir: dir.clone(), ..Default::default() };
        s.toggle_bookmark("Lama", "https://example.com");
        let added = s.import_bookmarks(
            r#"<A HREF="https://example.com/">Sama</A><A HREF="https://baru.example">Baru</A>"#,
        );
        assert_eq!(added, 1);
        assert_eq!(s.bookmarks.len(), 2);
        assert_eq!(s.bookmarks[1].title, "Baru");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn edit_bookmark_urutan_tetap_dan_tolak_tidak_mengubah() {
        let dir = std::env::temp_dir().join(format!("hampa-edit-{}", std::process::id()));
        let mut s = Store { dir: dir.clone(), ..Default::default() };
        s.toggle_bookmark("Satu", "https://satu.example/");
        s.toggle_bookmark("Dua", "https://dua.example/");
        s.toggle_bookmark("Tiga", "https://tiga.example/");
        // Sukses: posisi tengah tetap, tetangga utuh, dan
        // ekspor langsung memakai nilai baru.
        s.edit_bookmark(1, "Dua Baru", "https://dua-baru.example/x?q=1")
            .unwrap();
        let urutan: Vec<&str> = s.bookmarks.iter().map(|b| b.title.as_str()).collect();
        assert_eq!(urutan, ["Satu", "Dua Baru", "Tiga"]);
        assert_eq!(s.bookmarks[1].url, "https://dua-baru.example/x?q=1");
        assert!(s.export_bookmarks().contains("Dua Baru"));
        assert!(s.export_bookmarks().contains("https://dua-baru.example/x?q=1"));
        // Tertulis ke berkas profil ini: muat ulang sama.
        let muat = Store::load(dir.clone());
        assert_eq!(muat.bookmarks, s.bookmarks);
        // Semua penolakan: daftar persis seperti sebelum.
        let sebelum = s.bookmarks.clone();
        for (judul, url) in [
            ("", "https://baru.example/"),
            ("   ", "https://baru.example/"),
            ("Dua Baru", "javascript:alert(1)"),
            ("Dua Baru", "https://user:pass@baru.example/"),
            ("Dua Baru", "https://satu.example"), // tabrakan, beda garis miring ekor
            ("Dua Baru", "teks pencarian"),
        ] {
            assert!(s.edit_bookmark(1, judul, url).is_err(), "{judul} {url}");
            assert_eq!(s.bookmarks, sebelum);
        }
        assert_eq!(
            s.edit_bookmark(9, "X", "https://x.example/"),
            Err(BookmarkEditError::NotFound)
        );
        assert_eq!(s.bookmarks, sebelum);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn urutan_bookmark_per_profil_ekspor_dan_berkas_tetap() {
        use crate::logic::BookmarkSort;
        let base = std::env::temp_dir().join(format!("hampa-urut-{}", std::process::id()));
        let dir_a = base.join("a");
        let dir_b = base.join("b");
        let mut a = Store { dir: dir_a.clone(), ..Default::default() };
        a.toggle_bookmark("Zebra", "https://zebra.example/");
        a.toggle_bookmark("Alfa", "https://alfa.example/");
        assert!(a.save_bookmarks());
        let berkas_sebelum = std::fs::read(dir_a.join("bookmarks.json")).unwrap();
        // Memilih urutan tampilan hanya menyimpan
        // settings profil ini: bookmarks.json tidak
        // ditulis ulang dan ekspor tetap urutan
        // tersimpan (Zebra sebelum Alfa).
        a.settings.bookmark_sort = BookmarkSort::NameAsc;
        a.save_settings();
        assert_eq!(
            std::fs::read(dir_a.join("bookmarks.json")).unwrap(),
            berkas_sebelum
        );
        let ekspor = a.export_bookmarks();
        assert!(ekspor.find("Zebra").unwrap() < ekspor.find("Alfa").unwrap());
        // Profil sama sesudah dibuka lagi ingat
        // pilihannya; profil lain tetap Urutan
        // tersimpan, tidak bocor.
        assert_eq!(Store::load(dir_a).settings.bookmark_sort, BookmarkSort::NameAsc);
        assert_eq!(Store::load(dir_b).settings.bookmark_sort, BookmarkSort::Stored);
        // Store lama: settings tanpa pilihan urutan
        // berarti Urutan tersimpan, bahasa lama utuh.
        let dir_lama = base.join("lama");
        std::fs::create_dir_all(&dir_lama).unwrap();
        std::fs::write(dir_lama.join("settings.json"), r#"{"lang":"en"}"#).unwrap();
        let lama = Store::load(dir_lama);
        assert_eq!(lama.settings.bookmark_sort, BookmarkSort::Stored);
        assert_eq!(lama.settings.lang, "en");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn daftar_bacaan_dedupe_pindah_atas_judul_baru_belum_dibaca() {
        let mut s = Store::default();
        assert_eq!(s.add_reading("Satu", "https://satu.example/a", 10), AddReading::Added);
        assert_eq!(s.add_reading("Dua", "https://dua.example/b", 20), AddReading::Added);
        assert!(s.set_reading_read("https://satu.example/a", true));
        // URL sama persis: tidak dobel, pindah ke atas,
        // judul + waktu diperbarui, status belum dibaca lagi.
        assert_eq!(
            s.add_reading("Satu baru", "https://satu.example/a", 30),
            AddReading::Updated
        );
        assert_eq!(s.reading_list.len(), 2);
        assert_eq!(s.reading_list[0].title, "Satu baru");
        assert_eq!(s.reading_list[0].added_unix, 30);
        assert!(!s.reading_list[0].read);
        assert_eq!(s.reading_list[1].url, "https://dua.example/b");
        // URL beda query adalah entri beda (dedupe persis).
        assert_eq!(
            s.add_reading("Satu query", "https://satu.example/a?x=1", 40),
            AddReading::Added
        );
        assert_eq!(s.reading_list.len(), 3);
    }

    #[test]
    fn daftar_bacaan_tandai_hapus_persis_hasil_saringan() {
        let mut s = Store::default();
        assert_eq!(s.add_reading("Satu Kopi", "https://satu.example/a", 10), AddReading::Added);
        assert_eq!(s.add_reading("Dua", "https://dua.example/b", 20), AddReading::Added);
        assert_eq!(s.add_reading("Tiga Kopi", "https://tiga.example/c", 30), AddReading::Added);
        // Urutan tersimpan terbaru dulu: Tiga, Dua, Satu.
        // Indeks render basi (0 menunjuk Tiga) dengan
        // identitas Satu: yang ditandai Satu persis,
        // bukan entri di posisi render lama.
        assert!(s.set_reading_read_exact(
            0,
            "Satu Kopi",
            "https://satu.example/a",
            10,
            false,
            true,
        ));
        assert!(s.reading_list[2].read);
        assert!(!s.reading_list[0].read);
        // Status yang sudah berubah tidak cocok lagi:
        // klik basi tidak membalik status diam-diam.
        assert!(!s.set_reading_read_exact(
            2,
            "Satu Kopi",
            "https://satu.example/a",
            10,
            false,
            false,
        ));
        assert!(s.reading_list[2].read);
        // Hapus persis: identitas Dua dari indeks basi
        // hanya menghilangkan Dua, sisanya utuh urutannya.
        assert!(s.remove_reading_exact(
            0,
            "Dua",
            "https://dua.example/b",
            20,
            false,
        ));
        assert_eq!(s.reading_list.len(), 2);
        assert_eq!(s.reading_list[0].title, "Tiga Kopi");
        assert_eq!(s.reading_list[1].title, "Satu Kopi");
        // Target sudah hilang: false, tidak ada yang berubah.
        assert!(!s.remove_reading_exact(
            0,
            "Dua",
            "https://dua.example/b",
            20,
            false,
        ));
        assert_eq!(s.reading_list.len(), 2);
    }

    #[test]
    fn daftar_bacaan_penuh_buang_terbaca_tertua_atau_tolak() {
        let mut s = Store::default();
        for i in 0..MAX_READING_ENTRIES {
            assert_eq!(
                s.add_reading(&format!("T{i}"), &format!("https://t{i}.example"), i as u64),
                AddReading::Added
            );
        }
        // Semua belum dibaca: tambah ditolak, tidak ada
        // entri yang dibuang diam-diam.
        assert_eq!(
            s.add_reading("Baru", "https://baru.example", 999),
            AddReading::FullUnread
        );
        assert_eq!(s.reading_list.len(), MAX_READING_ENTRIES);
        assert!(!s.reading_list.iter().any(|e| e.url == "https://baru.example"));
        // Tandai dua terbaca: yang tertua (paling belakang,
        // t0) dibuang lebih dulu, t1 tetap ada.
        assert!(s.set_reading_read("https://t0.example", true));
        assert!(s.set_reading_read("https://t1.example", true));
        assert_eq!(
            s.add_reading("Baru", "https://baru.example", 1000),
            AddReading::Added
        );
        assert_eq!(s.reading_list.len(), MAX_READING_ENTRIES);
        assert_eq!(s.reading_list[0].url, "https://baru.example");
        assert!(!s.reading_list.iter().any(|e| e.url == "https://t0.example"));
        assert!(s.reading_list.iter().any(|e| e.url == "https://t1.example"));
        // Dedupe saat penuh tetap jalan tanpa membuang apa pun.
        assert_eq!(
            s.add_reading("T2 baru", "https://t2.example", 1001),
            AddReading::Updated
        );
        assert_eq!(s.reading_list.len(), MAX_READING_ENTRIES);
        assert!(s.reading_list.iter().any(|e| e.url == "https://t1.example"));
    }

    #[test]
    fn daftar_bacaan_skema_dan_kredensial_ditolak() {
        let mut s = Store::default();
        for url in [
            "javascript:alert(1)",
            "data:text/html,halo",
            "blob:https://example.com/abc",
            "file:///C:/rahasia.txt",
            "about:blank",
            "view-source:https://example.com",
            "hampa://beranda",
            "chrome://settings",
            "ftp://example.com/berkas",
            "https://user:pass@example.com/artikel",
            "https://user@example.com/artikel",
            "https://example.com\\@jahat.example/",
            "https://exa mple.com/",
            "",
        ] {
            assert_eq!(s.add_reading("X", url, 1), AddReading::Rejected, "{url}");
        }
        // URL lewat 2.048 karakter ditolak utuh, tidak dipotong.
        let panjang = format!("https://example.com/{}", "a".repeat(2048));
        assert_eq!(s.add_reading("X", &panjang, 1), AddReading::Rejected);
        assert!(s.reading_list.is_empty());
        // http/https sah, termasuk port dan IPv6, diterima.
        assert_eq!(s.add_reading("A", "http://localhost:8080/a", 1), AddReading::Added);
        assert_eq!(s.add_reading("B", "https://example.com:8443/b", 2), AddReading::Added);
    }

    #[test]
    fn daftar_bacaan_judul_dipotong_dan_kontrol_diratakan() {
        let mut s = Store::default();
        let judul = format!("Baris\nsatu\t{}", "x".repeat(400));
        assert_eq!(s.add_reading(&judul, "https://example.com/a", 1), AddReading::Added);
        let tersimpan = &s.reading_list[0].title;
        assert_eq!(tersimpan.chars().count(), MAX_READING_TITLE_CHARS);
        assert!(tersimpan.starts_with("Baris satu "));
        assert!(!tersimpan.chars().any(|c| c.is_control()));
        // Judul kosong jadi host, bukan URL penuh.
        assert_eq!(s.add_reading("", "https://kosong.example/b", 2), AddReading::Added);
        assert_eq!(s.reading_list[0].title, "kosong.example");
    }

    #[test]
    fn daftar_bacaan_entri_rusak_dilewati_profil_lama_kosong() {
        let dir = dir_tes("bacaan-rusak");
        // Profil lama tanpa berkas daftar bacaan: kosong.
        let lama = Store::load(dir.clone());
        assert!(lama.reading_list.is_empty());
        std::fs::write(
            dir.join("reading-list.json"),
            r#"[
              {"title":"Sah","url":"https://sah.example/a","added_unix":5,"read":true},
              {"title":"Rusak tanpa url"},
              "bukan objek",
              {"title":"Jahat","url":"javascript:alert(1)","added_unix":6,"read":false},
              {"title":"Kredensial","url":"https://u:p@sah.example/b","added_unix":7},
              {"title":"Dobel","url":"https://sah.example/a","added_unix":8,"read":false},
              {"url":"https://tanpa-judul.example/c"}
            ]"#,
        )
        .unwrap();
        let s = Store::load(dir.clone());
        assert_eq!(s.reading_list.len(), 2);
        assert_eq!(s.reading_list[0].title, "Sah");
        assert!(s.reading_list[0].read);
        assert_eq!(s.reading_list[1].title, "tanpa-judul.example");
        assert_eq!(s.reading_list[1].added_unix, 0);
        assert!(!s.reading_list[1].read);
        // Berkas bukan daftar sama sekali: kosong, tidak crash.
        std::fs::write(dir.join("reading-list.json"), "{rusak").unwrap();
        assert!(Store::load(dir.clone()).reading_list.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn daftar_bacaan_per_profil_manual_dan_hapus_tersimpan() {
        let base = std::env::temp_dir().join(format!("hampa-bacaan-{}", std::process::id()));
        let dir_a = base.join("a");
        let dir_b = base.join("b");
        let mut a = Store { dir: dir_a.clone(), ..Default::default() };
        assert_eq!(a.add_reading("Satu", "https://satu.example", 10), AddReading::Added);
        // Profil lain tidak melihat daftar profil ini.
        assert!(Store::load(dir_b).reading_list.is_empty());
        // Status dibaca manual tersimpan; hapus ikut tersimpan.
        assert!(a.set_reading_read("https://satu.example", true));
        let a2 = Store::load(dir_a.clone());
        assert_eq!(a2.reading_list.len(), 1);
        assert!(a2.reading_list[0].read);
        let mut a3 = a2;
        assert!(a3.remove_reading("https://satu.example"));
        assert!(!a3.remove_reading("https://satu.example"));
        assert!(Store::load(dir_a).reading_list.is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    fn sesi_satu_tab(url: &str) -> Session {
        Session {
            tabs: vec![SessionTab {
                title: "T".into(),
                url: url.into(),
                pinned: false,
                muted: false,
                group: None,
            }],
            active: 0,
            collapsed_groups: Vec::new(),
        }
    }

    fn dir_tes(nama: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hampa-{nama}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn penanda_crash_dan_clean() {
        assert!(!marker_means_crash(None));
        assert!(!marker_means_crash(Some("clean\n")));
        assert!(marker_means_crash(Some("run 123-456\n456\n")));
        assert!(marker_means_crash(Some("")));
    }

    #[test]
    fn rotasi_cadangan_berubah_jeda_dan_paksa() {
        // belum pernah dicadangkan: putar
        assert!(should_rotate_backup(1_000, 0, true, false));
        // isi sama: tidak pernah, termasuk paksa tutup bersih
        assert!(!should_rotate_backup(1_000, 0, false, false));
        assert!(!should_rotate_backup(9_999, 1_000, false, true));
        // berubah tapi jeda 5 menit belum lewat: tahan
        assert!(!should_rotate_backup(1_299, 1_000, true, false));
        assert!(should_rotate_backup(1_300, 1_000, true, false));
        // tutup bersih memaksa walau jeda belum lewat
        assert!(should_rotate_backup(1_010, 1_000, true, true));
    }

    #[test]
    fn pemberitahuan_awal_sekali_dan_jujur() {
        let bersih = StartupInfo::default();
        assert_eq!(startup_notice(bersih, 3, "id"), None);
        let crash = StartupInfo { crashed: true, ..Default::default() };
        assert_eq!(
            startup_notice(crash, 3, "id"),
            Some("Sesi dipulihkan sesudah crash")
        );
        // crash sesi kosong: tetap diberitahu, tanpa tab karangan
        assert_eq!(
            startup_notice(crash, 0, "id"),
            Some("Hampa tidak ditutup bersih")
        );
        let cadangan = StartupInfo { from_backup: true, ..Default::default() };
        assert_eq!(
            startup_notice(cadangan, 2, "en"),
            Some("Session restored from backup")
        );
        let crash_cadangan = StartupInfo { crashed: true, from_backup: true, corrupt: false };
        assert_eq!(
            startup_notice(crash_cadangan, 2, "id"),
            Some("Crash: sesi dari cadangan")
        );
        let rusak = StartupInfo { crashed: true, from_backup: false, corrupt: true };
        assert_eq!(startup_notice(rusak, 0, "id"), Some("Berkas sesi rusak"));
    }

    #[test]
    fn crash_terdeteksi_tab_pulih_tutup_bersih_bersih() {
        let dir = dir_tes("crash");
        std::fs::write(
            dir.join("session.json"),
            serde_json::to_string(&sesi_satu_tab("https://a.example")).unwrap(),
        )
        .unwrap();
        std::fs::write(dir.join(RUNNING_MARKER), "run 1-2\n2\n").unwrap();
        let mut s = Store::load(dir.clone());
        assert!(s.startup.crashed);
        assert_eq!(s.session.tabs.len(), 1);
        assert_eq!(s.session.tabs[0].url, "https://a.example");
        // penanda run baru: run id + waktu saja, tanpa URL/judul
        let penanda = std::fs::read_to_string(dir.join(RUNNING_MARKER)).unwrap();
        assert!(penanda.starts_with("run "));
        assert!(!penanda.contains("a.example"));
        // tutup bersih menghapus penanda, start berikut bersih
        s.save_session_clean();
        assert!(!dir.join(RUNNING_MARKER).exists());
        let s2 = Store::load(dir.clone());
        assert!(!s2.startup.crashed);
        assert_eq!(s2.session.tabs.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tanda_clean_tertinggal_bukan_crash_palsu() {
        // hapus penanda saat tutup bersih gagal, tanda clean
        // tertinggal: start berikut bersih, bukan crash palsu
        let dir = dir_tes("clean-tertinggal");
        std::fs::write(dir.join(RUNNING_MARKER), "clean\n").unwrap();
        let s = Store::load(dir.clone());
        assert!(!s.startup.crashed);
        // penanda run baru sudah menggantikan tanda clean lama
        let penanda = std::fs::read_to_string(dir.join(RUNNING_MARKER)).unwrap();
        assert!(penanda.starts_with("run "));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn utama_rusak_pakai_cadangan_dan_karantina_satu() {
        let dir = dir_tes("cadangan");
        std::fs::write(dir.join("session.json"), "{rusak").unwrap();
        std::fs::write(
            dir.join(SESSION_BACKUP),
            serde_json::to_string(&sesi_satu_tab("https://cadangan.example")).unwrap(),
        )
        .unwrap();
        let s = Store::load(dir.clone());
        assert!(s.startup.from_backup);
        assert!(!s.startup.corrupt);
        assert_eq!(s.session.tabs[0].url, "https://cadangan.example");
        // berkas rusak dikarantina, tidak dihapus diam-diam
        assert_eq!(
            std::fs::read_to_string(dir.join(SESSION_CORRUPT)).unwrap(),
            "{rusak"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dua_duanya_rusak_mulai_kosong_karantina_tetap_satu() {
        let dir = dir_tes("rusak-dua");
        std::fs::write(dir.join("session.json"), "{rusak-1").unwrap();
        std::fs::write(dir.join(SESSION_BACKUP), "{rusak-2").unwrap();
        let s = Store::load(dir.clone());
        assert!(s.startup.corrupt);
        assert!(s.session.tabs.is_empty());
        assert_eq!(
            std::fs::read_to_string(dir.join(SESSION_CORRUPT)).unwrap(),
            "{rusak-1"
        );
        // rusak lagi saat slot karantina terisi: salinan lama
        // tetap satu-satunya, tidak ditumpuk/ditimpa diam-diam
        std::fs::write(dir.join("session.json"), "{rusak-3").unwrap();
        let s2 = Store::load(dir.clone());
        assert!(s2.startup.corrupt);
        assert_eq!(
            std::fs::read_to_string(dir.join(SESSION_CORRUPT)).unwrap(),
            "{rusak-1"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cadangan_diputar_berjeda_bukan_tiap_simpan() {
        let dir = dir_tes("rotasi");
        let mut s = Store::load(dir.clone());
        // jam tes dikendalikan manual, bukan waktu launch asli
        s.last_backup_unix = 0;
        s.session = sesi_satu_tab("https://a.example");
        s.save_session_at(10_000, false);
        let cadangan = || std::fs::read_to_string(dir.join(SESSION_BACKUP)).unwrap();
        assert!(cadangan().contains("a.example"));
        // berubah dalam jeda 5 menit: cadangan tidak diputar
        s.session = sesi_satu_tab("https://b.example");
        s.save_session_at(10_060, false);
        assert!(cadangan().contains("a.example"));
        // jeda lewat: diputar ke isi terbaru
        s.save_session_at(10_300, false);
        assert!(cadangan().contains("b.example"));
        // isi sama tidak memutar dan tidak menggeser jeda
        s.save_session_at(10_900, false);
        assert_eq!(s.last_backup_unix, 10_300);
        // tutup bersih memaksa walau jeda belum lewat
        s.session = sesi_satu_tab("https://c.example");
        s.save_session_at(10_360, true);
        assert!(cadangan().contains("c.example"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cadangan_sesi_sebelumnya_tidak_ditimpa_awal_restore() {
        let dir = dir_tes("cadangan-awal");
        std::fs::write(
            dir.join(SESSION_BACKUP),
            serde_json::to_string(&sesi_satu_tab("https://lama.example")).unwrap(),
        )
        .unwrap();
        let mut s = Store::load(dir.clone());
        // simpan awal restore yang parsial tidak memutar cadangan
        s.session = sesi_satu_tab("https://parsial.example");
        s.save_session();
        assert!(
            std::fs::read_to_string(dir.join(SESSION_BACKUP))
                .unwrap()
                .contains("lama.example")
        );
        // tutup bersih tetap memutar ke isi final
        s.save_session_clean();
        assert!(
            std::fs::read_to_string(dir.join(SESSION_BACKUP))
                .unwrap()
                .contains("parsial.example")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn penanda_profil_lain_tidak_memengaruhi_profil_aktif() {
        let aktif = dir_tes("profil-aktif");
        let lain = dir_tes("profil-lain");
        std::fs::write(lain.join(RUNNING_MARKER), "run 9-9\n9\n").unwrap();
        let s = Store::load(aktif.clone());
        assert!(!s.startup.crashed);
        // penanda profil lain tidak dihapus diam-diam
        assert_eq!(
            std::fs::read_to_string(lain.join(RUNNING_MARKER)).unwrap(),
            "run 9-9\n9\n"
        );
        let _ = std::fs::remove_dir_all(&aktif);
        let _ = std::fs::remove_dir_all(&lain);
    }

    #[test]
    fn penanda_gagal_ditulis_lanjut_tanpa_deteksi() {
        // dir profil ternyata berkas: penanda dan sesi tidak
        // bisa ditulis/dibaca, load tetap lanjut tanpa crash
        let berkas = std::env::temp_dir().join(format!("hampa-bukan-dir-{}", std::process::id()));
        std::fs::write(&berkas, "x").unwrap();
        let s = Store::load(berkas.clone());
        assert!(!s.startup.crashed);
        assert!(s.session.tabs.is_empty());
        let _ = std::fs::remove_file(&berkas);
    }
}
