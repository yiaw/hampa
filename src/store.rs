//! Penyimpanan JSON lokal: settings, bookmark, riwayat, sesi.
use crate::logic::{
    bookmark_dedupe_key, canonicalize_stored_url, clean_credential_text,
    clean_stored_url_password, clean_untrusted_text, strip_sensitive_params, strip_url_userinfo,
    export_bookmarks_html, export_history_html,
    host_of,
    parse_bookmark_import, parse_settings, reading_list_url_ok, resolve_bookmark_index,
    ui_lang_from_locale,
    resolve_history_index, resolve_reading_index, validate_bookmark_edit,
    BookmarkEditError, Settings, MAX_READING_ENTRIES, MAX_READING_TITLE_CHARS,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Envelope berkas profil sensitif di Windows: isi JSON
/// (settings, bookmark, riwayat, daftar bacaan, sesi +
/// cadangan/karantina) dilindungi DPAPI scope pengguna
/// saat ini. Plaintext lama terbaca dan dimigrasikan
/// saat muat; ekspor pilihan pengguna tetap plaintext
/// dengan peringatan UI. Luar Windows (tes logika saja)
/// isi apa adanya, tidak diklaim terenkripsi.
const PROFILE_ENVELOPE_KEY: &str = "hampa_dpapi_v1";
const PROFILE_ENTROPY: &[u8] = b"Hampa profile v1";

/// Locale pengguna Windows (mis. "id-ID") buat bahasa UI
/// pertama jalan. Gagal deteksi berarti string kosong dan
/// pemetaan jatuh ke Inggris. Luar Windows pakai LANG
/// (jalur tes logika saja).
fn system_locale() -> String {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetUserDefaultLocaleName(buf: *mut u16, len: i32) -> i32;
        }
        let mut buf = [0u16; 85];
        let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
        if n > 1 {
            return String::from_utf16_lossy(&buf[..(n as usize - 1)]);
        }
        String::new()
    }
    #[cfg(not(windows))]
    {
        std::env::var("LANG").unwrap_or_default()
    }
}

fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        out.push(T[(b[0] >> 2) as usize] as char);
        out.push(T[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if c.len() > 1 { T[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
        out.push(if c.len() > 2 { T[(b[2] & 63) as usize] as char } else { '=' });
    }
    out
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    fn v(b: u8) -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes = text.as_bytes();
    if bytes.is_empty() || bytes.len() % 4 != 0 { return None; }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (idx, chunk) in bytes.chunks(4).enumerate() {
        let last = idx == bytes.len() / 4 - 1;
        let pad = chunk.iter().filter(|&&b| b == b'=').count();
        if pad > 2 || (!last && pad > 0) { return None; }
        let mut acc = 0u32;
        for (i, &b) in chunk.iter().enumerate() {
            if b == b'=' { if i < 2 { return None; } }
            else { acc |= v(b)? << (18 - 6 * i); }
        }
        out.push((acc >> 16) as u8);
        if pad < 2 { out.push((acc >> 8) as u8); }
        if pad < 1 { out.push(acc as u8); }
    }
    Some(out)
}

#[cfg(windows)]
fn dpapi_transform(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let input = CRYPT_INTEGER_BLOB { cbData: u32::try_from(data.len()).ok()?, pbData: data.as_ptr().cast_mut() };
    let entropy = CRYPT_INTEGER_BLOB { cbData: u32::try_from(PROFILE_ENTROPY.len()).ok()?, pbData: PROFILE_ENTROPY.as_ptr().cast_mut() };
    let desc: Vec<u16> = "Hampa profile\0".encode_utf16().collect();
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let mut desc_out: *mut u16 = std::ptr::null_mut();
    // SAFETY: pointer hidup selama panggilan; output disalin lalu LocalFree.
    let ok = unsafe {
        if protect {
            CryptProtectData(&input, desc.as_ptr(), &entropy, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        } else {
            CryptUnprotectData(&input, &mut desc_out, &entropy, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        }
    };
    if ok == 0 || output.pbData.is_null() { return None; }
    // SAFETY: output sah DPAPI sepanjang cbData.
    let copied = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    // SAFETY: dialokasikan DPAPI.
    unsafe { LocalFree(output.pbData.cast()); if !desc_out.is_null() { LocalFree(desc_out.cast()); } }
    Some(copied)
}

fn profile_protect(data: &[u8]) -> Option<Vec<u8>> {
    #[cfg(windows)] { dpapi_transform(data, true) }
    #[cfg(not(windows))] { let _ = data; None }
}
fn profile_unprotect(data: &[u8]) -> Option<Vec<u8>> {
    #[cfg(windows)] { dpapi_transform(data, false) }
    #[cfg(not(windows))] { let _ = data; None }
}

/// Di Windows gagal DPAPI = None, simpan gagal jujur
/// (fail-closed), bukan diam-diam plaintext.
fn encode_profile_text(plain: &str) -> Option<String> {
    #[cfg(windows)]
    {
        let protected = profile_protect(plain.as_bytes())?;
        Some(serde_json::json!({ PROFILE_ENVELOPE_KEY: base64_encode(&protected) }).to_string())
    }
    #[cfg(not(windows))]
    { Some(plain.to_string()) }
}

fn is_profile_envelope(raw: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(raw).ok()
        .and_then(|v| v.as_object().cloned())
        .is_some_and(|m| m.len() == 1 && m.contains_key(PROFILE_ENVELOPE_KEY))
}

/// Envelope dibuka; plaintext lama diterima buat migrasi.
/// Envelope rusak/tidak bisa dibuka = None, pemanggil
/// wajib mempertahankan berkasnya, bukan menimpa.
fn decode_profile_text(raw: &str) -> Option<String> {
    if let Some(map) = serde_json::from_str::<serde_json::Value>(raw).ok().as_ref().and_then(|v| v.as_object()) {
        if map.len() == 1 {
            if let Some(enc) = map.get(PROFILE_ENVELOPE_KEY) {
                return String::from_utf8(profile_unprotect(&base64_decode(enc.as_str()?)?)?).ok();
            }
        }
    }
    Some(raw.to_string())
}

struct ProfileRead { raw: Option<String>, plain: Option<String>, decrypt_failed: bool }

fn read_profile(path: &Path) -> ProfileRead {
    match std::fs::read_to_string(path) {
        Ok(raw) => { let plain = decode_profile_text(&raw); ProfileRead { decrypt_failed: plain.is_none(), raw: Some(raw), plain } }
        Err(_) => ProfileRead { raw: None, plain: None, decrypt_failed: false },
    }
}

fn write_profile_text_atomic(path: &Path, plain: &str) -> bool {
    match encode_profile_text(plain) { Some(e) => write_text_atomic(path, &e), None => false }
}

/// Migrasi plaintext lama ke envelope di tempat, isi
/// persis, cek generasi di bawah kunci berkas.
fn migrate_profile_file(path: &Path) -> bool {
    #[cfg(not(windows))] { let _ = path; true }
    #[cfg(windows)]
    {
        let Some(_lock) = FileLock::acquire(path) else { return !path.exists() };
        let Ok(raw) = std::fs::read_to_string(path) else { return !path.exists() };
        if is_profile_envelope(&raw) { return true; }
        let Some(encoded) = encode_profile_text(&raw) else { return false };
        let Some(tmp) = write_tmp_file(path, &encoded) else { return false };
        rename_tmp_file(&tmp, path)
            && std::fs::read_to_string(path).is_ok_and(|now| decode_profile_text(&now).as_deref() == Some(raw.as_str()))
    }
}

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
    // Judul halaman yang memuat alamat berkredensial
    // tidak menyimpan kata sandinya ke berkas daftar
    // bacaan; dibersihkan sebelum dipotong supaya
    // potongan kata sandi tidak tertinggal di judul.
    let head = clean_credential_text(&head, true).0.into_owned();
    let clean = clean_untrusted_text(&head, MAX_READING_TITLE_CHARS);
    if clean.is_empty() {
        host_of(url).unwrap_or_else(|| url.to_string())
    } else {
        clean
    }
}

/// Hasil muat daftar bacaan beserta keputusan tulis
/// ulang berkasnya: hanya bila pembersihan benar-
/// benar mengubah isi (bragi), supaya kata sandi
/// tidak menetap di disk tetapi berkas sah tidak
/// ditulis ulang tiap mulai.
struct LoadedReading {
    entries: Vec<ReadingEntry>,
    /// Isi berkas persis seperti dibaca, buat cek
    /// generasi sebelum menulis ulang (eir/skadi).
    original: Option<String>,
    /// Teks bersih yang harus menggantikan berkas,
    /// hanya bila pembersihan mengubah isinya.
    rewrite: Option<String>,
    /// Kata sandi tidak kosong benar-benar dibuang,
    /// buat pemberitahuan satu kali (uzume).
    password_removed: bool,
    /// Berkas ada tetapi tidak terbaca: pembersihan
    /// tidak bisa dipastikan, jangan klaim selesai
    /// dan coba lagi pada muat berikutnya.
    blocked: bool,
}

/// Muat daftar bacaan toleran per entri: berkas belum
/// ada (profil lama) berarti kosong; entri rusak,
/// URL tidak sah, dan duplikat URL persis dilewati
/// satu-satu tanpa menggagalkan sisanya. Entri lama/
/// edit tangan yang alamatnya berkredensial tidak
/// dibuang utuh: seluruh userinfo-nya dibuang
/// (khonsu/hodr; daftar bacaan memang tidak pernah
/// menyimpan userinfo, beda dari riwayat/bookmark/
/// sesi yang mempertahankan nama pengguna) dan
/// entrinya tetap disimpan dengan judul, urutan,
/// waktu, dan status yang sama, selama alamat
/// bersihnya sah. Judul salinan persis alamat lama
/// ikut bersih, judul yang memuat pola kredensial
/// dibersihkan polanya. Entri yang sesudah
/// dibersihkan jadi duplikat digabung satu mengikuti
/// aturan unik daftar ini (bragi). Berkas yang tidak
/// bisa diparse sebagai daftar dibersihkan pola
/// kredensialnya di tempat tanpa mengarang entri.
/// Setiap perubahan pembersihan (entri dibuang,
/// alamat/judul berubah, pola dibersihkan) menulis
/// ulang berkasnya; tanpa perubahan berkas tidak
/// disentuh sama sekali.
fn load_reading_list(path: &Path) -> LoadedReading {
    let read = read_profile(path);
    let (raw, text) = match (read.raw, read.plain) {
        (Some(raw), Some(text)) => (raw, text),
        (raw, _) => return LoadedReading { entries: Vec::new(), original: raw, rewrite: None, password_removed: false, blocked: path.exists() },
    };
    let Ok(raw_entries) =
        serde_json::from_str::<Vec<&serde_json::value::RawValue>>(&text)
    else {
        // Bukan daftar JSON: tidak ada entri yang bisa
        // diselamatkan, tetapi kata sandi di dalamnya
        // tidak boleh menetap di disk.
        let (cleaned, password_removed) = clean_damaged_text(&text, false);
        return LoadedReading {
            entries: Vec::new(),
            rewrite: (cleaned != text).then_some(cleaned),
            original: Some(raw),
            password_removed,
            blocked: false,
        };
    };
    let mut out: Vec<ReadingEntry> = Vec::new();
    let mut changed = false;
    let mut password_removed = false;
    for raw in raw_entries {
        let Ok(mut entry) = serde_json::from_str::<ReadingEntry>(raw.get()) else {
            changed = true;
            password_removed |= clean_credential_text(raw.get(), false).1;
            continue;
        };
        let old_url = entry.url.clone();
        let old_title = entry.title.clone();
        entry.url = canonicalize_stored_url(&entry.url);
        let (clean_url, removed) = strip_url_userinfo(&entry.url);
        entry.url = clean_url.into_owned();
        password_removed |= removed;
        if !reading_list_url_ok(&entry.url)
            || out.len() >= MAX_READING_ENTRIES
            || out.iter().any(|e| e.url == entry.url)
        {
            changed = true;
            continue;
        }
        entry.title = match cleaned_title_copy(&old_title, &old_url, &entry.url) {
            Some(title) => title,
            None => clean_reading_title(&old_title, &entry.url),
        };
        if entry.url != old_url || entry.title != old_title {
            changed = true;
        }
        out.push(entry);
    }
    let rewrite = if changed {
        match serde_json::to_string_pretty(&out) {
            Ok(text) => Some(text),
            Err(_) => {
                return LoadedReading {
                    entries: out,
                    original: Some(raw),
                    rewrite: None,
                    password_removed,
                    blocked: true,
                }
            }
        }
    } else {
        None
    };
    LoadedReading {
        entries: out,
        original: Some(raw),
        rewrite,
        password_removed,
        blocked: false,
    }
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
    /// Kata sandi plaintext benar-benar ditemukan dan
    /// dibersihkan dari alamat tersimpan lama profil
    /// ini (riwayat, bookmark, daftar bacaan, sesi tab
    /// termasuk cadangannya dan karantina sesi rusak)
    /// dan setiap berkas yang berubah
    /// berhasil ditulis ulang. Gagal menulis satu saja
    /// berarti false: tidak ada klaim selesai, dan
    /// pembersihan dicoba lagi pada muat berikutnya.
    /// Sekali saja secara alami: muat berikutnya tidak
    /// menemukan kata sandi lagi, dan jalur simpan
    /// baru tidak memasukkannya kembali.
    pub passwords_cleaned: bool,
    /// Karantina berkas rusak gagal: berkas itu tidak
    /// ditimpa simpan berikutnya (blocked) dan user
    /// diberitahu, bukan hilang diam-diam.
    pub quarantine_failed: bool,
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
    /// Nama berkas yang gagal dikarantina: simpan
    /// menolak menimpanya.
    blocked: Vec<String>,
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
/// chrome native. None = start bersih tanpa masalah sesi
/// dan tanpa pembersihan kata sandi. Pembersihan kata
/// sandi alamat tersimpan lama (sif) diberitahukan satu
/// kali hanya bila benar-benar ada kata sandi yang
/// dibersihkan dan tertulis (passwords_cleaned), tanpa
/// alamat, nama pengguna, kata sandi, atau jumlahnya;
/// digabung pendek dengan kabar sesi bila dua-duanya
/// terjadi pada launch yang sama supaya tidak ada yang
/// hilang diam-diam.
pub fn startup_notice(info: StartupInfo, restored_tabs: usize, lang: &str) -> Option<&'static str> {
    let en = lang == "en";
    if info.quarantine_failed {
        return Some(if en {
            "A damaged profile file could not be quarantined and will not be overwritten"
        } else {
            "Berkas profil rusak gagal dikarantina dan tidak akan ditimpa"
        });
    }
    let cleaned = info.passwords_cleaned;
    if info.corrupt {
        Some(match (en, cleaned) {
            (true, true) => "Session damaged; passwords removed",
            (true, false) => "Session file damaged",
            (false, true) => "Sesi rusak; sandi lama dibersihkan",
            (false, false) => "Berkas sesi rusak",
        })
    } else if info.from_backup && info.crashed {
        Some(match (en, cleaned) {
            (true, true) => "Crash, backup session; passwords removed",
            (true, false) => "Crash: session from backup",
            (false, true) => "Crash, sesi cadangan; sandi dibersihkan",
            (false, false) => "Crash: sesi dari cadangan",
        })
    } else if info.from_backup {
        Some(match (en, cleaned) {
            (true, true) => "Backup session; passwords removed",
            (true, false) => "Session restored from backup",
            (false, true) => "Sesi cadangan; sandi dibersihkan",
            (false, false) => "Sesi dipulihkan dari cadangan",
        })
    } else if info.crashed && restored_tabs > 0 {
        Some(match (en, cleaned) {
            (true, true) => "Session restored; passwords removed",
            (true, false) => "Session restored after a crash",
            (false, true) => "Sesi dipulihkan; sandi dibersihkan",
            (false, false) => "Sesi dipulihkan sesudah crash",
        })
    } else if info.crashed {
        Some(match (en, cleaned) {
            (true, true) => "Unclean close; passwords removed",
            (true, false) => "Hampa did not close cleanly",
            (false, true) => "Tutup tidak bersih; sandi dibersihkan",
            (false, false) => "Hampa tidak ditutup bersih",
        })
    } else if cleaned {
        Some(if en {
            "Saved-address passwords removed"
        } else {
            "Kata sandi tersimpan dibersihkan"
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

/// Kunci tulis per berkas profil (eir): satu instans
/// memegangnya selama ganti-nama (dan, buat tulis
/// ulang pembersihan, selama cek generasi + ganti +
/// verifikasi), instans lain menunggu sebentar lalu
/// menunda tulisannya, tidak saling menimpa. Kunci
/// berupa berkas create-new di folder yang sama,
/// isinya pid saja; kunci basi dari crash (umur
/// lewat 10 detik, padahal bagian kritisnya milidetik)
/// diambil alih supaya profil tidak terkunci selamanya.
/// Tanpa proses/renderer baru.
struct FileLock {
    path: PathBuf,
}

impl FileLock {
    fn acquire(target: &Path) -> Option<Self> {
        let name = target.file_name()?.to_string_lossy();
        let path = target.with_file_name(format!("{name}.hampa-lock"));
        for _ in 0..200 {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    use std::io::Write as _;
                    let _ = writeln!(file, "{}", std::process::id());
                    return Some(Self { path });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age.as_secs() >= 10);
                    if stale {
                        let _ = std::fs::remove_file(&path);
                        continue;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(_) => return None,
            }
        }
        None
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Tulis isi lengkap ke berkas sementara unik di
/// folder yang sama (pid + penghitung, create-new,
/// jadi dua instans tidak pernah berbagi berkas
/// sementara yang sama) lalu flush ke disk sebelum
/// ganti-nama: crash menyisakan berkas lama utuh
/// atau berkas baru utuh, bukan potongan (eir).
/// Gagal di tengah membersihkan berkas sementaranya,
/// jadi tidak ada sisa salinan isi di folder profil.
fn write_tmp_file(path: &Path, text: &str) -> Option<PathBuf> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return None;
        }
    }
    let name = path.file_name()?.to_string_lossy().into_owned();
    for _ in 0..16 {
        let tmp = path.with_file_name(format!(
            "{name}.hampa-tmp-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(mut file) => {
                if file.write_all(text.as_bytes()).is_err()
                    || file.sync_all().is_err()
                {
                    drop(file);
                    let _ = std::fs::remove_file(&tmp);
                    return None;
                }
                return Some(tmp);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

/// Ganti berkas tujuan dengan berkas sementara yang
/// sudah tertulis utuh; pemanggil memegang kunci
/// berkasnya. Gagal berarti berkas lama utuh dan
/// berkas sementara dibersihkan.
fn rename_tmp_file(tmp: &Path, path: &Path) -> bool {
    if std::fs::rename(tmp, path).is_err() {
        let _ = std::fs::remove_file(tmp);
        return false;
    }
    // Di Unix nama baru perlu flush foldernya supaya
    // tahan crash daya; di Windows rename sendiri
    // yang jadi titik atomiknya.
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        if let Ok(dir) = std::fs::File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    true
}

/// Tulis kecil atomik: berkas sementara unik di
/// folder sama, flush, lalu rename di bawah kunci
/// berkas, jadi pembaca tidak pernah melihat isi
/// separuh, dua instans tidak saling menimpa di
/// tengah ganti, dan gagal di tengah meninggalkan
/// berkas lama utuh.
fn write_text_atomic(path: &Path, text: &str) -> bool {
    let Some(tmp) = write_tmp_file(path, text) else {
        return false;
    };
    let Some(_lock) = FileLock::acquire(path) else {
        let _ = std::fs::remove_file(&tmp);
        return false;
    };
    rename_tmp_file(&tmp, path)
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

/// Tulis JSON atomik; true hanya kalau berkas tujuan
/// benar-benar terganti, supaya pemanggil yang mengklaim
/// "tersimpan" ke pengguna tidak berbohong saat disk gagal.
fn write_json<T: Serialize>(path: &Path, value: &T) -> bool {
    match serde_json::to_string_pretty(value) {
        Ok(s) => write_profile_text_atomic(path, &s),
        Err(_) => false,
    }
}

/// Tulis ulang berkas profil hasil pembersihan kata
/// sandi (skadi/eir): kunci berkas dipegang selama
/// cek generasi, ganti, dan verifikasi baca-balik,
/// jadi perubahan instans lain di antara baca dan
/// ganti tidak ditimpa diam-diam dan hasil akhir
/// terbukti persis teks bersihnya. Berkas yang tidak
/// ada saat muat, sudah berubah, kunci tidak
/// diperoleh, atau verifikasi gagal berarti false
/// dan berkas lama dibiarkan utuh sejauh mungkin;
/// versi bersih tetap dipakai di memori dan
/// pembersihan dicoba lagi pada muat berikutnya.
/// Tidak ada cadangan isi lama yang dibuat, karena
/// itu mempertahankan kata sandi.
fn rewrite_text_if_unchanged(path: &Path, original: Option<&str>, text: &str) -> bool {
    let Some(original) = original else {
        return false;
    };
    let Some(_lock) = FileLock::acquire(path) else {
        return false;
    };
    rewrite_text_locked(path, original, text)
}

/// Isi rewrite_text_if_unchanged untuk pemanggil
/// yang sudah memegang kunci berkasnya.
fn rewrite_text_locked(path: &Path, original: &str, text: &str) -> bool {
    match std::fs::read_to_string(path) {
        Ok(now) if now == original => {}
        _ => return false,
    }
    let Some(encoded) = encode_profile_text(text) else { return false };
    let Some(tmp) = write_tmp_file(path, &encoded) else { return false };
    if !rename_tmp_file(&tmp, path) { return false; }
    std::fs::read_to_string(path).is_ok_and(|now| decode_profile_text(&now).as_deref() == Some(text))
}

fn rewrite_json_if_unchanged<T: Serialize>(
    path: &Path,
    original: Option<&str>,
    value: &T,
) -> bool {
    match serde_json::to_string_pretty(value) {
        Ok(text) => rewrite_text_if_unchanged(path, original, &text),
        Err(_) => false,
    }
}

/// Bersihkan pola kredensial dari teks berkas rusak
/// yang tidak bisa diparse sebagai data sahnya
/// (baldur): JSON yang masih terbaca strukturnya
/// dibersihkan per string (alamat rusak jadi penanda
/// teredaksi, judul/host/path lain dipertahankan),
/// teks yang tidak terbaca sama sekali dibersihkan
/// pola authority-nya di tempat. Mengembalikan teks
/// bersih (sama persis bila tidak ada yang berubah)
/// dan apakah kata sandi tidak kosong dibuang.
fn clean_damaged_text(text: &str, keep_username: bool) -> (String, bool) {
    if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(text) {
        let (changed, removed) = clean_json_value(&mut value, keep_username);
        if !changed {
            return (text.to_string(), false);
        }
        if let Ok(cleaned) = serde_json::to_string_pretty(&value) {
            return (cleaned, removed);
        }
    }
    let (cleaned, removed) = clean_credential_text(text, keep_username);
    (cleaned.into_owned(), removed)
}

fn clean_damaged_string(s: &str, keep_username: bool) -> (String, bool) {
    let (cleaned, removed) = clean_credential_text(s, keep_username);
    if cleaned != s {
        return (cleaned.into_owned(), removed);
    }
    // Tanpa authority yang bisa diparse: alamat rusak
    // berpola kredensial jadi penanda teredaksi,
    // teks bebas berspasi tidak disentuh.
    if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return (s.to_string(), false);
    }
    let (cleaned, removed) = if keep_username {
        clean_stored_url_password(s)
    } else {
        strip_url_userinfo(s)
    };
    (cleaned.into_owned(), removed)
}

fn clean_json_value(
    value: &mut serde_json::Value,
    keep_username: bool,
) -> (bool, bool) {
    use serde_json::Value;
    match value {
        Value::String(s) => {
            let (cleaned, removed) = clean_damaged_string(s, keep_username);
            let changed = cleaned != *s;
            *s = cleaned;
            (changed, removed)
        }
        Value::Array(items) => {
            let (mut changed, mut removed) = (false, false);
            for item in items {
                let (c, r) = clean_json_value(item, keep_username);
                changed |= c;
                removed |= r;
            }
            (changed, removed)
        }
        Value::Object(map) => {
            let (mut changed, mut removed) = (false, false);
            let old = std::mem::take(map);
            for (key, mut item) in old {
                let (clean_key, key_removed) =
                    clean_damaged_string(&key, keep_username);
                changed |= clean_key != key;
                removed |= key_removed;
                let (c, r) = clean_json_value(&mut item, keep_username);
                changed |= c;
                removed |= r;
                map.insert(clean_key, item);
            }
            (changed, removed)
        }
        _ => (false, false),
    }
}

/// Bersihkan berkas karantina sesi rusak yang sudah
/// ada dari versi sebelumnya (baldur): polanya
/// dibersihkan dan ditulis ulang hanya bila berubah,
/// struktur pemulihan lain dipertahankan. Berkas
/// yang tidak terbaca (bukan UTF-8/terkunci) tidak
/// bisa dipastikan aman, jadi dihapus daripada
/// disimpan apa adanya; gagal menghapus berarti
/// pembersihan belum selesai dan dicoba lagi pada
/// muat berikutnya. Mengembalikan (kata sandi
/// dibuang, selesai).
fn clean_existing_quarantine(path: &Path) -> (bool, bool) {
    if !path.exists() {
        return (false, true);
    }
    let read = read_profile(path);
    match (read.raw, read.plain) {
        (Some(raw), Some(text)) => {
            let (cleaned, removed) = clean_damaged_text(&text, true);
            if cleaned == text { (false, true) } else { (removed, rewrite_text_if_unchanged(path, Some(&raw), &cleaned)) }
        }
        (Some(_), None) => (false, true),
        _ => (false, std::fs::remove_file(path).is_ok() || !path.exists()),
    }
}

/// Hasil muat sesi beserta isi asli berkas utama dan
/// cadangan yang terbaca, buat pembersihan kata sandi
/// yang hanya menulis ulang berkas yang berubah dan
/// masih persis seperti saat dibaca.
struct LoadedSession {
    session: Session,
    from_backup: bool,
    corrupt: bool,
    /// Isi session.json bila sah dan dipakai.
    primary_raw: Option<String>,
    /// Isi session.json.bak bila terbaca, sah atau
    /// tidak; cadangan lama ikut dibersihkan kata
    /// sandinya walau sesi utama yang dipakai.
    backup_raw: Option<String>,
    backup_plain: Option<String>,
    /// Kata sandi dibuang dari karantina/berkas utama
    /// rusak pada muat ini.
    password_removed: bool,
    /// Semua berkas rusak/karantina yang berubah
    /// berhasil ditulis bersih.
    rewrites_ok: bool,
    blocked: Vec<String>,
}

/// Muat sesi: utama sah dipakai; utama rusak memakai
/// cadangan sah (from_backup); dua-duanya rusak mulai
/// sesi kosong (corrupt) tanpa mengarang tab. Berkas
/// utama rusak dikarantina maks satu salinan, tetapi
/// salinannya disanitasi dulu (baldur/eir): pola
/// kredensialnya dibersihkan sebelum disimpan, nama
/// pengguna dipertahankan seperti sesi, dan berkas
/// utama hanya dihapus bila isinya masih persis yang
/// dibaca. Slot karantina sudah terisi berarti
/// karantina lama dibersihkan polanya dan berkas
/// utama rusak dibersihkan di tempat, bukan
/// dibiarkan berkredensial. Berkas utama yang ada
/// tetapi tidak terbaca tidak bisa dipastikan aman
/// dan dihapus daripada dikarantina apa adanya.
/// Utama tidak ada sama sekali = profil baru, bukan
/// kerusakan; karantina lama tetap dibersihkan.
fn load_session(dir: &Path) -> LoadedSession {
    let primary = dir.join("session.json");
    let quarantine = dir.join(SESSION_CORRUPT);
    let backup_read = read_profile(&dir.join(SESSION_BACKUP));
    let backup_raw = backup_read.raw;
    let backup_plain = backup_read.plain;
    let backup_session = backup_plain.as_deref().and_then(|t| serde_json::from_str::<Session>(t).ok());
    let (mut password_removed, mut rewrites_ok) = clean_existing_quarantine(&quarantine);
    let mut blocked: Vec<String> = Vec::new();
    if backup_read.decrypt_failed && !quarantine_corrupt_file(&dir.join(SESSION_BACKUP)) {
        rewrites_ok = false;
        blocked.push(SESSION_BACKUP.to_string());
    }
    let primary_read = read_profile(&primary);
    let (raw, text) = match (primary_read.raw, primary_read.plain) {
        (Some(raw), Some(text)) => (raw, text),
        (None, _) if !primary.exists() => return LoadedSession { session: Session::default(), from_backup: false, corrupt: false, primary_raw: None, backup_raw, backup_plain, password_removed, rewrites_ok, blocked },
        (Some(_), None) => {
            if !quarantine_corrupt_file(&primary) {
                rewrites_ok = false;
                blocked.push("session.json".to_string());
            }
            return LoadedSession { from_backup: backup_session.is_some(), corrupt: backup_session.is_none(), session: backup_session.unwrap_or_default(), primary_raw: None, backup_raw, backup_plain, password_removed, rewrites_ok, blocked };
        }
        _ => {
            if !(std::fs::remove_file(&primary).is_ok() || !primary.exists()) {
                rewrites_ok = false;
                blocked.push("session.json".to_string());
            }
            return LoadedSession { from_backup: backup_session.is_some(), corrupt: backup_session.is_none(), session: backup_session.unwrap_or_default(), primary_raw: None, backup_raw, backup_plain, password_removed, rewrites_ok, blocked };
        }
    };
    if let Ok(session) = serde_json::from_str::<Session>(&text) {
        return LoadedSession { session, from_backup: false, corrupt: false, primary_raw: Some(raw), backup_raw, backup_plain, password_removed, rewrites_ok, blocked };
    }
    let (cleaned, removed) = clean_damaged_text(&text, true);
    password_removed |= removed;
    if quarantine.exists() {
        if cleaned != text { rewrites_ok &= rewrite_text_if_unchanged(&primary, Some(&raw), &cleaned); }
    } else {
        rewrites_ok &= quarantine_corrupt_primary(&primary, &quarantine, &raw, &text, &cleaned);
    }
    if primary.exists() {
        // Berkas utama rusak masih di tempat (slot
        // karantina terisi / tulis gagal): simpan sesi
        // berikutnya tidak boleh menimpanya.
        blocked.push("session.json".to_string());
    }
    match backup_session {
        Some(session) => LoadedSession { session, from_backup: true, corrupt: false, primary_raw: None, backup_raw, backup_plain, password_removed, rewrites_ok, blocked },
        None => LoadedSession { session: Session::default(), from_backup: false, corrupt: true, primary_raw: None, backup_raw, backup_plain, password_removed, rewrites_ok, blocked },
    }
}

/// Simpan salinan bersih berkas utama rusak ke slot
/// karantina yang kosong, lalu hapus berkas utamanya
/// hanya bila isinya masih persis yang dibaca (eir).
/// Kunci karantina dipegang selama cek slot + tulis
/// + verifikasi supaya instans lain tidak mengisi
/// slot yang sama di tengah. Gagal menulis karantina
/// berarti berkas utama dibersihkan di tempat supaya
/// kata sandinya tetap hilang; false hanya bila kata
/// sandi mungkin masih tertinggal di disk.
fn quarantine_corrupt_primary(
    primary: &Path,
    quarantine: &Path,
    original_raw: &str,
    original_plain: &str,
    cleaned: &str,
) -> bool {
    let original = original_raw;
    let Some(_lock) = FileLock::acquire(quarantine) else {
        return cleaned == original_plain
            || rewrite_text_if_unchanged(primary, Some(original), cleaned);
    };
    if quarantine.exists() {
        // Slot terisi instans lain di tengah: isinya
        // belum tentu bersih, bersihkan utama di
        // tempat dan jangan klaim karantina selesai.
        let primary_ok = cleaned == original_plain
            || rewrite_text_if_unchanged(primary, Some(original), cleaned);
        let qread = read_profile(quarantine);
        let quarantine_ok = match (qread.raw, qread.plain) {
            (Some(qraw), Some(text)) => {
                let (clean_text, _) = clean_damaged_text(&text, true);
                clean_text == text || rewrite_text_locked(quarantine, &qraw, &clean_text)
            }
            (Some(_), None) => true,
            _ => std::fs::remove_file(quarantine).is_ok() || !quarantine.exists(),
        };
        return primary_ok && quarantine_ok;
    }
    let written = encode_profile_text(cleaned).is_some_and(|encoded| {
        write_tmp_file(quarantine, &encoded).is_some_and(|tmp| rename_tmp_file(&tmp, quarantine))
    }) && read_profile(quarantine).plain.as_deref() == Some(cleaned);
    if !written {
        return cleaned == original_plain
            || rewrite_text_if_unchanged(primary, Some(original), cleaned);
    }
    // Hapus utama hanya bila masih persis isi rusak
    // yang dibaca; isi yang sudah diganti instans
    // lain adalah data barunya, bukan untuk dihapus.
    let Some(_primary_lock) = FileLock::acquire(primary) else {
        return cleaned == original_plain
            || rewrite_text_if_unchanged(primary, Some(original), cleaned);
    };
    match std::fs::read_to_string(primary) {
        Ok(now) if now == original => {
            std::fs::remove_file(primary).is_ok()
                || cleaned == original_plain
                || rewrite_text_locked(primary, original, cleaned)
        }
        _ => true,
    }
}

/// Bookmark lama dikanonisasi host IDN-nya, lalu ganda
/// unicode lawan xn-- untuk URL kanonis yang sama
/// digabung ke posisi paling awal supaya susunan user
/// tidak berubah. Judul kosong di posisi awal diisi
/// judul non-kosong dari gandanya; judul non-kosong
/// tidak pernah ditimpa. Ganda persis yang dua-duanya
/// sudah kanonis tidak digabung: itu entri tersimpan
/// pengguna, termasuk dobel yang muncul sesudah kata
/// sandi alamat lama dibersihkan (pangu), dan muat
/// berikutnya tidak boleh menghapusnya diam-diam.
fn canonicalize_loaded_bookmarks(bookmarks: Vec<Bookmark>) -> Vec<Bookmark> {
    let mut out: Vec<(Bookmark, bool)> = Vec::with_capacity(bookmarks.len());
    for mut bookmark in bookmarks {
        let canonical = canonicalize_stored_url(&bookmark.url);
        let changed = canonical != bookmark.url;
        bookmark.url = canonical;
        let key = bookmark_dedupe_key(&bookmark.url);
        if let Some((kept, kept_changed)) = out
            .iter_mut()
            .find(|(b, _)| bookmark_dedupe_key(&b.url) == key)
            .filter(|(_, kept_changed)| *kept_changed || changed)
        {
            if kept.title.trim().is_empty() && !bookmark.title.trim().is_empty() {
                kept.title = bookmark.title;
            }
            *kept_changed = true;
            continue;
        }
        out.push((bookmark, changed));
    }
    out.into_iter().map(|(bookmark, _)| bookmark).collect()
}

/// Riwayat lama dikanonisasi host IDN-nya, lalu kunjungan
/// berurutan unicode lawan xn-- ke URL kanonis yang sama
/// digabung (judul non-kosong terakhir menang, waktu
/// kunjungan terakhir dipakai). Kunjungan yang terpisah
/// entri lain tetap entri sendiri, dan kunjungan
/// berurutan yang dua-duanya sudah kanonis juga tetap
/// dua catatan, termasuk yang jadi sama sesudah kata
/// sandi alamat lama dibersihkan (pangu).
fn canonicalize_loaded_history(history: Vec<HistoryEntry>) -> Vec<HistoryEntry> {
    let mut out: Vec<(HistoryEntry, bool)> = Vec::with_capacity(history.len());
    for mut entry in history {
        let canonical = canonicalize_stored_url(&entry.url);
        let changed = canonical != entry.url;
        entry.url = canonical;
        if let Some((last, last_changed)) = out
            .last_mut()
            .filter(|(h, last_changed)| {
                h.url == entry.url && (*last_changed || changed)
            })
        {
            if !entry.title.trim().is_empty() {
                last.title = entry.title;
            }
            last.at_unix = last.at_unix.max(entry.at_unix);
            *last_changed = true;
            continue;
        }
        out.push((entry, changed));
    }
    out.into_iter().map(|(entry, _)| entry).collect()
}

/// Alamat tanpa awalan skema http/https, buat judul
/// cadangan bookmark semua tab yang memang menyimpan
/// bentuk itu.
fn strip_http_scheme(url: &str) -> Option<&str> {
    let lower = url.get(..8).unwrap_or("");
    if lower.eq_ignore_ascii_case("https://") {
        Some(&url[8..])
    } else if url
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
    {
        Some(&url[7..])
    } else {
        None
    }
}

/// Judul yang persis salinan alamat lama (judul
/// cadangan saat judul halaman kosong, atau bentuk
/// tanpa skemanya) ikut dibersihkan, supaya kata
/// sandi tidak tertinggal di field judul berkas yang
/// sama. Judul pilihan pengguna yang bukan salinan
/// persis alamatnya tidak disentuh.
fn cleaned_title_copy(title: &str, old_url: &str, clean_url: &str) -> Option<String> {
    if title == old_url {
        return Some(clean_url.to_string());
    }
    if let Some(rest) = strip_http_scheme(old_url) {
        if title == rest {
            return Some(
                strip_http_scheme(clean_url)
                    .unwrap_or(clean_url)
                    .to_string(),
            );
        }
    }
    // Judul salinan bentuk mentah sebelum kanonisasi
    // host IDN: hanya diterima bila hasil bersihnya
    // persis alamat bersih entri ini.
    let (clean_title, _) = clean_stored_url_password(title);
    if clean_title != title && canonicalize_stored_url(&clean_title) == clean_url {
        return Some(clean_url.to_string());
    }
    None
}

/// Bersihkan kata sandi dari alamat satu entri di
/// tempat: entri tidak dihapus/digabung/ditata ulang
/// (pangu), urutan dan field lain persis. Mengembali-
/// kan (berubah, kata sandi tidak kosong dibuang).
fn clean_entry_password(title: &mut String, url: &mut String) -> (bool, bool) {
    let (cleaned, password_removed) = clean_stored_url_password(url);
    let (cleaned, sensitive_removed) = strip_sensitive_params(&cleaned);
    let cleaned = std::borrow::Cow::Owned(cleaned);
    let password_removed = password_removed || sensitive_removed > 0;
    if cleaned == *url {
        return (false, false);
    }
    let cleaned = cleaned.into_owned();
    if let Some(new_title) = cleaned_title_copy(title, url, &cleaned) {
        *title = new_title;
    }
    *url = cleaned;
    (true, password_removed)
}

/// Salinan alamat+judul yang mau disimpan dari alamat
/// yang sedang dibuka: kata sandi dibuang dari
/// salinannya saja, alamat aslinya tidak diubah, dan
/// judul salinan persis alamat ikut bersih.
fn clean_stored_copy(title: &str, url: &str) -> (String, String) {
    let (cleaned, _) = clean_stored_url_password(url);
    let (cleaned, _) = strip_sensitive_params(&cleaned);
    let title = cleaned_title_copy(title, url, &cleaned)
        .unwrap_or_else(|| title.to_string());
    (title, cleaned)
}

fn clean_bookmark_passwords(bookmarks: &mut [Bookmark]) -> (bool, bool) {
    let (mut changed, mut removed) = (false, false);
    for bookmark in bookmarks {
        let (c, r) = clean_entry_password(&mut bookmark.title, &mut bookmark.url);
        changed |= c;
        removed |= r;
    }
    (changed, removed)
}

fn clean_history_passwords(history: &mut [HistoryEntry]) -> (bool, bool) {
    let (mut changed, mut removed) = (false, false);
    for entry in history {
        let (c, r) = clean_entry_password(&mut entry.title, &mut entry.url);
        changed |= c;
        removed |= r;
    }
    (changed, removed)
}

fn clean_session_passwords(session: &mut Session) -> (bool, bool) {
    let (mut changed, mut removed) = (false, false);
    for tab in &mut session.tabs {
        let (c, r) = clean_entry_password(&mut tab.title, &mut tab.url);
        changed |= c;
        removed |= r;
    }
    (changed, removed)
}

/// Berkas data rusak (tidak bisa diparse, tidak kosong):
/// pindahkan ke nama karantina bertanggal supaya simpan
/// berikutnya tidak menimpanya permanen. Isi lama utuh
/// buat diselamatkan manual. True bila berhasil dipindah.
fn quarantine_corrupt_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let stem = name.strip_suffix(".json").unwrap_or(name);
    for n in 0..100u64 {
        let cand = path.with_file_name(format!("{stem}.corrupt-{}-{n}.json", now_unix()));
        if !cand.exists() {
            if std::fs::rename(path, &cand).is_err() { return false; }
            let _ = migrate_profile_file(&cand);
            return true;
        }
    }
    false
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
        let loaded = load_session(&dir);
        let (mut session, from_backup, corrupt) =
            (loaded.session, loaded.from_backup, loaded.corrupt);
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
        // Kata sandi plaintext di alamat tersimpan lama
        // dibersihkan saat profil dimuat, sesudah
        // kanonisasi/dedupe IDN di atas supaya entri yang
        // hanya beda kata sandi tetap dobel, tidak
        // digabung atau dihapus (pangu). Hanya kata
        // sandi yang dibuang, nama pengguna dipertahankan
        // (hermod); entri, tab, urutan, judul, waktu, dan
        // keadaan tab dipertahankan. Saran alamat turunan
        // membaca daftar yang sama jadi ikut bersih, dan
        // unduhan tidak menyimpan alamat ke disk (hanya
        // memori sesi) jadi tidak ada salinan unduhan
        // lama yang dibersihkan. Alamat tab yang sedang
        // dibuka tidak diubah di sini: belum ada tab yang
        // dibuka saat muat, dan jalur simpan sesudahnya
        // membersihkan salinannya saja.
        // Berkas ditulis ulang hanya bila pembersihan
        // benar-benar mengubahnya, atomik, tanpa cadangan
        // berisi kata sandi lama, dan hanya bila isinya
        // masih persis seperti saat dibaca (skadi).
        // Gagal menulis: versi bersih tetap di memori,
        // berkas lama utuh, tidak ada klaim selesai, dan
        // muat berikutnya mencoba lagi.
        // Karantina sesi rusak dan berkas utama rusak
        // sudah disanitasi load_session di atas; hasil
        // dan kegagalannya ikut akuntansi yang sama.
        let mut blocked = loaded.blocked.clone();
        let mut passwords_removed = loaded.password_removed;
        let mut rewrites_ok = loaded.rewrites_ok;
        let (session_changed, session_removed) = clean_session_passwords(&mut session);
        passwords_removed |= session_removed;
        if session_changed {
            // Sesi dari cadangan menulis ulang berkas
            // cadangannya; sesi utama menulis ulang
            // session.json.
            let (path, original) = if from_backup {
                (dir.join(SESSION_BACKUP), loaded.backup_raw.as_deref())
            } else {
                (dir.join("session.json"), loaded.primary_raw.as_deref())
            };
            rewrites_ok &= rewrite_json_if_unchanged(&path, original, &session);
        }
        if !from_backup {
            // Cadangan sesi lama ikut dibersihkan walau
            // sesi utama yang dipakai, supaya kata sandi
            // tidak tertinggal di salinan cadangan dan
            // tidak kembali saat cadangan dipakai.
            // Cadangan rusak tidak bisa diparse dan
            // dibiarkan apa adanya.
            if let Some(backup) = loaded
                .backup_plain
                .as_deref()
                .and_then(|t| serde_json::from_str::<Session>(t).ok())
            {
                let mut backup = backup;
                for tab in &mut backup.tabs {
                    tab.url = canonicalize_stored_url(&tab.url);
                }
                let (backup_changed, backup_removed) =
                    clean_session_passwords(&mut backup);
                passwords_removed |= backup_removed;
                if backup_changed {
                    rewrites_ok &= rewrite_json_if_unchanged(
                        &dir.join(SESSION_BACKUP),
                        loaded.backup_raw.as_deref(),
                        &backup,
                    );
                }
            }
        }
        let bookmarks_read = read_profile(&dir.join("bookmarks.json"));
        let bookmarks_raw = bookmarks_read.raw;
        let bookmarks_text = bookmarks_read.plain;
        let bookmarks_parsed = bookmarks_text
            .as_deref()
            .and_then(|t| serde_json::from_str(t).ok());
        if bookmarks_read.decrypt_failed
            || (bookmarks_parsed.is_none()
                && (bookmarks_text.as_deref().is_some_and(|t| !t.trim().is_empty())
                    || (bookmarks_raw.is_none() && dir.join("bookmarks.json").exists())))
        {
            // Envelope DPAPI gagal dibuka / berkas tidak
            // terbaca wajib dikarantina: tanpa ini simpan
            // berikutnya menimpa data lama permanen.
            if !quarantine_corrupt_file(&dir.join("bookmarks.json")) { blocked.push("bookmarks.json".to_string()); }
        }
        let mut bookmarks =
            canonicalize_loaded_bookmarks(bookmarks_parsed.unwrap_or_default());
        let (bookmarks_changed, bookmarks_removed) =
            clean_bookmark_passwords(&mut bookmarks);
        passwords_removed |= bookmarks_removed;
        if bookmarks_changed {
            rewrites_ok &= rewrite_json_if_unchanged(
                &dir.join("bookmarks.json"),
                bookmarks_raw.as_deref(),
                &bookmarks,
            );
        }
        let history_read = read_profile(&dir.join("history.json"));
        let history_raw = history_read.raw;
        let history_text = history_read.plain;
        let history_parsed = history_text
            .as_deref()
            .and_then(|t| serde_json::from_str(t).ok());
        if history_read.decrypt_failed
            || (history_parsed.is_none()
                && (history_text.as_deref().is_some_and(|t| !t.trim().is_empty())
                    || (history_raw.is_none() && dir.join("history.json").exists())))
        {
            if !quarantine_corrupt_file(&dir.join("history.json")) { blocked.push("history.json".to_string()); }
        }
        let mut history = canonicalize_loaded_history(history_parsed.unwrap_or_default());
        let (history_changed, history_removed) = clean_history_passwords(&mut history);
        passwords_removed |= history_removed;
        if history_changed {
            rewrites_ok &= rewrite_json_if_unchanged(
                &dir.join("history.json"),
                history_raw.as_deref(),
                &history,
            );
        }
        // Daftar bacaan: entri berkredensial lama
        // dipertahankan bersih tanpa userinfo dan
        // berkasnya ditulis ulang hanya bila
        // pembersihan mengubah isinya (bragi), dengan
        // cek generasi + verifikasi yang sama (eir).
        // Gagal menulis atau berkas tidak terbaca
        // berarti tidak ada klaim selesai dan muat
        // berikutnya mencoba lagi; pemberitahuan satu
        // kali hanya bila kata sandi benar-benar
        // dibuang dan semua berkas berubah tertulis
        // (uzume).
        let reading_path = dir.join("reading-list.json");
        let loaded_reading = load_reading_list(&reading_path);
        passwords_removed |= loaded_reading.password_removed;
        if loaded_reading.blocked {
            rewrites_ok = false;
            if reading_path.exists() && !quarantine_corrupt_file(&reading_path) { blocked.push("reading-list.json".to_string()); }
        }
        if let Some(rewrite) = &loaded_reading.rewrite {
            rewrites_ok &= rewrite_text_if_unchanged(
                &reading_path,
                loaded_reading.original.as_deref(),
                rewrite,
            );
        }
        let reading_list = loaded_reading.entries;
        let last_backup_unix = now;
        // parse_settings toleran per entri site_zoom rusak
        // (termasuk token NaN/Infinity), bukan default se-file.
        let settings_read = read_profile(&dir.join("settings.json"));
        if settings_read.decrypt_failed && !quarantine_corrupt_file(&dir.join("settings.json")) { blocked.push("settings.json".to_string()); }
        // Pertama jalan (belum ada settings.json): bahasa UI
        // ikut locale Windows. Pilihan manual tersimpan di
        // berkas selalu menang karena jalur ini tidak jalan.
        let settings = match settings_read.plain {
            Some(t) => parse_settings(&t),
            None => Settings {
                lang: ui_lang_from_locale(&system_locale()).into(),
                ..Settings::default()
            },
        };
        for name in ["settings.json","bookmarks.json","history.json","reading-list.json","session.json",SESSION_BACKUP,SESSION_CORRUPT] {
            if dir.join(name).exists() && !migrate_profile_file(&dir.join(name)) {
                rewrites_ok = false;
            }
        }
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name(); let name = name.to_string_lossy();
                if name.contains(".corrupt-") && name.ends_with(".json") && !migrate_profile_file(&entry.path()) { rewrites_ok = false; }
            }
        }
        Self {
            settings,
            bookmarks,
            history,
            reading_list,
            session,
            startup: StartupInfo {
                crashed,
                from_backup,
                corrupt,
                passwords_cleaned: passwords_removed && rewrites_ok,
                quarantine_failed: !blocked.is_empty(),
            },
            last_backup_unix,
            blocked,
            dir,
        }
    }

    pub fn save_settings(&self) -> bool {
        if self.blocked.iter().any(|b| b == "settings.json") { return false; }
        write_json(&self.dir.join("settings.json"), &self.settings)
    }
    pub fn save_bookmarks(&self) -> bool {
        if self.blocked.iter().any(|b| b == "bookmarks.json") { return false; }
        write_json(&self.dir.join("bookmarks.json"), &self.bookmarks)
    }
    pub fn save_history(&self) -> bool {
        if self.blocked.iter().any(|b| b == "history.json") { return false; }
        write_json(&self.dir.join("history.json"), &self.history)
    }
    pub fn save_reading_list(&self) -> bool {
        if self.blocked.iter().any(|b| b == "reading-list.json") { return false; }
        write_json(&self.dir.join("reading-list.json"), &self.reading_list)
    }
    pub fn save_session(&mut self) -> bool {
        self.save_session_at(now_unix(), false)
    }

    /// Tutup bersih: simpan sesi (cadangan diputar paksa bila
    /// berubah), lalu tandai penanda clean dan hapus. Hapus
    /// gagal tapi tanda clean ada berarti start berikutnya
    /// bersih dan hapusnya diulang, bukan crash palsu.
    pub fn save_session_clean(&mut self) -> bool {
        let ok = self.save_session_at(now_unix(), true);
        self.mark_clean_shutdown();
        ok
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

    fn save_session_at(&mut self, now: u64, force_backup: bool) -> bool {
        if self.dir.as_os_str().is_empty() {
            return true;
        }
        if self.blocked.iter().any(|b| b == "session.json") {
            return false;
        }
        // Salinan sesi yang disimpan dibersihkan kata
        // sandinya (hermod): alamat tab yang sedang
        // dibuka tidak diubah, tetapi session.json dan
        // cadangannya tidak pernah menerima kata sandi
        // plaintext lagi sesudah pembersihan saat muat.
        let mut session = self.session.clone();
        clean_session_passwords(&mut session);
        let Ok(text) = serde_json::to_string_pretty(&session) else {
            return false;
        };
        // Utama ditulis atomik dulu; cadangan hanya diputar
        // dari isi utama sah yang baru tertulis itu, bila
        // isinya berubah dari cadangan sekarang dan jeda
        // 5 menit lewat (atau tutup bersih). Bukan tiap
        // save_session, jadi disk dan RAM tetap hemat dan
        // tidak ada proses/renderer baru.
        if !write_profile_text_atomic(&self.dir.join("session.json"), &text) {
            return false;
        }
        let backup = self.dir.join(SESSION_BACKUP);
        let changed = read_profile(&backup).plain.as_deref() != Some(text.as_str());
        if !self.blocked.iter().any(|b| b == SESSION_BACKUP)
            && should_rotate_backup(now, self.last_backup_unix, changed, force_backup)
            && write_profile_text_atomic(&backup, &text)
        {
            self.last_backup_unix = now;
        }
        true
    }

    pub fn add_history(&mut self, title: &str, url: &str, at_unix: u64) {
        if url.starts_with("hampa:") || url.starts_with("about:") || url.starts_with("data:") {
            return;
        }
        // Host IDN selalu tersimpan kanonis xn--, apa pun
        // bentuk yang dilaporkan pemanggil, dan kata
        // sandi alamat yang dibuka tidak ikut tersimpan.
        let canonical = canonicalize_stored_url(url);
        let (title, url) = clean_stored_copy(title, &canonical);
        if self.history.last().map(|h| h.url.as_str()) == Some(url.as_str()) {
            if let Some(last) = self.history.last_mut() {
                if !title.is_empty() {
                    last.title = title;
                }
                last.at_unix = at_unix;
            }
            return;
        }
        self.history.push(HistoryEntry {
            title: if title.is_empty() { url.clone() } else { title },
            url,
            at_unix,
        });
        if self.history.len() > 500 {
            let drop = self.history.len() - 500;
            self.history.drain(..drop);
        }
    }

    /// Toggle bookmark, true bila sekarang ter-bookmark.
    /// Alamat tab yang dibuka boleh berkredensial;
    /// bookmark tersimpannya bersih kata sandi, dan
    /// toggle dari alamat berkredensial yang sama tetap
    /// menemukan bookmark bersihnya buat dihapus.
    pub fn toggle_bookmark(&mut self, title: &str, url: &str) -> bool {
        let canonical = canonicalize_stored_url(url);
        let (title, url) = clean_stored_copy(title, &canonical);
        if let Some(pos) = self.bookmarks.iter().position(|b| b.url == url) {
            self.bookmarks.remove(pos);
            false
        } else {
            self.bookmarks.push(Bookmark {
                title: if title.is_empty() { url.clone() } else { title },
                url,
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
            // Salinan tersimpan bersih kata sandi; tab
            // aslinya tidak diubah.
            let (title, url) = clean_stored_copy(title, url);
            if self.bookmarks.len() >= 1000
                || !(url.starts_with("https://") || url.starts_with("http://"))
                || self.bookmarks.iter().any(|b| bookmark_dedupe_key(&b.url) == bookmark_dedupe_key(&url))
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
                    title
                },
                url,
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
            // jadi tidak menggandakan bookmark yang sama,
            // dan kata sandi dari berkas impor tidak ikut
            // tersimpan.
            let canonical = canonicalize_stored_url(&url);
            let (title, url) = clean_stored_copy(&title, &canonical);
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
    pub fn clear_history(&mut self) -> Option<usize> {
        let n = self.history.len();
        let old = std::mem::take(&mut self.history);
        if !self.dir.as_os_str().is_empty() && !self.save_history() {
            self.history = old;
            return None;
        }
        Some(n)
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
        // Bookmark tersimpan bersih kata sandi, jadi
        // alamat tab berkredensial dicocokkan bentuk
        // bersihnya.
        let canonical = canonicalize_stored_url(url);
        let (_, url) = clean_stored_copy("", &canonical);
        self.bookmarks.iter().any(|b| b.url == url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_profil_base64_dan_plaintext_lama() {
        for data in [&b"a"[..], b"ab", b"abc", b"abcd", &[0u8, 255, 16, 99]] {
            assert_eq!(base64_decode(&base64_encode(data)).unwrap(), data);
        }
        assert_eq!(base64_decode(""), None);
        assert_eq!(base64_decode("bukan base64!"), None);
        assert_eq!(decode_profile_text("[{\"title\":\"A\"}]").as_deref(), Some("[{\"title\":\"A\"}]"));
        assert!(!is_profile_envelope("[{\"title\":\"A\"}]"));
        assert_eq!(decode_profile_text("{\"hampa_dpapi_v1\":\"!!!\"}"), None);
        assert!(is_profile_envelope("{\"hampa_dpapi_v1\":\"YQ==\"}"));
    }

    #[cfg(windows)]
    #[test]
    fn envelope_profil_dpapi_bolak_balik_tanpa_plaintext() {
        let plain = "[{\"title\":\"Rahasia\",\"url\":\"https://contoh.id/\"}]";
        let encoded = encode_profile_text(plain).unwrap();
        assert!(is_profile_envelope(&encoded));
        assert!(!encoded.contains("Rahasia") && !encoded.contains("contoh.id"));
        assert_eq!(decode_profile_text(&encoded).as_deref(), Some(plain));
    }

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
        assert_eq!(s.clear_history(), Some(2));
        assert!(s.history.is_empty());
        assert_eq!(s.bookmarks.len(), 1);
        // file riwayat di disk ikut kosong, bukan cuma di memori
        let muat = Store::load(dir.clone());
        assert!(muat.history.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn berkas_rusak_dikarantina_bukan_ditimpa() {
        let dir = std::env::temp_dir().join(format!("hampa-corrupt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("bookmarks.json"), "{rusak").unwrap();
        std::fs::write(dir.join("history.json"), "bukan json").unwrap();
        let mut s = Store::load(dir.clone());
        assert!(s.bookmarks.is_empty() && s.history.is_empty());
        let names: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        let karantina: Vec<&String> = names.iter().filter(|n| n.contains(".corrupt-")).collect();
        assert_eq!(karantina.len(), 2, "{names:?}");
        // Simpan berikutnya tidak menimpa karantina.
        s.toggle_bookmark("A", "https://a.com");
        assert!(s.save_bookmarks());
        for n in &karantina {
            assert!(dir.join(n).exists(), "{n}");
        }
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
        // Entri berkredensial tidak dibuang utuh:
        // userinfo-nya dibuang, entrinya tetap ada
        // bersih dan berkasnya ditulis ulang, jadi
        // kata sandinya tidak menetap di disk.
        assert_eq!(s.reading_list.len(), 3);
        assert_eq!(s.reading_list[0].title, "Sah");
        assert!(s.reading_list[0].read);
        assert_eq!(s.reading_list[1].title, "Kredensial");
        assert_eq!(s.reading_list[1].url, "https://sah.example/b");
        assert_eq!(s.reading_list[1].added_unix, 7);
        assert_eq!(s.reading_list[2].title, "tanpa-judul.example");
        assert_eq!(s.reading_list[2].added_unix, 0);
        assert!(!s.reading_list[2].read);
        assert!(s.startup.passwords_cleaned);
        let berkas = isi_berkas(&dir.join("reading-list.json"));
        assert!(!berkas.contains("u:p@"), "{berkas}");
        assert!(!berkas.contains("javascript:"), "{berkas}");
        // Berkas bukan daftar sama sekali: kosong, tidak crash.
        std::fs::write(dir.join("reading-list.json"), "{rusak").unwrap();
        assert!(Store::load(dir.clone()).reading_list.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn daftar_bacaan_kredensial_dibersihkan_di_disk_sekali() {
        let dir = dir_tes("bacaan-bersih-disk");
        // Kata sandi, nama pengguna saja, judul salinan
        // persis alamat, judul memuat alamat
        // berkredensial, duplikat sesudah dibersihkan,
        // dan entri normal: yang berkredensial tetap
        // ada tanpa userinfo sama sekali (daftar ini
        // tidak pernah menyimpan userinfo), duplikat
        // bersih digabung satu, urutan/status utuh.
        std::fs::write(
            dir.join("reading-list.json"),
            r#"[
              {"title":"Sandi","url":"https://nama:sandi-sentinel@contoh.id/a","added_unix":10,"read":true},
              {"title":"Nama saja","url":"https://nama@lain.id/b","added_unix":9,"read":false},
              {"title":"https://nama:sandi-judul@judul.id/c","url":"https://nama:sandi-judul@judul.id/c","added_unix":8,"read":false},
              {"title":"Lihat https://nama:sandi-teks@teks.id/d ya","url":"https://teks.id/d","added_unix":7,"read":false},
              {"title":"Dobel bersih","url":"https://nama:sandi-dobel@contoh.id/a","added_unix":6,"read":false},
              {"title":"Normal","url":"https://normal.id/e?next=a:b@c","added_unix":5,"read":false}
            ]"#,
        )
        .unwrap();
        let s = Store::load(dir.clone());
        assert!(s.startup.passwords_cleaned);
        assert_eq!(
            startup_notice(s.startup, 0, "id"),
            Some("Kata sandi tersimpan dibersihkan")
        );
        let urls: Vec<&str> = s.reading_list.iter().map(|e| e.url.as_str()).collect();
        assert_eq!(
            urls,
            [
                "https://contoh.id/a",
                "https://lain.id/b",
                "https://judul.id/c",
                "https://teks.id/d",
                "https://normal.id/e?next=a:b@c",
            ]
        );
        assert!(s.reading_list[0].read);
        assert_eq!(s.reading_list[0].added_unix, 10);
        assert_eq!(s.reading_list[2].title, "https://judul.id/c");
        assert_eq!(s.reading_list[3].title, "Lihat https://nama@teks.id/d ya");
        let berkas = std::fs::read(dir.join("reading-list.json")).unwrap();
        let teks = String::from_utf8(berkas.clone()).unwrap();
        assert!(!teks.contains("sandi-"), "{teks}");
        assert!(!teks.contains("nama@contoh"), "{teks}");
        // Tidak ada sisa berkas sementara/kunci.
        for entri in std::fs::read_dir(&dir).unwrap() {
            let nama = entri.unwrap().file_name().to_string_lossy().into_owned();
            assert!(
                !nama.contains("hampa-tmp") && !nama.contains("hampa-lock"),
                "{nama}"
            );
        }
        // Muat kedua: bersih, tanpa pemberitahuan, dan
        // berkas tidak ditulis ulang (bragi/uzume).
        let lagi = Store::load(dir.clone());
        assert!(!lagi.startup.passwords_cleaned);
        assert_eq!(lagi.reading_list, s.reading_list);
        assert_eq!(
            std::fs::read(dir.join("reading-list.json")).unwrap(),
            berkas
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn daftar_bacaan_bersih_dan_nama_saja_tidak_diklaim_sandi() {
        let dir = dir_tes("bacaan-nama-saja");
        // Berkas bersih bentuk ringkas: tidak ditulis
        // ulang sama sekali.
        let ringkas =
            r#"[{"title":"Tetap","url":"https://tetap.id/","added_unix":1,"read":false}]"#;
        std::fs::write(dir.join("reading-list.json"), ringkas).unwrap();
        let s = Store::load(dir.clone());
        assert!(!s.startup.passwords_cleaned);
        assert_eq!(isi_berkas(&dir.join("reading-list.json")), ringkas);
        // Nama pengguna saja: userinfo dibuang dan
        // berkas ditulis ulang, tetapi bukan
        // pemberitahuan kata sandi.
        std::fs::write(
            dir.join("reading-list.json"),
            r#"[{"title":"Nama","url":"https://nama@contoh.id/","added_unix":2,"read":false}]"#,
        )
        .unwrap();
        let s = Store::load(dir.clone());
        assert!(!s.startup.passwords_cleaned);
        assert_eq!(s.reading_list[0].url, "https://contoh.id/");
        assert!(
            !isi_berkas(&dir.join("reading-list.json")).contains("nama@")
        );
        // Berkas rusak bukan daftar: pola kredensial
        // dibersihkan di tempat, tanpa entri karangan.
        std::fs::write(
            dir.join("reading-list.json"),
            "{\"url\":\"https://nama:sandi-rusak@rusak.id/x\"",
        )
        .unwrap();
        let s = Store::load(dir.clone());
        assert!(s.reading_list.is_empty());
        assert!(s.startup.passwords_cleaned);
        let berkas = isi_berkas(&dir.join("reading-list.json"));
        assert!(!berkas.contains("sandi-rusak"), "{berkas}");
        assert!(berkas.contains("https://rusak.id/x"), "{berkas}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn daftar_bacaan_gagal_tulis_tidak_diklaim_dan_dicoba_lagi() {
        let dir = dir_tes("bacaan-gagal-tulis");
        std::fs::write(
            dir.join("reading-list.json"),
            r#"[{"title":"Sandi","url":"https://nama:sandi-kunci@contoh.id/","added_unix":1,"read":false}]"#,
        )
        .unwrap();
        // Kunci berkas dipegang instans lain: tulis
        // ulang ditunda, versi bersih dipakai di
        // memori, tidak ada klaim selesai, berkas lama
        // utuh apa adanya.
        std::fs::write(dir.join("reading-list.json.hampa-lock"), "999999\n").unwrap();
        let s = Store::load(dir.clone());
        assert_eq!(s.reading_list[0].url, "https://contoh.id/");
        assert!(!s.startup.passwords_cleaned);
        assert!(
            std::fs::read_to_string(dir.join("reading-list.json"))
                .unwrap()
                .contains("sandi-kunci")
        );
        // Kunci lepas: muat berikutnya membersihkan
        // disk dan baru saat itu memberi tahu.
        std::fs::remove_file(dir.join("reading-list.json.hampa-lock")).unwrap();
        let lagi = Store::load(dir.clone());
        assert!(lagi.startup.passwords_cleaned);
        assert!(
            !std::fs::read_to_string(dir.join("reading-list.json"))
                .unwrap()
                .contains("sandi-kunci")
        );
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

    /// Isi berkas profil sesudah envelope DPAPI dibuka;
    /// di luar Windows envelope tidak ada, isi apa adanya.
    fn isi_berkas(path: &std::path::Path) -> String {
        let raw = std::fs::read_to_string(path).unwrap();
        decode_profile_text(&raw).unwrap_or(raw)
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
        let crash_cadangan =
            StartupInfo { crashed: true, from_backup: true, ..Default::default() };
        assert_eq!(
            startup_notice(crash_cadangan, 2, "id"),
            Some("Crash: sesi dari cadangan")
        );
        let rusak = StartupInfo { crashed: true, corrupt: true, ..Default::default() };
        assert_eq!(startup_notice(rusak, 0, "id"), Some("Berkas sesi rusak"));
        // Pembersihan kata sandi diberitahukan satu kali
        // hanya bila benar-benar terjadi, tanpa alamat,
        // nama pengguna, atau jumlahnya; gabung dengan
        // kabar sesi bila bersamaan.
        let dibersihkan =
            StartupInfo { passwords_cleaned: true, ..Default::default() };
        assert_eq!(
            startup_notice(dibersihkan, 3, "id"),
            Some("Kata sandi tersimpan dibersihkan")
        );
        assert_eq!(
            startup_notice(dibersihkan, 3, "en"),
            Some("Saved-address passwords removed")
        );
        let crash_dibersihkan = StartupInfo {
            crashed: true,
            passwords_cleaned: true,
            ..Default::default()
        };
        assert_eq!(
            startup_notice(crash_dibersihkan, 2, "id"),
            Some("Sesi dipulihkan; sandi dibersihkan")
        );
    }

    #[test]
    fn muat_profil_membersihkan_kata_sandi_tersimpan_lama() {
        use crate::logic::address_suggestions;
        let dir = dir_tes("bersihkan-sandi");
        // Dua bookmark hanya beda kata sandi: sesudah
        // dibersihkan jadi sama dan tetap dobel (pangu),
        // judul salinan alamat ikut bersih, hanya nama
        // dan kata sandi kosong dipertahankan bentuk
        // bersihnya, alamat rusak jadi penanda.
        std::fs::write(
            dir.join("bookmarks.json"),
            r#"[
              {"title":"Satu","url":"https://nama:sandi-satu@contoh.id/"},
              {"title":"Dua","url":"https://nama:sandi-dua@contoh.id/"},
              {"title":"https://nama:sandi-tiga@lain.id/","url":"https://nama:sandi-tiga@lain.id/"},
              {"title":"Tetap","url":"https://nama@tetap.id/"},
              {"title":"Kosong","url":"https://nama:@kosong.id/"},
              {"title":"Rusak","url":"nama:sandi-rusak@rusak.id"}
            ]"#,
        )
        .unwrap();
        // Riwayat berurutan yang jadi sama sesudah
        // dibersihkan tetap dua kejadian.
        std::fs::write(
            dir.join("history.json"),
            r#"[
              {"title":"A","url":"https://nama:sandi-a@contoh.id/","at_unix":10},
              {"title":"B","url":"https://nama:sandi-b@contoh.id/","at_unix":20},
              {"title":"https://nama:sandi-c@lain.id/","url":"https://nama:sandi-c@lain.id/","at_unix":30}
            ]"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("session.json"),
            r#"{"tabs":[
              {"title":"Tab Satu","url":"https://nama:sandi-tab@contoh.id/","pinned":true,"muted":true},
              {"title":"Tab Dua","url":"https://nama:sandi-tab2@contoh.id/","group":"Grup 1"}
            ],"active":1,"collapsed_groups":["Grup 1"]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join(SESSION_BACKUP),
            r#"{"tabs":[{"title":"Cadangan","url":"https://nama:sandi-cadangan@cadangan.id/"}],"active":0}"#,
        )
        .unwrap();

        let s = Store::load(dir.clone());
        assert!(s.startup.passwords_cleaned);
        assert_eq!(
            startup_notice(s.startup, s.session.tabs.len(), "id"),
            Some("Kata sandi tersimpan dibersihkan")
        );
        let bookmark_urls: Vec<&str> =
            s.bookmarks.iter().map(|b| b.url.as_str()).collect();
        assert_eq!(
            bookmark_urls,
            [
                "https://nama@contoh.id/",
                "https://nama@contoh.id/",
                "https://nama@lain.id/",
                "https://nama@tetap.id/",
                "https://nama@kosong.id/",
                "hampa:redacted-address",
            ]
        );
        assert_eq!(s.bookmarks[2].title, "https://nama@lain.id/");
        assert_eq!(s.history.len(), 3);
        assert_eq!(s.history[0].url, "https://nama@contoh.id/");
        assert_eq!(s.history[1].url, "https://nama@contoh.id/");
        assert_eq!(s.history[0].at_unix, 10);
        assert_eq!(s.history[1].at_unix, 20);
        assert_eq!(s.history[2].title, "https://nama@lain.id/");
        // Tab sesi tetap ada urutan/keadaannya, alamat
        // simpannya bersih, tab aktif sama.
        assert_eq!(s.session.tabs.len(), 2);
        assert_eq!(s.session.tabs[0].url, "https://nama@contoh.id/");
        assert_eq!(s.session.tabs[1].url, "https://nama@contoh.id/");
        assert!(s.session.tabs[0].pinned);
        assert!(s.session.tabs[0].muted);
        assert_eq!(s.session.tabs[1].group.as_deref(), Some("Grup 1"));
        assert_eq!(s.session.active, 1);
        // Tidak ada sisa kata sandi di berkas profil
        // termasuk cadangan sesi, dan saran alamat
        // turunan ikut bersih.
        for berkas in ["bookmarks.json", "history.json", "session.json", SESSION_BACKUP] {
            let isi = isi_berkas(&dir.join(berkas));
            assert!(!isi.contains("sandi-"), "{berkas}: {isi}");
        }
        let bookmark_refs: Vec<(&str, &str)> =
            s.bookmarks.iter().map(|b| (b.title.as_str(), b.url.as_str())).collect();
        let history_refs: Vec<(&str, &str, u64)> = s
            .history
            .iter()
            .map(|h| (h.title.as_str(), h.url.as_str(), h.at_unix))
            .collect();
        let saran = address_suggestions("contoh", &bookmark_refs, &history_refs, 8);
        assert!(!saran.is_empty());
        assert!(saran.iter().all(|x| !x.url.contains("sandi-")));

        // Muat kedua: tidak ada kata sandi lagi, tidak
        // ada pemberitahuan, berkas tidak ditulis ulang.
        let sebelum: Vec<Vec<u8>> = ["bookmarks.json", "history.json", "session.json", SESSION_BACKUP]
            .iter()
            .map(|b| std::fs::read(dir.join(b)).unwrap())
            .collect();
        let lagi = Store::load(dir.clone());
        assert!(!lagi.startup.passwords_cleaned);
        assert_eq!(lagi.bookmarks, s.bookmarks);
        assert_eq!(lagi.history, s.history);
        assert_eq!(lagi.session, s.session);
        let sesudah: Vec<Vec<u8>> = ["bookmarks.json", "history.json", "session.json", SESSION_BACKUP]
            .iter()
            .map(|b| std::fs::read(dir.join(b)).unwrap())
            .collect();
        assert_eq!(sesudah, sebelum);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn berkas_tanpa_kata_sandi_tidak_ditulis_ulang() {
        let dir = dir_tes("tanpa-sandi");
        // Bentuk ringkas hasil edit tangan: muat tanpa
        // pembersihan tidak menulis ulang berkasnya.
        let bookmark_ringkas = r#"[{"title":"Tetap","url":"https://nama@tetap.id/"}]"#;
        std::fs::write(dir.join("bookmarks.json"), bookmark_ringkas).unwrap();
        // Kata sandi kosong saja: berkas berubah dan
        // ditulis ulang, tetapi bukan pemberitahuan
        // kata sandi dibersihkan.
        std::fs::write(
            dir.join("history.json"),
            r#"[{"title":"Kosong","url":"https://nama:@kosong.id/","at_unix":1}]"#,
        )
        .unwrap();
        let s = Store::load(dir.clone());
        assert!(!s.startup.passwords_cleaned);
        assert_eq!(
            isi_berkas(&dir.join("bookmarks.json")),
            bookmark_ringkas
        );
        assert_eq!(s.history[0].url, "https://nama@kosong.id/");
        assert!(
            !isi_berkas(&dir.join("history.json")).contains("nama:@")
        );
        // Tulis ulang bersyarat: isi berubah oleh pihak
        // lain atau berkas tidak ada saat muat berarti
        // berkas lama dibiarkan utuh.
        let tujuan = dir.join("uji.json");
        std::fs::write(&tujuan, "lama").unwrap();
        assert!(!rewrite_text_if_unchanged(&tujuan, Some("beda"), "baru"));
        assert_eq!(std::fs::read_to_string(&tujuan).unwrap(), "lama");
        assert!(!rewrite_text_if_unchanged(&tujuan, None, "baru"));
        assert!(rewrite_text_if_unchanged(&tujuan, Some("lama"), "baru"));
        assert_eq!(isi_berkas(&tujuan), "baru");
        // Gagal rename meninggalkan tujuan lama utuh dan
        // tanpa sisa berkas sementara.
        let folder_tujuan = dir.join("folder-tujuan");
        std::fs::create_dir_all(&folder_tujuan).unwrap();
        std::fs::write(folder_tujuan.join("isi.txt"), "utuh").unwrap();
        assert!(!write_text_atomic(&folder_tujuan, "baru"));
        assert_eq!(
            std::fs::read_to_string(folder_tujuan.join("isi.txt")).unwrap(),
            "utuh"
        );
        assert!(!dir.join("folder-tujuan.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn jalur_simpan_baru_tidak_memasukkan_kata_sandi() {
        let dir = dir_tes("simpan-bersih");
        let mut s = Store { dir: dir.clone(), ..Default::default() };
        // Riwayat: judul cadangan dan alamat bersih.
        s.add_history("", "https://nama:sandi@contoh.id/", 1);
        assert_eq!(s.history[0].url, "https://nama@contoh.id/");
        assert_eq!(s.history[0].title, "https://nama@contoh.id/");
        s.add_history("Judul", "https://nama:sandi-lain@contoh.id/", 2);
        assert_eq!(s.history.len(), 1);
        assert_eq!(s.history[0].title, "Judul");
        // Bookmark: toggle dari alamat berkredensial
        // menyimpan bersih dan toggle berikutnya dengan
        // kata sandi beda tetap menghapusnya.
        assert!(s.toggle_bookmark("", "https://nama:sandi@contoh.id/"));
        assert_eq!(s.bookmarks[0].url, "https://nama@contoh.id/");
        assert!(s.is_bookmarked("https://nama:sandi-apa-pun@contoh.id/"));
        assert!(!s.toggle_bookmark("Judul", "https://nama:sandi-beda@contoh.id/"));
        assert!(s.bookmarks.is_empty());
        // Bookmark semua tab dan impor ikut bersih.
        let (ditambah, dilewati) = s.bookmark_tabs(&[(
            String::new(),
            "https://nama:sandi@tab.id/x".to_string(),
        )]);
        assert_eq!((ditambah, dilewati), (1, 0));
        assert_eq!(s.bookmarks[0].url, "https://nama@tab.id/x");
        assert_eq!(s.bookmarks[0].title, "nama@tab.id/x");
        assert_eq!(
            s.import_bookmarks(
                r#"<A HREF="https://nama:sandi@impor.id/">Impor</A>"#
            ),
            1
        );
        assert_eq!(s.bookmarks[1].url, "https://nama@impor.id/");
        s.save_history();
        s.save_bookmarks();
        // Sesi: salinan tersimpan bersih, sesi di memori
        // (alamat tab yang dibuka) tidak diubah.
        s.session = sesi_satu_tab("https://nama:sandi@contoh.id/");
        s.save_session_clean();
        assert_eq!(s.session.tabs[0].url, "https://nama:sandi@contoh.id/");
        for berkas in ["history.json", "bookmarks.json", "session.json", SESSION_BACKUP] {
            let isi = isi_berkas(&dir.join(berkas));
            assert!(!isi.contains("sandi"), "{berkas}: {isi}");
            assert!(isi.contains("nama@"), "{berkas}: {isi}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sesi_dari_cadangan_dibersihkan_dan_cadangannya_ditulis() {
        let dir = dir_tes("cadangan-bersih");
        std::fs::write(dir.join("session.json"), "{rusak").unwrap();
        std::fs::write(
            dir.join(SESSION_BACKUP),
            r#"{"tabs":[{"title":"Cadangan","url":"https://nama:sandi@cadangan.id/"}],"active":0}"#,
        )
        .unwrap();
        let s = Store::load(dir.clone());
        assert!(s.startup.from_backup);
        assert!(s.startup.passwords_cleaned);
        assert_eq!(s.session.tabs[0].url, "https://nama@cadangan.id/");
        let cadangan = isi_berkas(&dir.join(SESSION_BACKUP));
        assert!(!cadangan.contains("sandi"), "{cadangan}");
        // Berkas utama rusak dikarantina sesudah
        // disanitasi; isinya tanpa kredensial tetap
        // persis buat pemulihan.
        assert_eq!(
            isi_berkas(&dir.join(SESSION_CORRUPT)),
            "{rusak"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn karantina_sesi_rusak_disanitasi_sebelum_disimpan() {
        let dir = dir_tes("karantina-bersih");
        // Utama rusak terpotong memuat alamat
        // berkredensial; cadangan sah dipakai.
        // Karantina menyimpan struktur/judul/host/path
        // yang sama dengan kata sandi dibuang dan nama
        // pengguna dipertahankan seperti sesi (baldur),
        // berkas utama hilang, pemberitahuan satu kali
        // gabung kabar cadangan.
        std::fs::write(
            dir.join("session.json"),
            "{\"tabs\":[{\"title\":\"Tab\",\"url\":\"https://nama:sandi-karantina@contoh.id/a\"},{\"title\":\"Dua\",\"url\":\"https://nama@lain.id/b\"}",
        )
        .unwrap();
        std::fs::write(
            dir.join(SESSION_BACKUP),
            r#"{"tabs":[{"title":"Cadangan","url":"https://cadangan.id/"}],"active":0}"#,
        )
        .unwrap();
        let s = Store::load(dir.clone());
        assert!(s.startup.from_backup);
        assert!(s.startup.passwords_cleaned);
        assert_eq!(
            startup_notice(s.startup, s.session.tabs.len(), "id"),
            Some("Sesi cadangan; sandi dibersihkan")
        );
        assert!(!dir.join("session.json").exists());
        let karantina = isi_berkas(&dir.join(SESSION_CORRUPT));
        assert!(!karantina.contains("sandi-karantina"), "{karantina}");
        assert!(karantina.contains("https://nama@contoh.id/a"), "{karantina}");
        assert!(karantina.contains("https://nama@lain.id/b"), "{karantina}");
        assert!(karantina.contains("\"Tab\""), "{karantina}");
        // Muat kedua: karantina sudah bersih, tidak
        // ditulis ulang dan tidak diberitahukan lagi.
        let lagi = Store::load(dir.clone());
        assert!(!lagi.startup.passwords_cleaned);
        assert_eq!(
            isi_berkas(&dir.join(SESSION_CORRUPT)),
            karantina
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn karantina_lama_dibersihkan_dan_slot_terisi_utama_di_tempat() {
        let dir = dir_tes("karantina-lama");
        // Karantina dari versi sebelumnya masih
        // berkredensial, sesi utama sah: karantina
        // dibersihkan polanya pada muat ini.
        std::fs::write(
            dir.join(SESSION_CORRUPT),
            "{\"tabs\":[{\"title\":\"Lama\",\"url\":\"https://nama:sandi-lama@lama.id/\"}]}",
        )
        .unwrap();
        std::fs::write(
            dir.join("session.json"),
            serde_json::to_string(&sesi_satu_tab("https://utama.id/")).unwrap(),
        )
        .unwrap();
        let s = Store::load(dir.clone());
        assert!(s.startup.passwords_cleaned);
        assert_eq!(s.session.tabs[0].url, "https://utama.id/");
        let karantina = isi_berkas(&dir.join(SESSION_CORRUPT));
        assert!(!karantina.contains("sandi-lama"), "{karantina}");
        assert!(karantina.contains("https://nama@lama.id/"), "{karantina}");
        // Rusak lagi saat slot terisi: karantina lama
        // tetap satu-satunya, berkas utama rusak
        // dibersihkan di tempat, bukan dibiarkan
        // berkredensial.
        std::fs::write(
            dir.join("session.json"),
            "{\"tabs\":[{\"title\":\"Baru\",\"url\":\"https://nama:sandi-baru@baru.id/\"}",
        )
        .unwrap();
        let s2 = Store::load(dir.clone());
        assert!(s2.startup.corrupt);
        assert!(s2.startup.passwords_cleaned);
        assert_eq!(
            isi_berkas(&dir.join(SESSION_CORRUPT)),
            karantina
        );
        let utama = isi_berkas(&dir.join("session.json"));
        assert!(!utama.contains("sandi-baru"), "{utama}");
        assert!(utama.contains("https://nama@baru.id/"), "{utama}");
        let _ = std::fs::remove_dir_all(&dir);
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
    fn envelope_rusak_dikarantina_dan_sesi_25_tab_utuh() {
        let dir = dir_tes("envelope-rusak");
        let rusak = r#"{"hampa_dpapi_v1":"!!!bukan-base64"}"#;
        std::fs::write(dir.join("bookmarks.json"), rusak).unwrap();
        std::fs::write(dir.join("history.json"), rusak).unwrap();
        let mut s = Store::load(dir.clone());
        assert!(s.bookmarks.is_empty() && s.history.is_empty());
        let karantina: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".corrupt-")).collect();
        assert_eq!(karantina.len(), 2, "{karantina:?}");
        for nama in &karantina {
            assert_eq!(isi_berkas(&dir.join(nama)), rusak);
        }
        assert!(s.save_bookmarks());
        for nama in &karantina {
            assert_eq!(isi_berkas(&dir.join(nama)), rusak, "karantina tidak ditimpa simpan");
        }
        s.session.tabs = (0..25).map(|i| SessionTab {
            url: format!("https://tab{i}.example/"), title: format!("Tab {i}"),
            pinned: i == 0, muted: false, group: None,
        }).collect();
        s.session.active = 24;
        assert!(s.save_session());
        let s2 = Store::load(dir.clone());
        assert_eq!(s2.session.tabs.len(), 25);
        assert_eq!(s2.session.active, 24);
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
            isi_berkas(&dir.join(SESSION_CORRUPT)),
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
            isi_berkas(&dir.join(SESSION_CORRUPT)),
            "{rusak-1"
        );
        // rusak lagi saat slot karantina terisi: salinan lama
        // tetap satu-satunya, tidak ditumpuk/ditimpa diam-diam
        std::fs::write(dir.join("session.json"), "{rusak-3").unwrap();
        let s2 = Store::load(dir.clone());
        assert!(s2.startup.corrupt);
        assert_eq!(
            isi_berkas(&dir.join(SESSION_CORRUPT)),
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
        let cadangan = || isi_berkas(&dir.join(SESSION_BACKUP));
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
            isi_berkas(&dir.join(SESSION_BACKUP)).contains("lama.example")
        );
        // tutup bersih tetap memutar ke isi final
        s.save_session_clean();
        assert!(
            isi_berkas(&dir.join(SESSION_BACKUP)).contains("parsial.example")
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
