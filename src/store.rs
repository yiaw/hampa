//! Penyimpanan JSON lokal: settings, bookmark, riwayat, sesi.
use crate::logic::{export_bookmarks_html, parse_bookmark_import, parse_settings, Settings};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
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

fn read_json<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn write_json<T: Serialize>(path: &Path, value: &T) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(s) = serde_json::to_string_pretty(value) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, s).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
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
        let (session, from_backup, corrupt) = load_session(&dir);
        let last_backup_unix = now;
        // parse_settings toleran per entri site_zoom rusak
        // (termasuk token NaN/Infinity), bukan default se-file.
        let settings = std::fs::read_to_string(dir.join("settings.json"))
            .map(|t| parse_settings(&t))
            .unwrap_or_default();
        Self {
            settings,
            bookmarks: read_json(&dir.join("bookmarks.json")),
            history: read_json(&dir.join("history.json")),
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
    pub fn save_bookmarks(&self) {
        write_json(&self.dir.join("bookmarks.json"), &self.bookmarks);
    }
    pub fn save_history(&self) {
        write_json(&self.dir.join("history.json"), &self.history);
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
        let key = |u: &str| u.trim().to_ascii_lowercase().trim_end_matches('/').to_string();
        let (mut added, mut skipped) = (0, 0);
        for (title, url) in tabs {
            if self.bookmarks.len() >= 1000
                || !(url.starts_with("https://") || url.starts_with("http://"))
                || self.bookmarks.iter().any(|b| key(&b.url) == key(url))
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
        let key = |u: &str| u.trim().to_ascii_lowercase().trim_end_matches('/').to_string();
        let mut added = 0;
        for (title, url) in parse_bookmark_import(html) {
            if self.bookmarks.iter().any(|b| key(&b.url) == key(&url)) {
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

    pub fn is_bookmarked(&self, url: &str) -> bool {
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
