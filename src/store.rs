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

#[derive(Debug, Default)]
pub struct Store {
    pub dir: PathBuf,
    pub settings: Settings,
    pub bookmarks: Vec<Bookmark>,
    pub history: Vec<HistoryEntry>,
    pub session: Session,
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

impl Store {
    pub fn load(dir: PathBuf) -> Self {
        // parse_settings toleran per entri site_zoom rusak
        // (termasuk token NaN/Infinity), bukan default se-file.
        let settings = std::fs::read_to_string(dir.join("settings.json"))
            .map(|t| parse_settings(&t))
            .unwrap_or_default();
        Self {
            settings,
            bookmarks: read_json(&dir.join("bookmarks.json")),
            history: read_json(&dir.join("history.json")),
            session: read_json(&dir.join("session.json")),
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
    pub fn save_session(&self) {
        write_json(&self.dir.join("session.json"), &self.session);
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
}
