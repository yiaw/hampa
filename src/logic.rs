//! Logika murni Hampa: tanpa GUI, bisa dites di platform mana pun.
use serde::{Deserialize, Deserializer, Serialize};

pub const HOME_URL: &str = "hampa://beranda";

/// Profil data terpisah: bookmark, riwayat, sesi, pengaturan, dan
/// folder WebView2 sendiri-sendiri. Ganti profil berlaku sesudah
/// Hampa dibuka ulang.
pub const PROFILES: &[&str] = &["Utama", "Kerja", "Pribadi", "Belajar"];

pub fn profile_slug(name: &str) -> String {
    name.to_ascii_lowercase()
}

/// Folder data tab sekali pakai yang tertinggal karena Hampa
/// berhenti tidak normal dibersihkan diam-diam pada mulai
/// berikutnya, sebelum sesi dipulihkan dan sebelum tab sekali
/// pakai baru dibuat, tanpa dialog, jendela, proses, atau
/// renderer baru. Folder yang dibuat versi ini membawa berkas
/// penanda kepemilikan instans di dalamnya: bila proses pemilik
/// terbukti sudah mati, folder yatimnya dibuang segera tanpa
/// menunggu masa tenggang; bila pemiliknya masih hidup atau
/// tidak bisa dipastikan, folder ditahan berapa pun umurnya,
/// jadi folder instans lain yang berjalan lama tidak tersapu.
/// Folder lama tanpa penanda (atau penandanya rusak) tetap
/// mengikuti masa tenggang 24 jam seperti sebelumnya. Batas 20
/// folder per mulai menjaga jendela pertama tidak tertahan;
/// sisanya dicoba lagi pada mulai berikutnya, tertua dulu.
pub const ORPHAN_DISPOSABLE_MIN_AGE_SECS: u64 = 24 * 60 * 60;
pub const ORPHAN_DISPOSABLE_MAX_PER_START: usize = 20;

/// Nama berkas penanda kepemilikan di dalam folder sekali
/// pakai. Isinya kecil dan tetap; berkas yang lebih besar dari
/// batas ini tidak dipercaya sebagai penanda.
pub const DISPOSABLE_OWNER_MARKER_FILE: &str = "hampa-owner.txt";
pub const DISPOSABLE_OWNER_MARKER_MAX_BYTES: u64 = 256;

/// Penanda kepemilikan satu folder sekali pakai: identitas
/// instans acak (32 heksadesimal kecil), nomor proses pemilik,
/// dan waktu mulai proses pemilik sebagai nilai platform yang
/// tidak ditafsirkan di sini (di Windows FILETIME pembuatan
/// proses). Nomor proses saja bukan identitas karena sistem
/// operasi memakainya ulang sesudah proses mati; pasangan nomor
/// proses + waktu mulai membedakan pemilik asli dari proses
/// lain yang kebetulan memakai nomor yang sama.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisposableOwnerMarker {
    pub instance: String,
    pub pid: u32,
    pub process_started: u64,
}

/// Tulis penanda sebagai teks tetap empat baris. Bentuk ini
/// yang ditulis saat folder sekali pakai dibuat, sebelum folder
/// dipakai mesin web.
pub fn format_disposable_owner_marker(marker: &DisposableOwnerMarker) -> String {
    format!(
        "hampa-owner v1\ninstance={}\npid={}\nstarted={}\n",
        marker.instance, marker.pid, marker.process_started
    )
}

/// Angka desimal ketat: hanya digit, tanpa tanda, spasi, atau
/// nol di depan, dan muat di u64.
fn parse_strict_decimal(text: &str) -> Option<u64> {
    if text.is_empty()
        || (text.len() > 1 && text.starts_with('0'))
        || !text.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    text.parse().ok()
}

/// Baca penanda kepemilikan. Hanya bentuk persis hasil
/// format_disposable_owner_marker yang diterima; penanda
/// rusak, terpotong, atau berisi nilai tidak masuk akal
/// ditolak utuh dan diperlakukan tidak dikenal, bukan bukti
/// pemilik mati.
pub fn parse_disposable_owner_marker(text: &str) -> Option<DisposableOwnerMarker> {
    if text.len() as u64 > DISPOSABLE_OWNER_MARKER_MAX_BYTES {
        return None;
    }
    let mut lines = text.lines();
    if lines.next()? != "hampa-owner v1" {
        return None;
    }
    let instance = lines.next()?.strip_prefix("instance=")?;
    if instance.len() != 32
        || !instance
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let pid = u32::try_from(parse_strict_decimal(lines.next()?.strip_prefix("pid=")?)?).ok()?;
    let process_started = parse_strict_decimal(lines.next()?.strip_prefix("started=")?)?;
    if pid == 0 || process_started == 0 || lines.next().is_some() {
        return None;
    }
    Some(DisposableOwnerMarker {
        instance: instance.to_string(),
        pid,
        process_started,
    })
}

/// Keadaan proses pemilik menurut pemeriksaan platform:
/// terbukti hidup, terbukti mati (termasuk nomor proses yang
/// sudah dipakai proses lain dengan waktu mulai berbeda), atau
/// tidak bisa dipastikan. Yang tidak bisa dipastikan selalu
/// ditahan, tidak pernah dibuang.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisposableOwnerState {
    Alive,
    Dead,
    Unknown,
}

/// Keadaan penanda di satu folder: tidak ada, rusak, milik
/// instans ini sendiri, atau milik instans lain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisposableMarkerState {
    Missing,
    Corrupt,
    Own,
    Foreign,
}

/// Satu entri anak langsung folder lokal profil yang dinilai
/// sapuan folder yatim. `owner` hanya berarti bila penandanya
/// milik instans lain.
#[derive(Clone, Debug)]
pub struct OrphanDisposableEntry {
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub age_secs: Option<u64>,
    pub marker: DisposableMarkerState,
    pub owner: DisposableOwnerState,
}

/// Nama folder tab sekali pakai persis `sekali-pakai-<id>`
/// dengan id 1 sampai 10 digit tanpa nol di depan, sama
/// seperti yang dibuat saat tab sekali pakai dibuka. Nama
/// lain apa pun, termasuk folder profil normal, tidak cocok.
pub fn is_disposable_folder_name(name: &str) -> bool {
    let Some(id) = name.strip_prefix("sekali-pakai-") else {
        return false;
    };
    !id.is_empty()
        && id.len() <= 10
        && !id.starts_with('0')
        && id.bytes().all(|b| b.is_ascii_digit())
}

/// Keputusan layak hapus satu entri: nama persis pola folder
/// sekali pakai, benar folder, bukan symlink/junction, lalu
/// menurut penandanya. Milik instans ini tidak pernah dihapus
/// sapuan. Milik instans lain hanya dihapus bila pemiliknya
/// terbukti mati, berapa pun umurnya; pemilik hidup atau tidak
/// bisa dipastikan ditahan berapa pun umurnya. Tanpa penanda
/// atau penanda rusak mengikuti masa tenggang lama: umur
/// mtime minimal 24 jam, dan umur tidak diketahui (mtime tidak
/// terbaca atau di masa depan) berarti tidak dihapus.
pub fn orphan_disposable_folder_eligible(entry: &OrphanDisposableEntry) -> bool {
    if !is_disposable_folder_name(&entry.name) || !entry.is_dir || entry.is_symlink {
        return false;
    }
    match entry.marker {
        DisposableMarkerState::Own => false,
        DisposableMarkerState::Foreign => entry.owner == DisposableOwnerState::Dead,
        DisposableMarkerState::Missing | DisposableMarkerState::Corrupt => entry
            .age_secs
            .is_some_and(|age| age >= ORPHAN_DISPOSABLE_MIN_AGE_SECS),
    }
}

/// Pilih nama folder yatim yang dicoba dihapus pada mulai ini,
/// tertua dulu (umur tidak diketahui dianggap paling muda),
/// nama sebagai penentu seri yang tetap. Entri tidak layak
/// tidak memakan jatah; paling banyak
/// ORPHAN_DISPOSABLE_MAX_PER_START nama dikembalikan, sisanya
/// menunggu mulai berikutnya.
pub fn select_orphan_disposable_folders(entries: &[OrphanDisposableEntry]) -> Vec<String> {
    let mut picked: Vec<&OrphanDisposableEntry> = entries
        .iter()
        .filter(|entry| orphan_disposable_folder_eligible(entry))
        .collect();
    picked.sort_by(|a, b| {
        b.age_secs
            .unwrap_or(0)
            .cmp(&a.age_secs.unwrap_or(0))
            .then_with(|| a.name.cmp(&b.name))
    });
    picked.truncate(ORPHAN_DISPOSABLE_MAX_PER_START);
    picked.into_iter().map(|entry| entry.name.clone()).collect()
}

/// URL terjemahan halaman lewat Google Translate (auto -> bahasa UI).
pub fn translate_url(url: &str, lang: &str) -> Option<String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return None;
    }
    let tl = if lang == "en" { "en" } else { "id" };
    Some(format!(
        "https://translate.google.com/translate?sl=auto&tl={tl}&u={}",
        url_encode(url)
    ))
}

/// Pilihan mesin pencari address bar, urutan siklus pengaturan.
/// Bawaan DuckDuckGo: perilaku user lama tidak berubah.
pub const SEARCH_ENGINES: &[&str] = &["duckduckgo", "bing", "google", "brave"];

pub fn search_engine_label(engine: &str) -> &'static str {
    match engine {
        "bing" => "Bing",
        "google" => "Google",
        "brave" => "Brave",
        _ => "DuckDuckGo",
    }
}

pub fn next_search_engine(engine: &str) -> &'static str {
    match SEARCH_ENGINES.iter().position(|e| *e == engine) {
        Some(i) => SEARCH_ENGINES[(i + 1) % SEARCH_ENGINES.len()],
        None => "duckduckgo",
    }
}

/// URL pencarian satu mesin. Query di-encode persen penuh
/// (spasi %20, plus literal %2B) supaya parameter tidak pecah.
pub fn search_url(engine: &str, query: &str) -> String {
    let q = url_encode(query);
    match engine {
        "bing" => format!("https://www.bing.com/search?q={q}"),
        "google" => format!("https://www.google.com/search?q={q}"),
        "brave" => format!("https://search.brave.com/search?q={q}"),
        _ => format!("https://duckduckgo.com/?q={q}"),
    }
}

/// Ubah input address bar jadi URL. Teks bebas jadi pencarian
/// mesin pilihan profil (tab privat ikut pilihan yang sama,
/// tidak diganti diam-diam).
pub fn normalize_input(input: &str) -> String {
    normalize_input_with(input, "duckduckgo")
}

pub fn normalize_input_with(input: &str, engine: &str) -> String {
    let s = input.trim();
    if s.is_empty() {
        return HOME_URL.to_string();
    }
    if matches!(s, "hampa:home" | "hampa://home" | "hampa://beranda" | "beranda") {
        return HOME_URL.to_string();
    }
    if s.starts_with("http://") || s.starts_with("https://") {
        // Host IDN unicode mentah dinormalkan jadi punycode
        // xn-- supaya bisa dibuka dan bentuk kanonisnya satu
        // untuk navigasi/riwayat/bookmark; host IDN atau
        // xn-- yang tidak sah jadi pencarian, bukan host rusak.
        return match canonicalize_typed_http(s) {
            Some(url) => url,
            None => search_url(engine, s),
        };
    }
    // view-source: yang diketik manual hanya diteruskan kalau
    // isinya http/https. Skema lain di dalamnya ditolak, bukan
    // jadi pencarian: address bar menolaknya lebih dulu dengan
    // toast (navigate_active), jalur lain jatuh ke beranda.
    match typed_view_source(s) {
        Some(ViewSourceInput::Open(url)) => return url,
        Some(ViewSourceInput::Rejected) => return HOME_URL.to_string(),
        None => {}
    }
    // about: cuma about:blank yang diteruskan; about: lain tidak ada
    // halamannya di Hampa (pengaturan panel native), jadi pencarian
    // daripada halaman error WebView (audit Idun).
    if s.eq_ignore_ascii_case("about:blank") {
        return s.to_string();
    }
    // Skema lain yang diketik (javascript:, data:, file:, dan
    // sejenisnya) tidak diteruskan ke WebView: jadi pencarian.
    // Pengecualian bentuk host:port di bawah, titik dua di situ bukan skema.
    if let Some(scheme) = typed_scheme(s) {
        let _ = scheme;
        return search_url(engine, s);
    }
    // Host IDN unicode (atau label xn-- yang wajib divalidasi)
    // dikanonisasi dulu; klasifikasi host/pencarian berjalan
    // di bentuk kanonisnya, tapi pencarian tetap memakai
    // teks asli yang diketik user.
    let canonical;
    let classified: &str = if authority_host_needs_idn(s) {
        match canonicalize_authority_host(s) {
            Some(c) => {
                canonical = c;
                &canonical
            }
            None => return search_url(engine, s),
        }
    } else {
        s
    };
    if let Some(scheme) = host_scheme(classified) {
        return format!("{scheme}://{classified}");
    }
    search_url(engine, s)
}

/// Hasil klasifikasi teks clipboard buat "Tempel dan jalan"
/// (Ctrl+Shift+V/menu, Athena/Baldur/Surtur).
#[derive(Debug, PartialEq, Eq)]
pub enum PasteGo {
    /// Buka URL ini di tab baru; truncated = baris terpilih
    /// dipotong karena melewati batas, pemanggil menampilkan
    /// toast singkat.
    Open { url: String, truncated: bool },
    /// Skema berbahaya: tidak ada tab, tidak jadi pencarian.
    UnsupportedScheme,
    /// Kosong/tidak ada baris berisi: diam.
    Empty,
}

/// Skema yang ditolak mentah dari clipboard, beda dari address
/// bar yang mengubahnya jadi pencarian: teks clipboard datang
/// dari aplikasi lain, jadi javascript:/data:/file: dan
/// sejenisnya tidak pernah dibuka dan tidak dicari.
const PASTE_GO_BLOCKED_SCHEMES: &[&str] = &[
    "javascript:", "data:", "file:", "vbscript:", "blob:", "view-source:",
];

/// Klasifikasi teks clipboard persis address bar
/// (normalize_input_with mesin profil): URL/host/intranet jadi
/// alamat, teks bebas jadi pencarian. Multi-baris: baris
/// pertama yang tidak kosong sesudah trim, sisanya dibuang.
/// Baris terpilih lebih dari 2048 karakter dipotong: alamat
/// ke 2048, pencarian ke 500 (ditentukan dari hasil
/// klasifikasi baris utuhnya, hasil sama dengan search_url
/// berarti pencarian), lalu diklasifikasi ulang dari hasil
/// potongannya. Batas ukuran clipboard utuh (256 KiB) dicek
/// pembaca clipboard native sebelum menyalin, bukan di sini.
pub fn paste_go_target(text: &str, engine: &str) -> PasteGo {
    let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) else {
        return PasteGo::Empty;
    };
    let lower = line.to_ascii_lowercase();
    if PASTE_GO_BLOCKED_SCHEMES.iter().any(|s| lower.starts_with(s)) {
        return PasteGo::UnsupportedScheme;
    }
    if line.chars().count() <= 2048 {
        return PasteGo::Open {
            url: normalize_input_with(line, engine),
            truncated: false,
        };
    }
    let is_search = normalize_input_with(line, engine) == search_url(engine, line);
    let limit = if is_search { 500 } else { 2048 };
    let cut: String = line.chars().take(limit).collect();
    PasteGo::Open {
        url: normalize_input_with(&cut, engine),
        truncated: true,
    }
}

/// Hasil klasifikasi URL `target=_blank`/`window.open` dari
/// halaman (handler new-window webview tab sumber).
#[derive(Debug, PartialEq, Eq)]
pub enum NewWindowTarget {
    /// Buka tab baru sejenis tab sumbernya dengan URL ini.
    Open(String),
    /// Skema di luar daftar izin: tidak ada tab sama sekali,
    /// tidak jadi pencarian, tidak meninggalkan tab kosong,
    /// entri riwayat, atau cookie (Bragi).
    Blocked,
}

/// Klasifikasi URL jendela baru dari halaman: daftar izin,
/// bukan daftar blokir. Hanya http/https utuh dan
/// about:blank yang boleh membuka tab; kosong berarti
/// `window.open()` tanpa alamat, sama dengan about:blank.
/// javascript:, data:, file:, blob:, view-source:, skema
/// internal, dan skema lain apa pun ditolak sebelum tab
/// dibuat. Ini beda dari address bar (normalize_input_with
/// mengubah skema lain jadi pencarian): URL dari halaman
/// tidak pernah boleh jadi pencarian, karena query-nya bisa
/// memuat token dari tab privat/sekali pakai dan masuk
/// riwayat profil. Handler tidak bisa membedakan klik
/// tautan dari window.open otomatis, jadi tidak ada
/// pengecualian data:/file: di jalur ini.
pub fn new_window_target(url: &str) -> NewWindowTarget {
    let s = url.trim();
    if s.is_empty() {
        return NewWindowTarget::Open("about:blank".into());
    }
    if is_http_url(s) {
        // Skema dinormalkan huruf kecil, sisanya persis.
        let (scheme, rest) = s.split_once("://").expect("http url");
        return NewWindowTarget::Open(format!(
            "{}://{rest}",
            scheme.to_ascii_lowercase()
        ));
    }
    if let Some(rest) = strip_prefix_ci(s, "about:blank") {
        if rest.is_empty() || rest.starts_with('#') {
            return NewWindowTarget::Open(format!("about:blank{rest}"));
        }
    }
    NewWindowTarget::Blocked
}

/// Label toast penolakan jendela baru: singkat dan tanpa
/// URL, karena URL dari tab privat bisa memuat token
/// (Bragi).
pub fn new_window_blocked_label(en: bool) -> &'static str {
    if en {
        "Link blocked: unsupported scheme"
    } else {
        "Tautan diblokir: skema tidak didukung"
    }
}

/// Potong awalan ASCII tanpa peduli huruf besar/kecil; sisa
/// dikembalikan persis apa adanya.
fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.get(..prefix.len())
        .filter(|p| p.eq_ignore_ascii_case(prefix))
        .map(|_| &s[prefix.len()..])
}

/// URL http/https utuh: skema boleh huruf besar, sesudahnya
/// wajib ada isi dan tidak boleh ada spasi/karakter kontrol.
fn is_http_url(s: &str) -> bool {
    let rest = strip_prefix_ci(s, "https://").or_else(|| strip_prefix_ci(s, "http://"));
    matches!(rest, Some(r) if !r.is_empty()
        && !r.chars().any(|c| c.is_whitespace() || c.is_control()))
}

/// Alamat tab sumber buat Ctrl+U/menu "Lihat sumber" dari URL
/// committed tab aktif: hanya http/https yang boleh, hasilnya
/// view-source:<url persis, tidak dipotong walau sangat
/// panjang>. Beranda, about:blank, URL internal, data:,
/// javascript:, file:, blob:, vbscript:, dan yang sudah
/// view-source: menghasilkan None, pemanggil menampilkan
/// toast dan tab tidak berubah.
pub fn view_source_target(committed: &str) -> Option<String> {
    let s = committed.trim();
    is_http_url(s).then(|| format!("view-source:{s}"))
}

/// Batas daftar bacaan per profil: entri, judul, dan URL.
pub const MAX_READING_ENTRIES: usize = 500;
pub const MAX_READING_TITLE_CHARS: usize = 300;
pub const MAX_READING_URL_CHARS: usize = 2048;

/// URL yang boleh masuk/dibuka dari daftar bacaan: hanya
/// http/https committed dengan host sah, tanpa kredensial
/// di authority, tanpa spasi/karakter kontrol/backslash,
/// maks 2.048 karakter. Skema lain (javascript:, data:,
/// blob:, file:, about:, view-source:, internal) ditolak.
/// Dipakai saat menambah dan divalidasi ulang saat dibuka,
/// jadi entri hasil edit tangan tidak bisa menyelundupkan
/// skema berbahaya lewat berkas simpanan.
pub fn reading_list_url_ok(url: &str) -> bool {
    if url.chars().count() > MAX_READING_URL_CHARS
        || url.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return false;
    }
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    // Kredensial (user:pass@host) tidak pernah disimpan:
    // daftar bacaan berkas polos, bukan brankas kata sandi.
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    site_origin(url).is_some()
}

/// Batas edit bookmark: judul dan alamat. Sama dengan batas
/// daftar bacaan supaya satu aturan gampang diingat.
pub const MAX_BOOKMARK_TITLE_CHARS: usize = 300;
pub const MAX_BOOKMARK_URL_CHARS: usize = 2048;

/// Kenapa edit bookmark ditolak. Semua penolakan berarti
/// bookmark lama utuh, urutan tidak berubah, dan tidak ada
/// yang ditulis ke disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookmarkEditError {
    /// Indeks tidak ada lagi (daftar berubah di tengah edit).
    NotFound,
    /// Judul kosong/spasi saja (atau isinya karakter kontrol
    /// semua): ditolak, tidak diganti host diam-diam.
    TitleEmpty,
    /// Judul melewati MAX_BOOKMARK_TITLE_CHARS: ditolak
    /// dengan label batas, tidak dipotong diam-diam.
    TitleTooLong,
    /// Alamat bukan http/https sah: skema lain, teks
    /// pencarian, userinfo/kredensial, host tidak sah,
    /// atau melewati MAX_BOOKMARK_URL_CHARS.
    UrlInvalid,
    /// Alamat sama dengan bookmark lain menurut kunci
    /// dedupe yang sama seperti impor/bookmark semua tab.
    UrlDuplicate,
    /// Validasi lolos tapi menulis berkas gagal: isi lama
    /// dipulihkan, tidak diklaim tersimpan.
    SaveFailed,
}

/// Kunci dedupe bookmark: huruf kecil, garis miring ekor
/// dibuang. Satu-satunya definisi, dipakai impor, bookmark
/// semua tab, dan edit, jadi "alamat sama" tidak pernah
/// beda arti antarjalur.
pub fn bookmark_dedupe_key(url: &str) -> String {
    url.trim()
        .to_ascii_lowercase()
        .trim_end_matches('/')
        .to_string()
}

/// Judul bookmark hasil edit yang boleh disimpan: spasi
/// tepi dibuang, karakter kontrol/override arah teks
/// diratakan jadi spasi (clean_untrusted_text), emoji dan
/// teks lain utuh. Kosong ditolak, lewat batas ditolak.
pub fn validate_bookmark_title(raw: &str) -> Result<String, BookmarkEditError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(BookmarkEditError::TitleEmpty);
    }
    if trimmed.chars().count() > MAX_BOOKMARK_TITLE_CHARS {
        return Err(BookmarkEditError::TitleTooLong);
    }
    let clean = clean_untrusted_text(trimmed, MAX_BOOKMARK_TITLE_CHARS);
    if clean.is_empty() {
        Err(BookmarkEditError::TitleEmpty)
    } else {
        Ok(clean)
    }
}

/// Validasi edit satu bookmark di `index` dari daftar
/// (judul, url) profil aktif. Mengembalikan (judul, alamat)
/// bersih siap simpan di posisi yang sama: skema alamat
/// dinormalkan huruf kecil, sisanya persis seperti diketik
/// (query, port, dan host intranet http diterima). Alamat
/// yang sama dengan bookmark itu sendiri boleh (edit judul
/// saja); tabrakan dengan bookmark lain ditolak, termasuk
/// yang cuma beda garis miring ekor. Tanpa jaringan dan
/// tanpa mengambil judul/favicon apa pun.
pub fn validate_bookmark_edit(
    existing: &[(&str, &str)],
    index: usize,
    title: &str,
    url: &str,
) -> Result<(String, String), BookmarkEditError> {
    if index >= existing.len() {
        return Err(BookmarkEditError::NotFound);
    }
    let title = validate_bookmark_title(title)?;
    let url = url.trim();
    if url.chars().count() > MAX_BOOKMARK_URL_CHARS || !reading_list_url_ok(url) {
        return Err(BookmarkEditError::UrlInvalid);
    }
    // Skema huruf kecil supaya jalur buka yang hanya
    // mengenal http:// dan https:// huruf kecil tetap
    // membuka alamat ini sebagai alamat, bukan pencarian.
    // Host IDN unicode yang diketik disimpan kanonis
    // xn--; host IDN/xn-- tidak sah ditolak, bukan
    // disimpan mentah.
    let url = match url.split_once("://") {
        Some((scheme, rest)) => format!("{}://{rest}", scheme.to_ascii_lowercase()),
        None => url.to_string(),
    };
    let url = match canonicalize_typed_http(&url) {
        Some(canonical) => canonical,
        None => return Err(BookmarkEditError::UrlInvalid),
    };
    let key = bookmark_dedupe_key(&url);
    if existing.iter().enumerate().any(|(i, (_, other))| {
        i != index && bookmark_dedupe_key(&canonicalize_stored_url(other)) == key
    }) {
        return Err(BookmarkEditError::UrlDuplicate);
    }
    Ok((title, url))
}

/// Batas kata kunci saring bookmark: 200 karakter pertama
/// yang dipakai, sisanya diabaikan pemanggil sebelum
/// disimpan ke memori panel.
pub const MAX_BOOKMARK_SEARCH_QUERY_CHARS: usize = 200;

/// Lipat teks buat perbandingan saring bookmark: huruf
/// kecil Unicode, diakritik Latin dibuang (cafe cocok
/// dengan café, baik bentuk gabungan maupun terurai),
/// pemilih variasi emoji dibuang supaya ❤ cocok dengan
/// ❤️, emoji dan aksara lain utuh. Tanpa crate tambahan
/// supaya exe tetap kecil; cakupan Latin-1 dan Latin
/// Extended-A yang umum, bukan normalisasi Unicode penuh.
fn fold_bookmark_search_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        // Tanda gabungan (diakritik terurai) dan pemilih
        // variasi emoji tidak ikut dibandingkan.
        if matches!(c, '\u{300}'..='\u{36f}' | '\u{fe0e}' | '\u{fe0f}') {
            continue;
        }
        for lower in c.to_lowercase() {
            // Huruf kecil bisa terurai (İ jadi i + titik
            // gabungan); tandanya ikut dibuang.
            if matches!(lower, '\u{300}'..='\u{36f}' | '\u{fe0e}' | '\u{fe0f}') {
                continue;
            }
            match lower {
                'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'ǎ' => {
                    out.push('a')
                }
                'æ' => out.push_str("ae"),
                'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => out.push('c'),
                'ď' | 'đ' | 'ð' => out.push('d'),
                'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => out.push('e'),
                'ĝ' | 'ğ' | 'ġ' | 'ģ' => out.push('g'),
                'ĥ' | 'ħ' => out.push('h'),
                'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => out.push('i'),
                'ĳ' => out.push_str("ij"),
                'ĵ' => out.push('j'),
                'ķ' => out.push('k'),
                'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => out.push('l'),
                'ñ' | 'ń' | 'ņ' | 'ň' => out.push('n'),
                'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'ǒ' => out.push('o'),
                'œ' => out.push_str("oe"),
                'ŕ' | 'ŗ' | 'ř' => out.push('r'),
                'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => out.push('s'),
                'ß' => out.push_str("ss"),
                'ţ' | 'ť' | 'ŧ' | 'ț' => out.push('t'),
                'þ' => out.push_str("th"),
                'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'ǔ' => {
                    out.push('u')
                }
                'ý' | 'ÿ' | 'ŷ' => out.push('y'),
                'ź' | 'ż' | 'ž' => out.push('z'),
                other => out.push(other),
            }
        }
    }
    out
}

/// Bentuk lain alamat IDN buat pencarian: URL kanonis
/// xn-- dicari juga lewat tampilan unicode amannya, URL
/// unicode mentah data lama dicari juga lewat bentuk
/// kanonis xn--nya. Kosong bila bukan IDN, jadi saringan
/// biasa tidak mengalokasi apa-apa.
fn idn_search_alias(url: &str) -> String {
    if url
        .as_bytes()
        .windows(4)
        .any(|w| w.eq_ignore_ascii_case(b"xn--"))
    {
        display_url(url)
    } else if !url.is_ascii() {
        canonicalize_stored_url(url)
    } else {
        String::new()
    }
}

/// Nama pengguna alamat buat pencarian panel: bentuk
/// tersimpan dan hasil decode persen satu kali, dilipat
/// kapital/diakritik, jadi "bank.example" menemukan
/// nama pengguna tersimpan "bank%2Eexample" juga. Hanya
/// nama pengguna (sebelum ':' pertama userinfo, '@'
/// terakhir pemisah authority): kata sandi tidak pernah
/// ikut dicari. Kosong bila tidak ada nama pengguna.
fn username_search_fold(url: &str) -> String {
    let Some((_, rest)) = url.split_once("://") else {
        return String::new();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let Some((userinfo, _)) = authority.rsplit_once('@') else {
        return String::new();
    };
    let Some(name) = display_username(userinfo) else {
        return String::new();
    };
    format!(
        "{}\n{}",
        fold_bookmark_search_text(name),
        fold_bookmark_search_text(&percent_decode_once(name))
    )
}

/// Cocok tidaknya satu entri panel dengan semua token,
/// dan apakah kecocokannya hanya lewat nama pengguna
/// yang menyerupai domain tepercaya (uzume): entri
/// seperti itu tetap ditemukan lewat nama penggunanya,
/// termasuk bentuk persen-encoded, tetapi peringkatnya
/// di bawah entri yang host aslinya cocok. Token yang
/// juga cocok di judul, host asli, atau alamat tanpa
/// userinfo bukan kecocokan nama-pengguna-saja. Kata
/// sandi tidak pernah ikut dicari. None bila tidak
/// cocok. Dihitung di memori saat tampil saja (guanyin):
/// berkas profil tidak ditulis ulang buat penanda ini.
fn panel_search_match(
    title: &str,
    url: &str,
    tokens: &[String],
) -> Option<bool> {
    let title_fold = fold_bookmark_search_text(title);
    let host_fold = host_of(url)
        .map(|h| fold_bookmark_search_text(&h))
        .unwrap_or_default();
    // Alamat tanpa userinfo sama sekali: kecocokan di
    // sini adalah judul/host/path, bukan nama pengguna.
    let url_fold =
        fold_bookmark_search_text(&strip_url_userinfo(url).0);
    let alias = idn_search_alias(url);
    let alias_fold =
        fold_bookmark_search_text(&strip_url_userinfo(&alias).0);
    let username_fold = username_search_fold(url);
    let non_username = |t: &str| {
        title_fold.contains(t)
            || host_fold.contains(t)
            || url_fold.contains(t)
            || alias_fold.contains(t)
    };
    if !tokens
        .iter()
        .all(|t| non_username(t) || username_fold.contains(t.as_str()))
    {
        return None;
    }
    let username_only = deceptive_username_host(url).is_some()
        && tokens.iter().any(|t| {
            !non_username(t) && username_fold.contains(t.as_str())
        });
    Some(username_only)
}

/// Apakah entri ini, buat kueri panel ini, hanya cocok
/// lewat nama pengguna mirip domain tepercaya, jadi
/// harus tampil di bawah kecocokan host asli (uzume).
/// Pemanggil panel Bookmark memakainya sesudah urutan
/// tampilan pilihan pengguna diterapkan, sebagai
/// partisi stabil: urutan pilihan tetap berlaku di
/// dalam tiap kelompok.
pub fn deceptive_username_only_match(
    title: &str,
    url: &str,
    query: &str,
) -> bool {
    let capped: String = query
        .chars()
        .take(MAX_BOOKMARK_SEARCH_QUERY_CHARS)
        .collect();
    let tokens: Vec<String> = capped
        .split_whitespace()
        .map(fold_bookmark_search_text)
        .filter(|t| !t.is_empty())
        .collect();
    !tokens.is_empty()
        && panel_search_match(title, url, &tokens) == Some(true)
}

/// Saring bookmark profil aktif menurut kata kunci, di
/// memori saja: tiap kata (pisah spasi) harus muncul di
/// judul, host, atau alamat bookmark yang sama, kata
/// boleh cocok di bidang berbeda. Tidak peka kapital dan
/// diakritik, judul emoji bisa dicari kata maupun
/// emojinya. Kata kunci kosong/spasi saja mengembalikan
/// semua. Yang dikembalikan indeks bookmark asli, jadi
/// baris hasil selalu menunjuk bookmark yang terlihat
/// itu, bukan nomor urut hasil. Urutan tersimpan tidak
/// pernah diubah, kecuali satu pengecualian peringkat
/// pencarian: entri yang hanya cocok lewat nama
/// pengguna mirip domain tepercaya tampil sesudah
/// kecocokan host asli/judul/path (uzume), urutan
/// tersimpan dipertahankan di dalam tiap kelompok;
/// urutan tampilan sesudahnya urusan
/// sort_bookmark_indices. Kata kunci dipotong 200
/// karakter pertama sebelum ditokenkan.
pub fn filter_bookmarks(bookmarks: &[(&str, &str)], query: &str) -> Vec<usize> {
    let capped: String = query
        .chars()
        .take(MAX_BOOKMARK_SEARCH_QUERY_CHARS)
        .collect();
    let tokens: Vec<String> = capped
        .split_whitespace()
        .map(fold_bookmark_search_text)
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return (0..bookmarks.len()).collect();
    }
    let mut out: Vec<usize> = Vec::new();
    let mut demoted: Vec<usize> = Vec::new();
    for (i, (title, url)) in bookmarks.iter().enumerate() {
        match panel_search_match(title, url, &tokens) {
            Some(false) => out.push(i),
            Some(true) => demoted.push(i),
            None => {}
        }
    }
    out.extend(demoted);
    out
}

/// Pilihan urutan tampilan panel Bookmark, disimpan per
/// profil di settings.json profil itu. Ini urutan
/// tampilan saja: daftar bookmark tersimpan, berkas
/// bookmarks.json, dan ekspor tidak pernah diubah oleh
/// pilihan ini. Berkas settings lama tanpa pilihan ini
/// (atau dengan nilai tidak dikenal) berarti
/// Urutan tersimpan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BookmarkSort {
    #[default]
    #[serde(rename = "stored")]
    Stored,
    #[serde(rename = "name-asc")]
    NameAsc,
    #[serde(rename = "name-desc")]
    NameDesc,
    #[serde(rename = "newest")]
    Newest,
    #[serde(rename = "oldest")]
    Oldest,
}

impl BookmarkSort {
    /// Semua pilihan, urutan tampilnya di panel.
    pub const ALL: [Self; 5] = [
        Self::Stored,
        Self::NameAsc,
        Self::NameDesc,
        Self::Newest,
        Self::Oldest,
    ];

    pub fn label(self, en: bool) -> &'static str {
        match (self, en) {
            (Self::Stored, false) => "Urutan tersimpan",
            (Self::Stored, true) => "Stored order",
            (Self::NameAsc, false) => "Nama A\u{2013}Z",
            (Self::NameAsc, true) => "Name A\u{2013}Z",
            (Self::NameDesc, false) => "Nama Z\u{2013}A",
            (Self::NameDesc, true) => "Name Z\u{2013}A",
            (Self::Newest, false) => "Terbaru ditambahkan",
            (Self::Newest, true) => "Newest added",
            (Self::Oldest, false) => "Terlama ditambahkan",
            (Self::Oldest, true) => "Oldest added",
        }
    }
}

/// Baca pilihan urutan bookmark dari settings.json dengan
/// toleransi: nilai tidak dikenal, bukan string, atau
/// null jadi Urutan tersimpan, bukan menggagalkan
/// seluruh settings profil itu.
fn de_bookmark_sort<'de, D>(deserializer: D) -> Result<BookmarkSort, D::Error>
where
    D: Deserializer<'de>,
{
    let v = Box::<serde_json::value::RawValue>::deserialize(deserializer)?;
    Ok(serde_json::from_str::<BookmarkSort>(v.get()).unwrap_or_default())
}

/// Kunci banding nama satu bookmark: (kelompok, kunci).
/// Judul kosong/spasi saja memakai host alamatnya.
/// Nama dilipat kapital dan diakritik Latin dengan
/// aturan yang sama seperti saringan cari. Judul yang
/// diawali huruf/angka kelompok 0; judul berawalan
/// emoji/simbol tapi masih punya huruf/angka kelompok 1
/// dan dibandingkan dari huruf/angka pertamanya, jadi
/// keduanya selalu sesudah huruf+angka di A-Z maupun
/// Z-A; judul emoji/simbol saja (tanpa huruf/angka
/// sama sekali) kelompok 2 dan dibandingkan menurut
/// alamatnya, bukan menurut emojinya.
fn bookmark_name_sort_key(title: &str, url: &str) -> (u8, String) {
    let effective = if title.trim().is_empty() {
        host_of(url).unwrap_or_else(|| url.to_string())
    } else {
        title.trim().to_string()
    };
    let folded = fold_bookmark_search_text(&effective);
    let Some((pos, _)) = folded
        .char_indices()
        .find(|(_, c)| c.is_alphanumeric())
    else {
        return (2, fold_bookmark_search_text(url));
    };
    if pos == 0 {
        (0, folded)
    } else {
        (1, folded[pos..].to_string())
    }
}

/// Urutkan indeks hasil saringan buat tampilan panel,
/// tanpa mengubah daftar bookmark tersimpan: yang
/// dikembalikan indeks bookmark asli yang sama persis
/// (jumlah dan isinya sama dengan masukan), hanya
/// urutannya yang berubah, jadi baris terurut tetap
/// menunjuk bookmark aslinya buat dibuka/diedit.
/// Urutan tersimpan dan Terlama ditambahkan adalah
/// urutan tersimpan apa adanya; Terbaru ditambahkan
/// adalah urutan tersimpan terbalik (bookmark tidak
/// punya cap waktu, jadi tidak ada waktu karangan).
/// Nama A-Z/Z-A membandingkan nama terlipat (lihat
/// bookmark_name_sort_key); nama yang sama persis
/// sesudah dilipat ditentukan alamatnya, dan yang
/// alamatnya pun sama mempertahankan urutan tersimpan
/// (stabil) di kedua arah.
pub fn sort_bookmark_indices(
    bookmarks: &[(&str, &str)],
    indices: Vec<usize>,
    sort: BookmarkSort,
) -> Vec<usize> {
    let mut indices: Vec<usize> = indices
        .into_iter()
        .filter(|i| *i < bookmarks.len())
        .collect();
    match sort {
        BookmarkSort::Stored | BookmarkSort::Oldest => {
            indices.sort_unstable();
        }
        BookmarkSort::Newest => {
            indices.sort_unstable_by(|a, b| b.cmp(a));
        }
        BookmarkSort::NameAsc | BookmarkSort::NameDesc => {
            let desc = sort == BookmarkSort::NameDesc;
            let mut keyed: Vec<(usize, u8, String, String)> = indices
                .into_iter()
                .map(|i| {
                    let (title, url) = bookmarks[i];
                    let (bucket, key) = bookmark_name_sort_key(title, url);
                    (i, bucket, key, fold_bookmark_search_text(url))
                })
                .collect();
            keyed.sort_by(|a, b| {
                a.1.cmp(&b.1)
                    .then_with(|| {
                        if desc {
                            b.2.cmp(&a.2)
                        } else {
                            a.2.cmp(&b.2)
                        }
                    })
                    .then_with(|| a.3.cmp(&b.3))
                    .then_with(|| bookmarks[a.0].1.cmp(bookmarks[b.0].1))
                    .then_with(|| a.0.cmp(&b.0))
            });
            indices = keyed.into_iter().map(|(i, _, _, _)| i).collect();
        }
    }
    indices
}

/// Arti satu baris panel Bookmark: baris 0 selalu "Cari
/// bookmark", baris 1 selalu "Urutkan bookmark", lalu
/// selama pilihan urutan dibuka lima baris pilihan dan
/// satu baris keterangan, baris berikutnya "Hapus
/// saringan" hanya selama saringan aktif, lalu tiga
/// baris per hasil (buka, Edit, Hapus bookmark) atau
/// satu baris kosong bila tidak ada hasil. Posisi di
/// Open/Edit/Delete adalah posisi hasil
/// tersaring+terurut; pemanggil memetakannya ke indeks
/// bookmark asli lewat peta render yang sama.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookmarkPanelRow {
    Search,
    SortToggle,
    SortOption(BookmarkSort),
    SortNote,
    ClearFilter,
    Empty,
    Open(usize),
    Edit(usize),
    Delete(usize),
}

/// Petakan nomor baris panel Bookmark ke artinya.
/// `matched` jumlah hasil tersaring, `filter_active`
/// kata kunci bukan kosong/spasi saja, `sort_open`
/// pilihan urutan sedang dibuka. Baris di luar daftar
/// None, kliknya tidak melakukan apa-apa.
pub fn bookmark_panel_row(
    row: usize,
    matched: usize,
    filter_active: bool,
    sort_open: bool,
) -> Option<BookmarkPanelRow> {
    if row == 0 {
        return Some(BookmarkPanelRow::Search);
    }
    if row == 1 {
        return Some(BookmarkPanelRow::SortToggle);
    }
    let mut rest = row - 2;
    if sort_open {
        if rest < BookmarkSort::ALL.len() {
            return Some(BookmarkPanelRow::SortOption(BookmarkSort::ALL[rest]));
        }
        if rest == BookmarkSort::ALL.len() {
            return Some(BookmarkPanelRow::SortNote);
        }
        rest -= BookmarkSort::ALL.len() + 1;
    }
    if filter_active {
        if rest == 0 {
            return Some(BookmarkPanelRow::ClearFilter);
        }
        rest -= 1;
    }
    if matched == 0 {
        return (rest == 0).then_some(BookmarkPanelRow::Empty);
    }
    let pos = rest / 3;
    if pos >= matched {
        return None;
    }
    Some(match rest % 3 {
        0 => BookmarkPanelRow::Open(pos),
        1 => BookmarkPanelRow::Edit(pos),
        _ => BookmarkPanelRow::Delete(pos),
    })
}

/// Konfirmasi hapus satu bookmark hanya berlaku
/// beberapa detik sesudah klik pertama: lewat batas
/// ini keadaan yakin batal sendiri, klik berikutnya
/// adalah klik pertama lagi, bukan penghapusan.
pub const BOOKMARK_DELETE_CONFIRM_SECS: u64 = 5;

/// Apakah konfirmasi hapus bookmark yang dipersenjatai
/// `elapsed_secs` detik lalu masih berlaku.
pub fn bookmark_delete_confirm_active(elapsed_secs: u64) -> bool {
    elapsed_secs < BOOKMARK_DELETE_CONFIRM_SECS
}

/// Tunjuk bookmark asli dari baris hasil tersaring:
/// indeks render terakhir dipakai hanya bila judul dan
/// alamatnya masih persis bookmark yang terlihat itu;
/// daftar bergeser di antara render dan klik dicari
/// pasangan persisnya dan hanya diterima bila tunggal,
/// jadi klik tidak pernah membuka/mengedit/menghapus
/// bookmark lain diam-diam. Duplikat alamat sama judul
/// beda tetap terbedakan pasangan judul+alamatnya;
/// pasangan persis yang ganda dan sudah bergeser
/// ditolak, bukan ditebak. Tidak ketemu atau ganda:
/// None, pemanggil tidak melakukan apa-apa dan daftar
/// disegarkan render berikutnya.
pub fn resolve_bookmark_index(
    bookmarks: &[(&str, &str)],
    index: usize,
    title: &str,
    url: &str,
) -> Option<usize> {
    if bookmarks.get(index) == Some(&(title, url)) {
        return Some(index);
    }
    let mut found = bookmarks
        .iter()
        .enumerate()
        .filter(|(_, b)| **b == (title, url))
        .map(|(i, _)| i);
    match (found.next(), found.next()) {
        (Some(i), None) => Some(i),
        _ => None,
    }
}

/// Batas kata kunci saring riwayat: 200 karakter pertama
/// yang dipakai, sama seperti saring bookmark.
pub const MAX_HISTORY_SEARCH_QUERY_CHARS: usize = 200;

/// Batas baris hasil saringan riwayat yang ditampilkan:
/// hasil cocok dihitung semua buat hitungan jujur, yang
/// ditampilkan 200 terbaru. Tanpa saringan daftar penuh
/// ditampilkan apa adanya.
pub const MAX_HISTORY_SEARCH_RESULTS: usize = 200;

/// Hasil saring riwayat: indeks entri asli yang
/// ditampilkan (terbaru dulu, maks
/// MAX_HISTORY_SEARCH_RESULTS selama saringan aktif)
/// dan jumlah semua yang cocok, jadi hitungan di panel
/// jujur walau tampilannya dipotong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistorySearch {
    pub indices: Vec<usize>,
    pub total: usize,
}

/// Saring riwayat profil aktif menurut kata kunci, di
/// memori saja: tiap kata (pisah spasi) harus muncul di
/// judul, host, atau alamat entri yang sama, kata boleh
/// cocok di bidang berbeda, aturan lipat kapital dan
/// diakritik Latin sama persis dengan saring bookmark.
/// Entri masukan urutan tersimpan lama ke baru; hasil
/// kronologis terbaru dulu seperti daftar riwayat
/// biasa, bukan urutan relevansi, kecuali entri yang
/// hanya cocok lewat nama pengguna mirip domain
/// tepercaya tampil sesudah kecocokan host asli
/// (uzume); urutan tersimpan tidak pernah diubah. Kata kunci
/// kosong/spasi saja mengembalikan semua entri terbaru
/// dulu. Selama saringan aktif yang ditampilkan maks
/// 200 terbaru, tapi total menghitung semua yang cocok.
/// Kata kunci dipotong 200 karakter pertama sebelum
/// ditokenkan.
pub fn filter_history(entries: &[(&str, &str)], query: &str) -> HistorySearch {
    let capped: String = query
        .chars()
        .take(MAX_HISTORY_SEARCH_QUERY_CHARS)
        .collect();
    let tokens: Vec<String> = capped
        .split_whitespace()
        .map(fold_bookmark_search_text)
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return HistorySearch {
            indices: (0..entries.len()).rev().collect(),
            total: entries.len(),
        };
    }
    // Semua yang cocok dikumpulkan dulu (terbaru dulu)
    // supaya batas tampil 200 diisi kecocokan host
    // asli/judul/path lebih dulu; entri yang hanya
    // cocok lewat nama pengguna mirip domain
    // tepercaya tetap ditemukan, tetapi sesudahnya
    // (uzume), kronologis di dalam tiap kelompok.
    let mut indices: Vec<usize> = Vec::new();
    let mut demoted: Vec<usize> = Vec::new();
    for (i, (title, url)) in entries.iter().enumerate().rev() {
        match panel_search_match(title, url, &tokens) {
            Some(false) => indices.push(i),
            Some(true) => demoted.push(i),
            None => {}
        }
    }
    let total = indices.len() + demoted.len();
    indices.extend(demoted);
    indices.truncate(MAX_HISTORY_SEARCH_RESULTS);
    HistorySearch { indices, total }
}

/// Judul baris riwayat yang ditampilkan: judul apa
/// adanya, kecuali kosong/spasi saja tampil host+path
/// alamatnya (tanpa skema, query, fragment, dan tanpa
/// kredensial di authority), jadi entri tanpa judul
/// tetap bisa dikenali dan dicari lewat alamatnya.
/// Alamat yang tidak berbentuk skema://host tampil apa
/// adanya.
pub fn history_display_title(title: &str, url: &str) -> String {
    history_display_title_with(title, url, false)
}

/// history_display_title dengan sakelar selalu-punycode:
/// host IDN di judul cadangan ikut penjaga homograf yang
/// sama seperti bilah alamat.
pub fn history_display_title_with(
    title: &str,
    url: &str,
    always_punycode: bool,
) -> String {
    if !title.trim().is_empty() {
        return title.to_string();
    }
    let shown;
    let url = if strip_prefix_ci(url, "http://").is_some()
        || strip_prefix_ci(url, "https://").is_some()
    {
        shown = display_url_with(url, always_punycode);
        &shown
    } else {
        url
    };
    let Some((_, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    // Kredensial (user:pass@host) tidak pernah tampil.
    let host = authority.rsplit('@').next().unwrap_or(authority);
    if host.is_empty() {
        return url.to_string();
    }
    let path = if authority_end < rest.len() && rest.as_bytes()[authority_end] == b'/' {
        let tail = &rest[authority_end..];
        let path_end = tail.find(['?', '#']).unwrap_or(tail.len());
        &tail[..path_end]
    } else {
        ""
    };
    format!("{host}{path}")
}

/// Batas bagian "Lanjut baca" panel Riwayat: lima
/// halaman berbeda terakhir profil aktif.
pub const MAX_CONTINUE_READING: usize = 5;

/// Indeks entri "Lanjut baca" dari riwayat profil
/// aktif: entri masukan urutan tersimpan lama ke baru,
/// hasil indeks entri asli terbaru dulu, maks
/// MAX_CONTINUE_READING, alamat yang persis sama
/// hanya muncul sekali pada kunjungan terakhirnya.
/// Alamat yang beda sedikit saja (query, huruf besar,
/// garis miring akhir) adalah halaman berbeda karena
/// dedupe-nya persis per alamat, bukan per host.
/// Riwayat kosong menghasilkan daftar kosong, jadi
/// pemanggil tidak menampilkan bagian apa pun.
/// Fungsi murni di memori: tidak membaca tab privat
/// atau sekali pakai (keduanya tidak pernah masuk
/// riwayat), tidak mengubah urutan tersimpan.
pub fn continue_reading_indices(entries: &[(&str, &str)]) -> Vec<usize> {
    let mut seen: Vec<&str> = Vec::new();
    let mut indices: Vec<usize> = Vec::new();
    for (i, (_, url)) in entries.iter().enumerate().rev() {
        if seen.contains(url) {
            continue;
        }
        seen.push(url);
        indices.push(i);
        if indices.len() >= MAX_CONTINUE_READING {
            break;
        }
    }
    indices
}

/// Arti satu baris panel Riwayat: baris 0 selalu "Cari
/// riwayat", baris berikutnya "Hapus saringan" hanya
/// selama saringan aktif, atau bagian "Lanjut baca"
/// (satu baris judul bagian lalu satu baris per
/// halaman, klik membuka) hanya tanpa saringan dan
/// hanya bila ada isinya, lalu dua baris per hasil
/// yang ditampilkan (buka, lalu hapus entri ini) atau
/// satu baris kosong bila tidak ada hasil. Posisi di
/// Continue adalah posisi bagian Lanjut baca, posisi
/// di Open/Delete adalah posisi hasil tampil;
/// pemanggil memetakannya ke indeks entri asli lewat
/// peta render yang sama.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryPanelRow {
    Search,
    ClearFilter,
    ContinueHeader,
    Continue(usize),
    Empty,
    Open(usize),
    Delete(usize),
}

/// Petakan nomor baris panel Riwayat ke artinya.
/// `shown` jumlah hasil yang ditampilkan (sudah
/// dipotong batas tampil), `continue_count` jumlah
/// baris Lanjut baca (0 bila riwayat kosong),
/// `filter_active` kata kunci bukan kosong/spasi
/// saja. Selama saringan aktif bagian Lanjut baca
/// tidak pernah tampil, berapa pun `continue_count`,
/// supaya hasil saringan tidak tercampur jalan pintas
/// halaman terakhir. Baris di luar daftar None,
/// kliknya tidak melakukan apa-apa.
pub fn history_panel_row(
    row: usize,
    shown: usize,
    continue_count: usize,
    filter_active: bool,
) -> Option<HistoryPanelRow> {
    if row == 0 {
        return Some(HistoryPanelRow::Search);
    }
    let mut rest = row - 1;
    if filter_active {
        if rest == 0 {
            return Some(HistoryPanelRow::ClearFilter);
        }
        rest -= 1;
    } else if continue_count > 0 {
        if rest == 0 {
            return Some(HistoryPanelRow::ContinueHeader);
        }
        rest -= 1;
        if rest < continue_count {
            return Some(HistoryPanelRow::Continue(rest));
        }
        rest -= continue_count;
    }
    if shown == 0 {
        return (rest == 0).then_some(HistoryPanelRow::Empty);
    }
    let pos = rest / 2;
    if pos >= shown {
        return None;
    }
    Some(if rest % 2 == 0 {
        HistoryPanelRow::Open(pos)
    } else {
        HistoryPanelRow::Delete(pos)
    })
}

/// Tunjuk entri riwayat asli dari baris hasil: indeks
/// render terakhir dipakai hanya bila judul, alamat,
/// dan waktunya masih persis entri yang terlihat itu;
/// daftar bergeser di antara render dan klik dicari
/// tigaan persisnya. Tigaan identik yang ganda adalah
/// entri yang tidak bisa dibedakan, jadi yang pertama
/// ketemu aman dipakai: membuka alamat yang sama
/// persis, dan menghapus hanya menghilangkan satu dari
/// duplikat itu. Klik tidak pernah mengenai entri lain
/// diam-diam. Tidak ketemu: None.
pub fn resolve_history_index(
    entries: &[(&str, &str, u64)],
    index: usize,
    title: &str,
    url: &str,
    at_unix: u64,
) -> Option<usize> {
    if entries.get(index) == Some(&(title, url, at_unix)) {
        return Some(index);
    }
    entries.iter().position(|e| *e == (title, url, at_unix))
}

/// Batas kata kunci saring daftar bacaan: 200 karakter
/// pertama yang dipakai, sama seperti saring bookmark
/// dan riwayat.
pub const MAX_READING_SEARCH_QUERY_CHARS: usize = 200;

/// Pilihan status saringan panel Daftar bacaan, memori
/// panel saja: tidak pernah disimpan ke disk/settings,
/// dibersihkan bareng kata kunci saat panel ditutup/
/// diganti, profil diganti, atau Esc keluar saringan.
/// Urutan tampilnya di bawah baris cari: Semua, Belum
/// dibaca, Sudah dibaca (masukan Baldur).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReadingStatusFilter {
    #[default]
    All,
    Unread,
    Read,
}

impl ReadingStatusFilter {
    /// Semua pilihan, urutan tampilnya di panel.
    pub const ALL: [Self; 3] = [Self::All, Self::Unread, Self::Read];

    pub fn label(self, en: bool) -> &'static str {
        match (self, en) {
            (Self::All, false) => "Semua",
            (Self::All, true) => "All",
            (Self::Unread, false) => "Belum dibaca",
            (Self::Unread, true) => "Unread",
            (Self::Read, false) => "Sudah dibaca",
            (Self::Read, true) => "Read",
        }
    }

    /// Apakah entri berstatus `read` lolos pilihan ini.
    pub fn matches(self, read: bool) -> bool {
        match self {
            Self::All => true,
            Self::Unread => !read,
            Self::Read => read,
        }
    }
}

/// Saring daftar bacaan profil aktif menurut kata kunci
/// dan status, di memori saja: tiap kata (pisah spasi)
/// harus muncul di judul, host, atau alamat entri yang
/// sama, kata boleh cocok di bidang berbeda, aturan
/// lipat kapital dan diakritik Latin sama persis dengan
/// saring bookmark/riwayat (masukan Freya). Entri judul
/// kosong tetap ketemu lewat host dan alamatnya
/// (masukan Eir; tampilannya host+path lewat
/// history_display_title). Kata kunci kosong/spasi saja
/// menampilkan semua entri yang lolos status. Entri
/// masukan urutan tersimpan terbaru dulu dan hasil
/// mempertahankan urutan itu; urutan tersimpan tidak
/// pernah diubah. Yang dikembalikan indeks entri asli,
/// jadi baris hasil selalu menunjuk entri yang terlihat
/// itu. Kata kunci dipotong 200 karakter pertama
/// sebelum ditokenkan. Daftar bacaan memang tidak
/// pernah berisi tab privat/sekali pakai, jadi keduanya
/// tidak ikut saringan ini.
pub fn filter_reading_list(
    entries: &[(&str, &str, bool)],
    query: &str,
    status: ReadingStatusFilter,
) -> Vec<usize> {
    let capped: String = query
        .chars()
        .take(MAX_READING_SEARCH_QUERY_CHARS)
        .collect();
    let tokens: Vec<String> = capped
        .split_whitespace()
        .map(fold_bookmark_search_text)
        .filter(|t| !t.is_empty())
        .collect();
    let mut out: Vec<usize> = Vec::new();
    for (i, (title, url, read)) in entries.iter().enumerate() {
        if !status.matches(*read) {
            continue;
        }
        if tokens.is_empty() {
            out.push(i);
            continue;
        }
        let title_fold = fold_bookmark_search_text(title);
        let host_fold = host_of(url)
            .map(|h| fold_bookmark_search_text(&h))
            .unwrap_or_default();
        // Kata sandi userinfo tidak ikut dicari: mengetiknya
        // tidak boleh menemukan entri ini.
        let url_fold = fold_bookmark_search_text(&strip_url_password(url));
        let alias_fold = fold_bookmark_search_text(&idn_search_alias(url));
        if tokens.iter().all(|t| {
            title_fold.contains(t.as_str())
                || host_fold.contains(t.as_str())
                || url_fold.contains(t.as_str())
                || alias_fold.contains(t.as_str())
        }) {
            out.push(i);
        }
    }
    out
}

/// Arti satu baris panel Daftar bacaan: baris 0 selalu
/// "Cari daftar bacaan", tiga baris berikutnya pilihan
/// status Semua/Belum dibaca/Sudah dibaca, baris
/// berikutnya "Hapus saringan" hanya selama saringan
/// aktif (kata kunci bukan kosong/spasi saja atau
/// status bukan Semua), lalu tiga baris per hasil
/// (buka, tandai sudah/belum dibaca, hapus) atau satu
/// baris kosong bila tidak ada hasil. Posisi di
/// Open/Mark/Remove adalah posisi hasil tersaring;
/// pemanggil memetakannya ke indeks entri asli lewat
/// peta render yang sama.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadingPanelRow {
    Search,
    StatusOption(ReadingStatusFilter),
    ClearFilter,
    Empty,
    Open(usize),
    Mark(usize),
    Remove(usize),
}

/// Petakan nomor baris panel Daftar bacaan ke artinya.
/// `matched` jumlah hasil tersaring, `filter_active`
/// kata kunci bukan kosong/spasi saja atau status
/// bukan Semua. Baris di luar daftar None, kliknya
/// tidak melakukan apa-apa.
pub fn reading_panel_row(
    row: usize,
    matched: usize,
    filter_active: bool,
) -> Option<ReadingPanelRow> {
    if row == 0 {
        return Some(ReadingPanelRow::Search);
    }
    let mut rest = row - 1;
    if rest < ReadingStatusFilter::ALL.len() {
        return Some(ReadingPanelRow::StatusOption(
            ReadingStatusFilter::ALL[rest],
        ));
    }
    rest -= ReadingStatusFilter::ALL.len();
    if filter_active {
        if rest == 0 {
            return Some(ReadingPanelRow::ClearFilter);
        }
        rest -= 1;
    }
    if matched == 0 {
        return (rest == 0).then_some(ReadingPanelRow::Empty);
    }
    let pos = rest / 3;
    if pos >= matched {
        return None;
    }
    Some(match rest % 3 {
        0 => ReadingPanelRow::Open(pos),
        1 => ReadingPanelRow::Mark(pos),
        _ => ReadingPanelRow::Remove(pos),
    })
}

/// Tunjuk entri daftar bacaan asli dari baris hasil
/// tersaring: indeks render terakhir dipakai hanya bila
/// judul, alamat, waktu tambah, dan status dibacanya
/// masih persis entri yang terlihat itu; daftar
/// bergeser di antara render dan klik dicari empatan
/// persisnya dan hanya diterima bila tunggal, pola
/// hapus bookmark (masukan Khonsu). Jadi membuka,
/// menandai, atau menghapus hasil saringan tidak
/// pernah mengenai entri lain diam-diam, termasuk
/// entri yang statusnya sudah berubah sesudah render.
/// Tidak ketemu atau ganda: None, pemanggil tidak
/// melakukan apa-apa dan daftar disegarkan render
/// berikutnya.
pub fn resolve_reading_index(
    entries: &[(&str, &str, u64, bool)],
    index: usize,
    title: &str,
    url: &str,
    added_unix: u64,
    read: bool,
) -> Option<usize> {
    if entries.get(index) == Some(&(title, url, added_unix, read)) {
        return Some(index);
    }
    let mut found = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| **e == (title, url, added_unix, read))
        .map(|(i, _)| i);
    match (found.next(), found.next()) {
        (Some(i), None) => Some(i),
        _ => None,
    }
}

/// Angka hitungan panel dengan pemisah ribuan: titik
/// buat Indonesia (1.483), koma buat Inggris (1,483).
pub fn format_grouped_count(n: usize, en: bool) -> String {
    let sep = if en { ',' } else { '.' };
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

/// Hasil klasifikasi input view-source: yang diketik manual di
/// address bar.
#[derive(Debug, PartialEq, Eq)]
pub enum ViewSourceInput {
    /// view-source:http:// atau view-source:https://, diteruskan
    /// sebagai alamat (awalan dinormalkan huruf kecil, isi
    /// persis seperti diketik).
    Open(String),
    /// view-source: skema lain: ditolak, bukan jadi pencarian.
    Rejected,
}

/// Klasifikasi input yang diawali view-source: (huruf besar
/// boleh). Input tanpa awalan itu None, bukan urusan fungsi ini.
pub fn typed_view_source(input: &str) -> Option<ViewSourceInput> {
    let inner = strip_prefix_ci(input.trim(), "view-source:")?;
    Some(if is_http_url(inner) {
        // Host IDN di dalamnya ikut dikanonisasi jadi punycode;
        // yang tidak sah ditolak seperti skema lain.
        match canonicalize_typed_http(inner) {
            Some(url) => ViewSourceInput::Open(format!("view-source:{url}")),
            None => ViewSourceInput::Rejected,
        }
    } else {
        ViewSourceInput::Rejected
    })
}

/// URL view-source: yang boleh dinavigasikan WebView (handler
/// navigasi): hanya yang isinya http/https.
pub fn is_view_source_url(url: &str) -> bool {
    matches!(typed_view_source(url), Some(ViewSourceInput::Open(_)))
}

/// Skema eksplisit di awal input, mis. "javascript:..." -> Some.
/// Bentuk host:port ("localhost:8080", "myserver:8080/x",
/// "example.com:8443") bukan skema: sesudah titik dua angka port.
fn typed_scheme(s: &str) -> Option<&str> {
    let (scheme, rest) = s.split_once(':')?;
    // user:pass@host: titik dua pertama itu pemisah kata sandi
    // userinfo, bukan skema
    if rest.split(['/', '?', '#']).next().unwrap_or("").contains('@') {
        return None;
    }
    if scheme.is_empty()
        || !scheme.chars().next().unwrap().is_ascii_alphabetic()
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }
    // host:port atau host:port/path: angka port valid sesudah titik dua
    let port_part = rest.split(['/', '?', '#']).next().unwrap_or("");
    if !port_part.is_empty()
        && port_part.chars().all(|c| c.is_ascii_digit())
        && port_part.parse::<u32>().map(|p| (1..=65535).contains(&p)).unwrap_or(false)
        && !scheme.contains('.')
    {
        return None;
    }
    if port_part.chars().all(|c| c.is_ascii_digit()) && !port_part.is_empty() && scheme.contains('.') {
        // example.com:8080 juga host:port, bukan skema "example.com"
        if port_part.parse::<u32>().map(|p| (1..=65535).contains(&p)).unwrap_or(false) {
            return None;
        }
    }
    Some(scheme)
}

/// Ekstensi file umum yang bukan TLD: "file.txt" itu nama file yang
/// dicari orang, bukan host. Ekstensi yang juga TLD asli (zip, mov)
/// sengaja tidak masuk daftar, domainnya tetap bisa dibuka.
const FILE_EXTENSIONS: &[&str] = &[
    "txt", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "csv", "json",
    "xml", "html", "htm", "md", "log", "bak", "tmp", "exe", "msi", "dmg",
    "iso", "jpg", "jpeg", "png", "gif", "webp", "svg", "mp3", "mp4", "wav",
    "avi", "mkv", "tar", "gz", "bz2", "xz", "7z", "rar", "rs", "py", "js",
    "ts", "css", "apk", "deb", "rpm",
];

/// Kalau input berbentuk host yang layak dibuka, kembalikan skemanya:
/// http buat localhost, IP lokal/privat, dan host intranet satu label
/// berport; https buat domain publik dan IP publik. Selain itu None,
/// input jadi pencarian (nama file, angka desimal, kata tunggal).
fn host_scheme(s: &str) -> Option<&'static str> {
    if s.contains(char::is_whitespace) {
        return None;
    }
    let authority = s.split(['/', '?', '#']).next().unwrap_or("");
    // user@example.com tanpa port dan tanpa kata sandi itu alamat
    // email, jadi pencarian (kasus Bragi). user:pass@host dan
    // user@host:port tetap host beruserinfo.
    if let Some((userinfo, sesudah)) = authority.rsplit_once('@') {
        if !userinfo.contains(':') && !sesudah.contains(':') {
            return None;
        }
    }
    let hostport = authority.rsplit('@').next().unwrap_or("");
    if hostport.is_empty() {
        return None;
    }
    // IPv6 berkurung, boleh berport: [::1], [::1]:8080
    if let Some(rest) = hostport.strip_prefix('[') {
        let (inside, after) = rest.split_once(']')?;
        if !inside.contains(':')
            || !inside.chars().all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.'))
        {
            return None;
        }
        if after.is_empty() {
            return Some("http");
        }
        let port = after.strip_prefix(':')?;
        return valid_port(port).then_some("http");
    }
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => (h, Some(p)),
        _ => (hostport, None),
    };
    if let Some(p) = port {
        if !valid_port(p) {
            return None;
        }
    }
    let host = host.strip_suffix('.').unwrap_or(host); // trailing dot sah
    if host.is_empty() || host.starts_with('.') || host.contains("..") {
        return None;
    }
    if host.eq_ignore_ascii_case("localhost") {
        return Some("http");
    }
    let labels: Vec<&str> = host.split('.').collect();
    let label_ok = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    if !labels.iter().all(|l| label_ok(l)) {
        return None;
    }
    // IPv4: empat label angka 0-255. Angka bertitik lain (1.5, 1.2.3,
    // 999.1.1.1) bukan host, jadi pencarian.
    if labels.iter().all(|l| l.chars().all(|c| c.is_ascii_digit())) {
        if labels.len() != 4 {
            return None;
        }
        let octets: Vec<u32> = labels.iter().map(|l| l.parse().unwrap_or(999)).collect();
        if octets.iter().any(|o| *o > 255) {
            return None;
        }
        let private = octets[0] == 127
            || octets[0] == 10
            || (octets[0] == 172 && (16..=31).contains(&octets[1]))
            || (octets[0] == 192 && octets[1] == 168)
            || (octets[0] == 169 && octets[1] == 254);
        return Some(if private { "http" } else { "https" });
    }
    if labels.len() == 1 {
        // Satu label cuma host kalau berport (intranet); kata tunggal
        // tanpa port itu pencarian.
        return port.map(|_| "http");
    }
    let tld = labels[labels.len() - 1].to_ascii_lowercase();
    // TLD IDN bentuk kanonisnya xn--... (sudah divalidasi
    // canonicalize_host sebelum sampai sini dari address bar).
    let tld_idn = tld.starts_with("xn--") && tld.len() > 4;
    if !tld_idn
        && (tld.len() < 2
            || !tld.chars().all(|c| c.is_ascii_alphabetic())
            || FILE_EXTENSIONS.contains(&tld.as_str()))
    {
        return None;
    }
    Some("https")
}

fn valid_port(p: &str) -> bool {
    !p.is_empty()
        && p.chars().all(|c| c.is_ascii_digit())
        && p.parse::<u32>().map(|n| (1..=65535).contains(&n)).unwrap_or(false)
}

/// Normalisasi host IDN address bar jadi punycode xn--
/// (RFC 3492 murni, tanpa crate/dependensi baru, tanpa
/// proses/renderer/fetch: transformasi teks lokal sekali
/// saat klasifikasi). Ini BUKAN UTS46/IDNA2008 penuh:
/// tidak ada tabel Unicode lengkap, jadi pemetaan hanya
/// huruf kecil (char::to_lowercase), titik Unicode
/// (U+3002/U+FF0E/U+FF61) jadi titik, dan karakter
/// fullwidth U+FF01..U+FF5E jadi ASCII; ß tetap ß
/// (nontransitional). Karakter kontrol, spasi, format/
/// bidi tak terlihat, private-use, noncharacter, tanda
/// baca blok umum, dan label campuran RTL+Latin ditolak.
/// Yang ditolak jatuh ke pencarian, tidak diperbaiki
/// diam-diam. Label xn-- yang diketik wajib lolos
/// decode + validasi + encode ulang persis sama, jadi
/// tidak pernah di-encode dobel dan tidak bisa
/// menyembunyikan karakter terlarang. Batas DNS ditegakkan
/// sesudah encode: label maks 63 byte, host maks 253
/// karakter tanpa titik akar di akhir (titik akar sah
/// dan dipertahankan).

/// Apakah host di authority input perlu kanonisasi IDN:
/// ada karakter non-ASCII atau label berawalan xn--.
fn authority_host_needs_idn(s: &str) -> bool {
    let authority = s.split(['/', '?', '#']).next().unwrap_or("");
    let hostport = authority.rsplit('@').next().unwrap_or("");
    if hostport.starts_with('[') {
        return false; // IPv6 berkurung, bukan IDN
    }
    let host = match hostport.rsplit_once(':') {
        Some((h, _)) if !h.contains(':') => h,
        _ => hostport,
    };
    !host.is_ascii()
        || host
            .split('.')
            .any(|l| l.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("xn--")))
}

/// Kanonisasi host di authority input tanpa skema
/// ("münchen.de/x" -> "xn--mnchen-3ya.de/x"). Userinfo,
/// port, path, query, fragment persis apa adanya.
/// None = host IDN/xn-- tidak sah, pemanggil menjadikan
/// pencarian.
fn canonicalize_authority_host(s: &str) -> Option<String> {
    let authority_end = s.find(['/', '?', '#']).unwrap_or(s.len());
    let (authority, rest) = s.split_at(authority_end);
    let (userinfo, hostport) = match authority.rsplit_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, authority),
    };
    if hostport.starts_with('[') {
        return Some(s.to_string());
    }
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => (h, Some(p)),
        _ => (hostport, None),
    };
    let canonical = canonicalize_host(host)?;
    let mut out = String::with_capacity(s.len());
    if let Some(u) = userinfo {
        out.push_str(u);
        out.push('@');
    }
    out.push_str(&canonical);
    if let Some(p) = port {
        out.push(':');
        out.push_str(p);
    }
    out.push_str(rest);
    Some(out)
}

/// Kanonisasi host IDN pada URL http/https yang diketik
/// utuh (skema boleh huruf besar, dipertahankan persis).
/// Host ASCII biasa tidak disentuh sama sekali.
fn canonicalize_typed_http(s: &str) -> Option<String> {
    let (scheme, rest) = s.split_once("://")?;
    if !authority_host_needs_idn(rest) {
        return Some(s.to_string());
    }
    Some(format!("{scheme}://{}", canonicalize_authority_host(rest)?))
}

/// Host unicode/xn-- jadi bentuk kanonis ASCII huruf
/// kecil. None bila ada label tidak sah atau batas DNS
/// terlampaui.
fn canonicalize_host(host: &str) -> Option<String> {
    let (core, trailing_dot) = match host.strip_suffix(['.', '\u{3002}', '\u{ff0e}', '\u{ff61}']) {
        Some(c) => (c, true),
        None => (host, false),
    };
    if core.is_empty() {
        return None;
    }
    let mut labels = Vec::new();
    for raw in core.split(['.', '\u{3002}', '\u{ff0e}', '\u{ff61}']) {
        labels.push(canonicalize_label(raw)?);
    }
    let joined = labels.join(".");
    if joined.len() > 253 {
        return None;
    }
    Some(if trailing_dot {
        format!("{joined}.")
    } else {
        joined
    })
}

fn canonicalize_label(raw: &str) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    // Fullwidth jadi ASCII dulu (pemetaan UTS46 yang murah
    // dan pasti), sisanya huruf kecil.
    let lowered: String = raw
        .chars()
        .map(|c| {
            if ('\u{ff01}'..='\u{ff5e}').contains(&c) {
                char::from_u32(c as u32 - 0xfee0).unwrap_or(c)
            } else {
                c
            }
        })
        .flat_map(char::to_lowercase)
        .collect();
    if lowered.starts_with('-') || lowered.ends_with('-') {
        return None;
    }
    if let Some(suffix) = lowered.strip_prefix("xn--") {
        // Sudah punycode: jangan encode ulang. Wajib decode,
        // hasil decode lolos validasi label unicode yang
        // sama, dan encode ulangnya persis label ini.
        if suffix.is_empty() || lowered.len() > 63 {
            return None;
        }
        let decoded = punycode_decode(suffix)?;
        if decoded.is_ascii() || !valid_unicode_label(&decoded) {
            return None;
        }
        let reencoded = format!("xn--{}", punycode_encode(&decoded)?);
        return (reencoded == lowered).then_some(lowered);
    }
    if lowered.is_ascii() {
        let ok = lowered.len() <= 63
            && lowered
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-');
        return ok.then_some(lowered);
    }
    if !valid_unicode_label(&lowered) {
        return None;
    }
    let encoded = format!("xn--{}", punycode_encode(&lowered)?);
    (encoded.len() <= 63).then_some(encoded)
}

/// Validasi label unicode sebelum encode (atau sesudah
/// decode label xn--): cakupan jujur di komentar blok
/// IDN di atas, bukan tabel IDNA penuh.
fn valid_unicode_label(label: &str) -> bool {
    let mut chars = label.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if first == '-' || label.ends_with('-') || is_combining_mark(first) {
        return false;
    }
    // Tanpa tabel NFC, diakritik Latin/Yunani/Kiril yang
    // terurai (e + U+0301) akan ter-encode beda dari bentuk
    // gabungnya (é): jadikan pencarian, jangan navigasi ke
    // host yang salah. Tanda gabung aksara lain (Arab,
    // Ibrani, Indic) tetap sah.
    let mut prev: Option<char> = None;
    for c in label.chars() {
        if ('\u{0300}'..='\u{036f}').contains(&c)
            && prev.is_some_and(|p| {
                p.is_ascii_alphabetic()
                    || ('\u{00c0}'..='\u{024f}').contains(&p)
                    || ('\u{0370}'..='\u{03ff}').contains(&p)
                    || ('\u{0400}'..='\u{04ff}').contains(&p)
            })
        {
            return false;
        }
        prev = Some(c);
    }
    let has_rtl = label.chars().any(is_rtl_char);
    if has_rtl {
        // Aturan bidi sederhana: label RTL diawali karakter
        // RTL dan tidak mencampur huruf Latin (homograf
        // campuran aksara jadi pencarian, bukan navigasi).
        if !is_rtl_char(first)
            || label
                .chars()
                .any(|c| c.is_ascii_alphabetic() || ('\u{00c0}'..='\u{024f}').contains(&c))
        {
            return false;
        }
    }
    label.chars().all(|c| {
        if c.is_ascii() {
            return c.is_ascii_alphanumeric() || c == '-';
        }
        let cp = c as u32;
        if c.is_control() || c.is_whitespace() || cp & 0xfffe == 0xfffe {
            return false;
        }
        // U+3005/U+3007 sah di label Jepang; sisa blok
        // simbol/tanda baca CJK ditolak.
        if (0x3000..=0x303f).contains(&cp) {
            return matches!(cp, 0x3005 | 0x3007);
        }
        !matches!(cp,
            0x00ad | 0x061c | 0x180e | 0x200b..=0x200f | 0x202a..=0x202e
            | 0x2060..=0x2064 | 0x2066..=0x206f | 0xfeff | 0xfff9..=0xfffb
            | 0xfe00..=0xfe0f | 0xe0100..=0xe01ef | 0xe0000..=0xe0fff
            | 0xe000..=0xf8ff | 0xf0000..=0xffffd | 0x100000..=0x10fffd
            | 0xfdd0..=0xfdef
            | 0x2000..=0x206f | 0x2e00..=0x2e7f
            | 0xff01..=0xff0f | 0xff1a..=0xff20 | 0xff3b..=0xff40
            | 0xff5b..=0xff65 | 0xff66..=0xffdc
            | 0x1100..=0x11ff | 0xa960..=0xa97f | 0xd7b0..=0xd7ff)
    })
}

fn is_rtl_char(c: char) -> bool {
    matches!(c as u32,
        0x0590..=0x05ff | 0x0600..=0x06ff | 0x0750..=0x077f
        | 0x08a0..=0x08ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff)
}

fn is_combining_mark(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036f | 0x0483..=0x0489 | 0x0591..=0x05bd | 0x064b..=0x065f
        | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0xfe20..=0xfe2f)
}

/// Punycode RFC 3492 (parameter IDNA: base 36, tmin 1,
/// tmax 26, skew 38, damp 700, bias awal 72, n awal 128).
/// Encode label yang sudah divalidasi; None hanya bila
/// hitungan meluap.
fn punycode_encode(label: &str) -> Option<String> {
    fn digit(d: u32) -> char {
        match d {
            0..=25 => char::from_u32('a' as u32 + d).unwrap(),
            _ => char::from_u32('0' as u32 + d - 26).unwrap(),
        }
    }
    let chars: Vec<char> = label.chars().collect();
    let mut out: String = chars.iter().filter(|c| c.is_ascii()).collect();
    let basic = out.len();
    if basic > 0 {
        out.push('-');
    }
    let mut n: i64 = 128;
    let mut delta: i64 = 0;
    let mut bias: i64 = 72;
    let mut handled = basic;
    while handled < chars.len() {
        let m = chars
            .iter()
            .map(|c| *c as i64)
            .filter(|cp| *cp >= n)
            .min()?;
        delta = delta.checked_add((m - n).checked_mul(handled as i64 + 1)?)?;
        n = m;
        for c in &chars {
            let cp = *c as i64;
            if cp < n {
                delta = delta.checked_add(1)?;
            } else if cp == n {
                let mut q = delta;
                let mut k: i64 = 36;
                loop {
                    let t = if k <= bias {
                        1
                    } else if k >= bias + 26 {
                        26
                    } else {
                        k - bias
                    };
                    if q < t {
                        break;
                    }
                    out.push(digit((t + (q - t) % (36 - t)) as u32));
                    q = (q - t) / (36 - t);
                    k += 36;
                }
                out.push(digit(q as u32));
                bias = punycode_adapt(delta, handled as i64 + 1, handled == basic);
                delta = 0;
                handled += 1;
            }
        }
        delta = delta.checked_add(1)?;
        n = n.checked_add(1)?;
    }
    Some(out)
}

/// Decode suffix label xn-- (tanpa awalan). None bila
/// karakter di luar alfabet punycode, hitungan meluap,
/// atau hasil decode bukan scalar Unicode sah.
fn punycode_decode(suffix: &str) -> Option<String> {
    fn value(c: char) -> Option<i64> {
        match c {
            'a'..='z' => Some(c as i64 - 'a' as i64),
            '0'..='9' => Some(c as i64 - '0' as i64 + 26),
            _ => None,
        }
    }
    let (basic, mut rest) = match suffix.rsplit_once('-') {
        Some((b, r)) => (b, r),
        None => ("", suffix),
    };
    if !basic
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return None;
    }
    let mut out: Vec<char> = basic.chars().collect();
    let mut n: i64 = 128;
    let mut i: i64 = 0;
    let mut bias: i64 = 72;
    while !rest.is_empty() {
        let old_i = i;
        let mut w: i64 = 1;
        let mut k: i64 = 36;
        loop {
            let mut it = rest.chars();
            let c = it.next()?;
            rest = it.as_str();
            let digit = value(c)?;
            i = i.checked_add(digit.checked_mul(w)?)?;
            let t = if k <= bias {
                1
            } else if k >= bias + 26 {
                26
            } else {
                k - bias
            };
            if digit < t {
                break;
            }
            w = w.checked_mul(36 - t)?;
            k += 36;
            if k > 36 * 64 {
                return None; // suffix maks 59 char, ini pasti rusak
            }
        }
        let len = out.len() as i64 + 1;
        bias = punycode_adapt(i - old_i, len, old_i == 0);
        n = n.checked_add(i / len)?;
        i %= len;
        let c = char::from_u32(u32::try_from(n).ok()?)?;
        out.insert(usize::try_from(i).ok()?, c);
        i += 1;
    }
    Some(out.into_iter().collect())
}

fn punycode_adapt(mut delta: i64, num_points: i64, first: bool) -> i64 {
    delta = if first { delta / 700 } else { delta / 2 };
    delta += delta / num_points;
    let mut k = 0;
    while delta > (36 - 1) * 26 / 2 {
        delta /= 36 - 1;
        k += 36;
    }
    k + (36 * delta) / (delta + 38)
}

/// Tampilan host IDN dengan penjaga homograf. Bentuk yang
/// disimpan, dibuka, dan disalin selalu kanonis xn--;
/// unicode di sini hanya lapisan tampilan permukaan baca
/// (bilah alamat, cari tab, panel riwayat/bookmark/bacaan,
/// saran alamat). Keputusan per label: satu label ragu
/// tetap xn--, label aman di host yang sama tetap unicode.
///
/// Label xn-- hanya ditampilkan unicode bila decode-nya
/// lolos validasi label yang sama seperti saat diketik,
/// encode ulangnya persis bentuk kanonisnya, dan hasil
/// decode huruf kecilnya lolos penjaga homograf:
/// - campuran Latin dengan aksara lain ditolak, kecuali
///   Han/Hiragana/Katakana/Hangul (campuran Jepang dan
///   brand Latin yang sah); campuran aksara lain apa pun
///   dalam satu label juga ditolak, kecuali kombinasi
///   Han+Hiragana+Katakana dan Han+Hangul;
/// - label satu aksara Kiril/Yunani/Armenia yang semua
///   hurufnya mirip visual huruf Latin tetap xn--;
/// - emoji/simbol, tanda gabung umum (U+0300..U+036F dan
///   kerabatnya), karakter tak terlihat/bidi/ZWJ/ZWNJ/
///   pemilih variasi, aksara yang tidak dikenal tabel
///   kecil di bawah, dan label RTL berangka tetap xn--.
/// Angka ASCII dan tanda hubung netral, tidak menyelamatkan
/// campuran aksara. Ini penjaga tampilan yang sengaja
/// konservatif, bukan tabel confusable/UTS46/IDNA penuh:
/// ragu berarti xn--, bukan tebakan unicode.
///
/// Host unicode mentah dari data lama diperlakukan sama:
/// aman tampil unicode huruf kecil, ragu tampil bentuk
/// kanonis xn-- hasil encode-nya. Label xn-- rusak tidak
/// pernah ditampilkan sebagai unicode karangan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IdnScript {
    Latin,
    Cyrillic,
    Greek,
    Armenian,
    Georgian,
    Hebrew,
    Arabic,
    Syriac,
    Thaana,
    Nko,
    Devanagari,
    Bengali,
    Gurmukhi,
    Gujarati,
    Oriya,
    Tamil,
    Telugu,
    Kannada,
    Malayalam,
    Sinhala,
    Thai,
    Lao,
    Tibetan,
    Myanmar,
    Ethiopic,
    Mongolian,
    Khmer,
    Han,
    Hiragana,
    Katakana,
    Hangul,
}

/// Aksara satu karakter menurut blok Unicode-nya. Tabel
/// kecil yang disengaja: aksara di luar daftar (mis.
/// Cherokee dan Coptic yang mirip Latin, jamo Hangul,
/// halfwidth katakana) menghasilkan None dan labelnya
/// tetap punycode.
fn idn_script(c: char) -> Option<IdnScript> {
    use IdnScript::*;
    Some(match c as u32 {
        0x0041..=0x005a | 0x0061..=0x007a | 0x00c0..=0x00ff | 0x0100..=0x024f
        | 0x1e00..=0x1eff => Latin,
        0x0370..=0x03ff | 0x1f00..=0x1fff => Greek,
        0x0400..=0x04ff | 0x0500..=0x052f | 0x1c80..=0x1c8f | 0xa640..=0xa69f => {
            Cyrillic
        }
        0x0530..=0x058f => Armenian,
        0x0590..=0x05ff => Hebrew,
        0x0600..=0x06ff | 0x0750..=0x077f | 0x08a0..=0x08ff => Arabic,
        0x0700..=0x074f => Syriac,
        0x0780..=0x07bf => Thaana,
        0x07c0..=0x07ff => Nko,
        0x0900..=0x097f => Devanagari,
        0x0980..=0x09ff => Bengali,
        0x0a00..=0x0a7f => Gurmukhi,
        0x0a80..=0x0aff => Gujarati,
        0x0b00..=0x0b7f => Oriya,
        0x0b80..=0x0bff => Tamil,
        0x0c00..=0x0c7f => Telugu,
        0x0c80..=0xcff => Kannada,
        0x0d00..=0x0d7f => Malayalam,
        0x0d80..=0x0dff => Sinhala,
        0x0e00..=0x0e7f => Thai,
        0x0e80..=0x0eff => Lao,
        0x0f00..=0x0fff => Tibetan,
        0x1000..=0x109f => Myanmar,
        0x10a0..=0x10ff | 0x1c90..=0x1cbf | 0x2d00..=0x2d2f => Georgian,
        0x1200..=0x137f => Ethiopic,
        0x1780..=0x17ff => Khmer,
        0x1800..=0x18af => Mongolian,
        0x3005 | 0x3007 | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff
        | 0x20000..=0x2fa1f => Han,
        0x3040..=0x309f => Hiragana,
        0x30a0..=0x30ff | 0x31f0..=0x31ff => Katakana,
        0xac00..=0xd7af => Hangul,
        _ => return None,
    })
}

/// Huruf Kiril/Yunani/Armenia huruf kecil yang tampil
/// mirip huruf Latin. Label satu aksara yang semua
/// hurufnya dari daftar ini tetap punycode walau tidak
/// dicampur Latin sama sekali.
fn idn_latin_lookalike(c: char) -> bool {
    matches!(
        c,
        // Kiril: а е о р с у х ѕ і ј һ
        '\u{0430}' | '\u{0435}' | '\u{043e}' | '\u{0440}' | '\u{0441}'
            | '\u{0443}' | '\u{0445}' | '\u{0455}' | '\u{0456}' | '\u{0458}'
            | '\u{04bb}'
            // Yunani: α γ ε η ι κ μ ν ο ρ τ υ χ ω ϲ ϳ
            | '\u{03b1}' | '\u{03b3}' | '\u{03b5}' | '\u{03b7}' | '\u{03b9}'
            | '\u{03ba}' | '\u{03bc}' | '\u{03bd}' | '\u{03bf}' | '\u{03c1}'
            | '\u{03c4}' | '\u{03c5}' | '\u{03c7}' | '\u{03c9}' | '\u{03f2}'
            | '\u{03f3}'
            // Armenia: ա ե հ ի մ ն ո պ ս տ ր ց օ ֆ
            | '\u{0561}' | '\u{0565}' | '\u{0570}' | '\u{056b}' | '\u{0574}'
            | '\u{0576}' | '\u{0578}' | '\u{057a}' | '\u{057d}' | '\u{057f}'
            | '\u{0580}' | '\u{0581}' | '\u{0585}' | '\u{0586}'
    )
}

/// Apakah label unicode huruf kecil aman ditampilkan apa
/// adanya menurut penjaga homograf di atas.
fn idn_display_safe(label: &str) -> bool {
    use IdnScript::*;
    let mut scripts: Vec<IdnScript> = Vec::new();
    let mut has_digit = false;
    let mut letters = 0usize;
    let mut lookalikes = 0usize;
    for c in label.chars() {
        if c.is_ascii() {
            match c {
                '0'..='9' => has_digit = true,
                '-' => {}
                'a'..='z' => {
                    letters += 1;
                    if !scripts.contains(&Latin) {
                        scripts.push(Latin);
                    }
                }
                // Tanda baca ASCII lain bukan label sah.
                _ => return false,
            }
            continue;
        }
        let cp = c as u32;
        // Tanda gabung umum, tak terlihat, bidi, ZWJ/ZWNJ,
        // pemilih variasi, private-use, noncharacter, dan
        // simbol Latin-1 (termasuk µ yang mirip mu Yunani
        // serta ×/÷) selalu ragu: tetap punycode. Tanda
        // gabung khas aksara (harakat Arab, titik Ibrani,
        // tanda vokal Indic) lolos lewat blok aksaranya.
        if matches!(cp,
            0x00a0..=0x00bf | 0x00d7 | 0x00f7 | 0x0300..=0x036f
            | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x200b..=0x200f
            | 0x202a..=0x202e | 0x2060..=0x206f | 0x20d0..=0x20ff
            | 0xfe00..=0xfe0f | 0xfe20..=0xfe2f | 0xfeff
            | 0xe000..=0xf8ff | 0xe0100..=0xe01ef)
            || cp & 0xfffe == 0xfffe
        {
            return false;
        }
        // Hanya huruf, tanda khas aksara, dan angka aksara
        // yang boleh tampil; emoji/simbol/tanda baca blok
        // mana pun tetap punycode.
        let Some(script) = idn_script(c) else {
            return false;
        };
        if c.is_alphabetic() {
            letters += 1;
            if idn_latin_lookalike(c) {
                lookalikes += 1;
            }
        } else if c.is_numeric() {
            has_digit = true;
        } else if !matches!(cp,
            0x0483..=0x0489 | 0x0591..=0x05bd | 0x05bf | 0x05c1..=0x05c2
            | 0x05c4..=0x05c7 | 0x0610..=0x061a | 0x064b..=0x065f
            | 0x0670 | 0x06d6..=0x06dc | 0x06df..=0x06e4
            | 0x06e7..=0x06e8 | 0x06ea..=0x06ed | 0x0711
            | 0x0730..=0x074a            | 0x08d3..=0x0902 | 0x093a | 0x093c | 0x0941..=0x0948
            | 0x094d | 0x0951..=0x0957 | 0x0962..=0x0963
            | 0x0981 | 0x09bc | 0x09c1..=0x09c4 | 0x09cd
            | 0x09e2..=0x09e3 | 0x0a01..=0x0a02 | 0x0a3c
            | 0x0a41..=0x0a42 | 0x0a47..=0x0a48 | 0x0a4b..=0x0a4d
            | 0x0a51 | 0x0a70..=0x0a71 | 0x0a75 | 0x0a81..=0x0a82
            | 0x0abc | 0x0ac1..=0x0ac5 | 0x0ac7..=0x0ac8 | 0x0acd
            | 0x0ae2..=0x0ae3 | 0x0b01 | 0x0b3c | 0x0b3f
            | 0x0b41..=0x0b44 | 0x0b4d | 0x0b56 | 0x0b62..=0x0b63
            | 0x0b82 | 0x0bc0 | 0x0bcd | 0x0c00 | 0x0c3e..=0x0c40
            | 0x0c46..=0x0c48 | 0x0c4a..=0x0c4d | 0x0c55..=0x0c56
            | 0x0c62..=0x0c63 | 0x0c81 | 0x0cbc | 0x0cbf | 0x0cc6
            | 0x0ccc..=0x0ccd | 0x0ce2..=0x0ce3 | 0x0d01
            | 0x0d41..=0x0d44 | 0x0d4d | 0x0d62..=0x0d63
            | 0x0dca | 0x0dd2..=0x0dd4 | 0x0dd6 | 0x0e31
            | 0x0e34..=0x0e3a | 0x0e47..=0x0e4e | 0x0eb1
            | 0x0eb4..=0x0eb9 | 0x0ebb..=0x0ebc | 0x0ec8..=0x0ecd
            | 0x0f18..=0x0f19 | 0x0f35 | 0x0f37 | 0x0f39
            | 0x0f71..=0x0f7e | 0x0f80..=0x0f84 | 0x0f86..=0x0f87
            | 0x0f8d..=0x0f97 | 0x0f99..=0x0fbc | 0x0fc6
            | 0x102d..=0x1030 | 0x1032..=0x1037 | 0x1039..=0x103a
            | 0x103d..=0x103e | 0x1058..=0x1059 | 0x105e..=0x1060
            | 0x1071..=0x1074 | 0x1082 | 0x1085..=0x1086 | 0x108d
            | 0x109d | 0x135d..=0x135f | 0x17b4..=0x17b5
            | 0x17b7..=0x17bd | 0x17c6 | 0x17c9..=0x17d3 | 0x17dd
            | 0x180b..=0x180d | 0x18a9)
        {
            return false;
        }
        if !scripts.contains(&script) {
            scripts.push(script);
        }
    }
    if letters == 0 || scripts.is_empty() {
        return false;
    }
    // Label RTL berangka urutan visualnya mudah menipu
    // (angka bisa tampak di sisi label yang salah).
    if has_digit
        && scripts
            .iter()
            .any(|s| matches!(s, Hebrew | Arabic | Syriac | Thaana | Nko))
    {
        return false;
    }
    // Seluruh label mirip kata Latin: tetap punycode.
    if scripts.len() == 1
        && matches!(scripts[0], Cyrillic | Greek | Armenian)
        && lookalikes == letters
    {
        return false;
    }
    if scripts.len() == 1 {
        return true;
    }
    // Campuran Jepang yang sah, Han+Hangul, dan Latin
    // dengan aksara CJK saja yang boleh; campuran lain
    // (termasuk Latin+Kiril/Yunani/Armenia) tetap xn--.
    scripts
        .iter()
        .all(|s| matches!(s, Han | Hiragana | Katakana | Latin))
        || scripts
            .iter()
            .all(|s| matches!(s, Han | Hangul | Latin))
}

/// Satu label host buat ditampilkan: unicode hanya bila
/// lolos penjaga homograf (dan sakelar selalu-punycode
/// mati), selain itu bentuk kanonis xn--. Label ASCII
/// biasa dan label xn-- rusak tampil apa adanya.
fn idn_display_label(label: &str, always_punycode: bool) -> String {
    if always_punycode {
        return canonicalize_label(label).unwrap_or_else(|| label.to_string());
    }
    if label
        .get(..4)
        .is_some_and(|p| p.eq_ignore_ascii_case("xn--"))
    {
        let lower = label.to_ascii_lowercase();
        let Some(suffix) = lower.strip_prefix("xn--") else {
            return label.to_string();
        };
        let Some(decoded) = punycode_decode(suffix) else {
            return label.to_string();
        };
        // Decode wajib sah, bukan ASCII polos, dan encode
        // ulangnya persis label kanonisnya; selain itu ini
        // bukan IDN sah dan tidak ditampilkan karangan.
        if decoded.is_ascii()
            || !valid_unicode_label(&decoded)
            || punycode_encode(&decoded)
                .map(|e| format!("xn--{e}"))
                .as_deref()
                != Some(lower.as_str())
        {
            return label.to_string();
        }
        let display: String = decoded.chars().flat_map(char::to_lowercase).collect();
        return if idn_display_safe(&display) {
            display
        } else {
            lower
        };
    }
    if label.is_ascii() {
        return label.to_string();
    }
    // Host unicode mentah dari data lama: aturan tampil
    // yang sama, ragu berarti bentuk kanonis xn--.
    let display: String = label.chars().flat_map(char::to_lowercase).collect();
    if valid_unicode_label(&display) && idn_display_safe(&display) {
        display
    } else {
        canonicalize_label(label).unwrap_or_else(|| label.to_string())
    }
}

/// URL tersimpan dikanonisasi host IDN-nya jadi xn--
/// buat data lama (bookmark/riwayat/bacaan/sesi yang
/// masih menyimpan host unicode mentah). Hanya host
/// http/https yang disentuh; userinfo, port, path,
/// query, dan fragment persis apa adanya. Host yang
/// tidak sah dibiarkan utuh, tidak dirusak dan tidak
/// digabung paksa.
pub fn canonicalize_stored_url(url: &str) -> String {
    if strip_prefix_ci(url, "http://").is_none()
        && strip_prefix_ci(url, "https://").is_none()
    {
        return url.to_string();
    }
    match canonicalize_typed_http(url) {
        Some(canonical) => canonical,
        None => url.to_string(),
    }
}

/// Nama pengguna dari userinfo authority yang boleh tampil:
/// bagian sebelum ':' pertama, persis seperti tersimpan
/// (persen-encoding tidak didekode, jadi %40/%3A tidak bisa
/// menyamar jadi pemisah). Nama kosong (":sandi@host",
/// "@host") tidak menampilkan userinfo sama sekali (hodr).
fn display_username(userinfo: &str) -> Option<&str> {
    let name = userinfo.split(':').next().unwrap_or("");
    (!name.is_empty()).then_some(name)
}

/// Decode persen satu kali buat klasifikasi nama
/// pengguna: %2E jadi titik, %40 jadi '@', dan
/// seterusnya, jadi bentuk tersamar tidak lolos hanya
/// karena encoding-nya (freya). Urutan persen rusak
/// dibiarkan apa adanya. Hasil hanya dipakai menilai
/// bentuk, tidak pernah ditampilkan atau disimpan.
fn percent_decode_once(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && (bytes[i + 1] as char).is_ascii_hexdigit()
            && (bytes[i + 2] as char).is_ascii_hexdigit()
        {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(value) = u8::from_str_radix(hex, 16) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Bentuk domain buat nama pengguna yang sudah
/// di-decode: mengandung titik, minimal dua label
/// sah, dan label terakhir menyerupai TLD (minimal
/// dua huruf, atau xn--), atau seluruhnya alamat
/// IPv4. Skema, '@', port, dan path hasil decode
/// dipotong dulu, jadi "https://bank.example",
/// "bank.example@login", dan "bank.example:443"
/// tetap dinilai dari bagian mirip host-nya. Nama
/// satu kata tanpa titik tidak pernah memicu.
fn username_looks_like_domain(decoded: &str) -> bool {
    let mut candidate = decoded.trim();
    if let Some((_, rest)) = candidate.split_once("://") {
        candidate = rest;
    }
    candidate = candidate
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    if let Some((before_at, _)) = candidate.rsplit_once('@') {
        candidate = before_at;
    }
    candidate = candidate.split(':').next().unwrap_or("");
    let candidate = candidate
        .trim()
        .trim_end_matches(['.', '\u{3002}', '\u{ff0e}', '\u{ff61}']);
    if candidate.chars().count() > 253
        || !candidate.contains(['.', '\u{3002}', '\u{ff0e}', '\u{ff61}'])
    {
        return false;
    }
    let labels: Vec<&str> = candidate
        .split(['.', '\u{3002}', '\u{ff0e}', '\u{ff61}'])
        .collect();
    if labels.len() < 2
        || labels.iter().any(|label| {
            label.is_empty()
                || label.chars().count() > 63
                || label.starts_with(['-', '_'])
                || label.ends_with(['-', '_'])
                || !label
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
        })
    {
        return false;
    }
    // Alamat IPv4 sebagai nama pengguna juga mirip
    // host, bukan nama orang.
    if labels.len() == 4
        && labels
            .iter()
            .all(|label| label.parse::<u8>().is_ok())
    {
        return true;
    }
    let tld = labels[labels.len() - 1];
    tld.chars().count() >= 2
        && tld.chars().any(|c| c.is_alphabetic())
        && !tld.chars().all(|c| c.is_ascii_digit())
}

/// Host sebenarnya bila nama pengguna alamat ini
/// menyerupai domain tepercaya, misalnya
/// "https://bank.example@jahat.example" yang host
/// aslinya jahat.example. Authority diparse apa
/// adanya (hermod): '@' terakhir sebelum path
/// adalah pemisah userinfo, nama pengguna adalah
/// bagian userinfo sebelum ':' pertama, jadi '@'
/// atau ':' di path/query/fragment dan bentuk mirip
/// domain di kata sandi tidak memicu. Nama pengguna
/// dinilai sesudah decode persen satu kali (freya).
/// Klasifikasi dihitung di memori saat tampil saja
/// (pangu, skadi): data lama tidak diubah, hasil
/// tidak disimpan, dan berlaku tab jenis apa pun
/// termasuk privat, sekali pakai, dan tab tidur
/// yang sedang aktif. Hanya http/https (termasuk
/// view-source: yang membungkusnya); nol proses,
/// renderer, unduhan, atau fetch baru (surtur),
/// ini murni membaca URL shell native yang sudah
/// ada. Yang dikembalikan hanya host sebenarnya,
/// tidak pernah nama pengguna atau kata sandi.
pub fn deceptive_username_host(url: &str) -> Option<String> {
    let u = url.trim();
    if let Some(inner) = strip_prefix_ci(u, "view-source:") {
        return deceptive_username_host(inner);
    }
    let (scheme, rest) = u.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("http")
        || scheme.eq_ignore_ascii_case("https"))
    {
        return None;
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, _) = rest.split_at(authority_end);
    let (userinfo, hostport) = authority.rsplit_once('@')?;
    let username = display_username(userinfo)?;
    if !username_looks_like_domain(&percent_decode_once(username)) {
        return None;
    }
    let host = if let Some(after_bracket) = hostport.strip_prefix('[') {
        let end = after_bracket.find(']')?;
        format!("[{}]", &after_bracket[..end])
    } else {
        hostport.split(':').next().unwrap_or("").to_string()
    };
    let host = clean_untrusted_text(&host, 128);
    (!host.is_empty()).then_some(host)
}

/// Label penanda tetap di bilah alamat selama tab
/// aktif (forseti): teks singkat menyebut host
/// sebenarnya (sif), tanpa nama pengguna penuh dan
/// tanpa kata sandi. Host sangat panjang dipotong
/// dengan elipsis jujur di penanda ini; rincian
/// info situs menyebutnya lebih utuh.
pub fn deceptive_username_warning_label(host: &str, en: bool) -> String {
    let shown: String = if host.chars().count() > 40 {
        format!("{}\u{2026}", host.chars().take(39).collect::<String>())
    } else {
        host.to_string()
    };
    if en {
        format!("\u{26a0} Real host: {shown}")
    } else {
        format!("\u{26a0} Host asli: {shown}")
    }
}

/// Rincian penanda yang sama di panel info situs
/// (forseti): menjelaskan bagian sebelum '@' adalah
/// nama pengguna, bukan situs yang dibuka, dan
/// menyebut host sebenarnya. Nama pengguna dan kata
/// sandi tidak pernah ikut teks ini (sif).
pub fn deceptive_username_detail_label(host: &str, en: bool) -> String {
    if en {
        format!(
            "The name before @ looks like a site name, but it is only a user name. The real host is {host}."
        )
    } else {
        format!(
            "Nama sebelum @ terlihat seperti nama situs, padahal itu hanya nama pengguna. Host aslinya {host}."
        )
    }
}

/// Label alamat satu baris panel riwayat/bookmark dan
/// saran alamat: alamat tampil biasa, kecuali nama
/// pengguna menyerupai domain tepercaya, maka host
/// asli disebut paling depan (frigg, khonsu, hodr):
/// "\u{26a0} Host asli: jahat.example \u{b7}
/// https://bank.example@jahat.example/". Panel sempit
/// memotong teks dari kanan, jadi yang terpotong nama
/// pengguna/path, bukan host asli; host dan port utuh
/// di depan. Penanda dihitung saat tampil saja di RAM
/// (guanyin): berkas profil tidak ditulis ulang, tidak
/// ada cache/indeks penanda, nol proses/renderer baru.
/// Kata sandi tidak pernah tampil (display_url_with
/// membuangnya) dan karakter kontrol/bidi di alamat
/// tampil dinetralkan supaya nama pengguna tidak bisa
/// mengacak urutan visual host asli.
pub fn panel_address_label(
    url: &str,
    always_punycode: bool,
    en: bool,
) -> String {
    let shown = display_url_with(url, always_punycode);
    let Some(host) = deceptive_username_host(url) else {
        return shown;
    };
    // Bentuk tampil host asli (unicode IDN aman atau
    // xn-- bila ragu), bukan bentuk tersimpan mentah.
    let host_shown = host_of(&shown).unwrap_or(host);
    // Port sesudah host asli ikut di depan, utuh.
    let port = url
        .split_once("://")
        .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(""))
        .and_then(|authority| authority.rsplit_once('@'))
        .and_then(|(_, hostport)| {
            let tail = if let Some(after) = hostport.strip_prefix('[') {
                after.split_once(']').map(|(_, t)| t).unwrap_or("")
            } else {
                hostport
            };
            tail.rsplit_once(':')
                .filter(|(_, p)| {
                    !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())
                })
                .map(|(_, p)| format!(":{p}"))
        })
        .unwrap_or_default();
    let shown = clean_untrusted_text(&shown, 2100);
    if en {
        format!("\u{26a0} Real host: {host_shown}{port} \u{b7} {shown}")
    } else {
        format!("\u{26a0} Host asli: {host_shown}{port} \u{b7} {shown}")
    }
}

/// Skema berbentuk sah: huruf dulu, lalu huruf/angka
/// dan '+' '-' '.'.
fn scheme_shape_ok(scheme: &str) -> bool {
    scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Inti pembuangan kata sandi userinfo pada alamat
/// ber-authority yang awalan dan sisa sesudah awalan
/// itu sudah dipisah pemanggil ("https://" + sisanya,
/// atau "//" + sisanya). Nama pengguna dipertahankan
/// persis seperti tersimpan, tanpa decode persen, jadi
/// %40/%3A di nama atau kata sandi tidak menyamar jadi
/// pemisah. '@' terakhir sebelum host adalah pemisah
/// userinfo (baldur), jadi kata sandi yang mengandung
/// '@' ikut terbuang utuh; host IPv6 berkurung sesudah
/// '@' itu tidak pernah dibaca sebagai userinfo.
/// Kata sandi kosong ("nama:@host") membuang tanda
/// ':'-nya saja dan nama kosong (":sandi@host",
/// "@host") membuang userinfo seluruhnya. Boolean
/// kedua true hanya bila kata sandi tidak kosong yang
/// benar-benar dibuang. Tanpa userinfo berkredensial
/// alamat dikembalikan apa adanya tanpa alokasi.
fn strip_authority_password<'a>(
    prefix: &str,
    rest: &'a str,
    whole: &'a str,
    keep_username: bool,
) -> (std::borrow::Cow<'a, str>, bool) {
    use std::borrow::Cow;
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(authority_end);
    let Some((userinfo, hostport)) = authority.rsplit_once('@') else {
        return (Cow::Borrowed(whole), false);
    };
    if keep_username && !userinfo.contains(':') && !userinfo.is_empty() {
        return (Cow::Borrowed(whole), false); // hanya nama
    }
    let password_removed = userinfo
        .split_once(':')
        .is_some_and(|(_, password)| !password.is_empty());
    // Daftar bacaan tidak pernah menyimpan userinfo
    // sama sekali (khonsu/hodr): nama pengguna saja
    // pun bisa berupa email atau token, dan alamat
    // beruserinfo memang tidak boleh masuk/dibuka dari
    // daftar itu. Riwayat/bookmark/sesi tetap
    // mempertahankan nama pengguna (keep_username).
    let cleaned = match (keep_username, display_username(userinfo)) {
        (true, Some(name)) => format!("{prefix}{name}@{hostport}{tail}"),
        _ => format!("{prefix}{hostport}{tail}"),
    };
    (Cow::Owned(cleaned), password_removed)
}

/// Buang kata sandi dari userinfo alamat ber-authority
/// ("skema://nama:sandi@host/..." jadi
/// "skema://nama@host/...") buat proyeksi tampilan dan
/// salinan. Alamat tanpa kata sandi, tanpa authority,
/// atau skemanya tidak berbentuk skema sah
/// dikembalikan apa adanya. Alamat tersimpan/yang
/// dibuka tidak pernah diubah fungsi ini (frigg);
/// pembersihan salinan tersimpan ada di
/// clean_stored_url_password.
fn strip_url_password(url: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    let Some((scheme, rest)) = url.split_once("://") else {
        return Cow::Borrowed(url);
    };
    if !scheme_shape_ok(scheme) {
        return Cow::Borrowed(url);
    }
    strip_authority_password(&format!("{scheme}://"), rest, url, true).0
}

/// Penanda alamat tersimpan rusak yang pola
/// kredensialnya tidak bisa dibersihkan dengan aman:
/// entrinya dipertahankan, alamatnya diganti penanda
/// ini, kata sandi lamanya tidak ditulis kembali.
pub const REDACTED_STORED_ADDRESS: &str = "hampa:redacted-address";

/// Pola kredensial pada alamat rusak tanpa authority
/// yang bisa diparse: segmen terakhir sebelum '@'
/// terakhir di bagian sebelum '?'/'#' mengandung ':'
/// (mis. "nama:sandi@host", "https:nama:sandi@host").
/// ':' dan '@' di path sesudah '/' pertama, di query,
/// dan di fragment bukan userinfo dan tidak memicu.
/// Awalan skema non-authority yang dikenal dengan satu
/// ':' saja ("mailto:nama@host") bukan kredensial.
/// Mengembalikan Some(true/false) bila pola ditemukan:
/// true bila bagian sesudah ':' terakhir tidak kosong
/// (ada kata sandi), false bila kosong ("nama:@host").
fn malformed_credential_password(url: &str) -> Option<bool> {
    let head = url.split(['?', '#']).next().unwrap_or("");
    let (before_at, _) = head.rsplit_once('@')?;
    let segment_start = before_at
        .rfind(['/', '\\'])
        .map(|i| i + 1)
        .unwrap_or(0);
    let segment = &before_at[segment_start..];
    let (prefix, after_colon) = segment.split_once(':')?;
    // Skema non-authority dikenal + nama saja bukan
    // kata sandi; ':' kedua sesudahnya berarti pola
    // kredensial rusak dan tetap teredaksi.
    if scheme_shape_ok(prefix)
        && !after_colon.contains(':')
        && [
            "mailto", "tel", "sms", "geo", "bitcoin", "magnet", "urn",
        ]
        .iter()
        .any(|s| prefix.eq_ignore_ascii_case(s))
    {
        return None;
    }
    Some(
        segment
            .rsplit_once(':')
            .is_some_and(|(_, password)| !password.is_empty()),
    )
}

/// Bersihkan kata sandi plaintext dari satu alamat
/// tersimpan lama (riwayat, bookmark, sesi tab) saat
/// profil dimuat, dan dari salinan yang mau disimpan
/// supaya kata sandi tidak masuk lagi ke berkas
/// profil. Hanya komponen kata sandi userinfo yang
/// dibuang (hermod): nama pengguna, host, port, path,
/// query, dan fragment dipertahankan persis, tanpa
/// decode persen. Berlaku skema ber-authority apa
/// pun (http, https, ftp, ws, wss, file berhost),
/// alamat relatif "//nama:sandi@host", dan
/// view-source: yang membungkusnya. Skema opak
/// (data:, blob:, about:, hampa:, javascript:, file:
/// tanpa host, urn:) tidak diubah, dan kata sandi di
/// query/fragment bukan userinfo jadi tidak disentuh.
/// Alamat rusak yang masih memperlihatkan pola
/// kredensial tetapi tidak bisa diparse authority-nya
/// diganti REDACTED_STORED_ADDRESS, tidak pernah
/// ditulis kembali apa adanya. Boolean kedua true
/// hanya bila kata sandi tidak kosong benar-benar
/// dibuang/diredaksi, buat pemberitahuan satu kali.
/// Idempoten: hasil bersih tidak berubah lagi. Fungsi
/// ini tidak mengubah alamat tab yang sedang dibuka;
/// pemanggil hanya menerapkannya ke salinan tersimpan.
pub fn clean_stored_url_password(url: &str) -> (std::borrow::Cow<'_, str>, bool) {
    clean_stored_url_password_mode(url, true)
}

/// Sama seperti clean_stored_url_password, tetapi
/// seluruh userinfo dibuang, nama pengguna juga:
/// bentuk yang boleh disimpan daftar bacaan, yang
/// sejak awal menolak alamat beruserinfo apa pun.
/// Entri lama/edit tangan yang berkredensial jadi
/// alamat bersih yang tetap bisa dibuka, bukan
/// entri yang dibuang diam-diam (khonsu).
pub fn strip_url_userinfo(url: &str) -> (std::borrow::Cow<'_, str>, bool) {
    clean_stored_url_password_mode(url, false)
}

fn clean_stored_url_password_mode(
    url: &str,
    keep_username: bool,
) -> (std::borrow::Cow<'_, str>, bool) {
    use std::borrow::Cow;
    let u = url.trim();
    if u.is_empty() {
        return (Cow::Borrowed(url), false);
    }
    // view-source: membungkus alamat lain; bersihkan
    // isinya, awalan dipertahankan persis.
    if let Some(inner) = strip_prefix_ci(u, "view-source:") {
        let (cleaned, removed) = clean_stored_url_password_mode(inner, keep_username);
        return match cleaned {
            Cow::Borrowed(_) => (Cow::Borrowed(url), false),
            Cow::Owned(cleaned) => (
                Cow::Owned(format!("{}{cleaned}", &u[..u.len() - inner.len()])),
                removed,
            ),
        };
    }
    if let Some((scheme, rest)) = u.split_once("://") {
        if scheme_shape_ok(scheme) {
            return match strip_authority_password(
                &format!("{scheme}://"),
                rest,
                u,
                keep_username,
            ) {
                (Cow::Borrowed(_), _) => (Cow::Borrowed(url), false),
                (cleaned, removed) => (cleaned, removed),
            };
        }
        // Skema rusak tetapi pola kredensial terlihat:
        // redaksi, jangan tulis kembali apa adanya.
        return match malformed_credential_password(u) {
            Some(removed) => (Cow::Owned(REDACTED_STORED_ADDRESS.to_string()), removed),
            None => (Cow::Borrowed(url), false),
        };
    }
    if let Some(rest) = u.strip_prefix("//") {
        return match strip_authority_password("//", rest, u, keep_username) {
            (Cow::Borrowed(_), _) => (Cow::Borrowed(url), false),
            (cleaned, removed) => (cleaned, removed),
        };
    }
    // Skema opak: isinya bukan authority, tidak diubah
    // walau teksnya menyerupai kredensial.
    if let Some((scheme, _)) = u.split_once(':') {
        if scheme_shape_ok(scheme)
            && ["data", "blob", "about", "hampa", "javascript", "file", "urn"]
                .iter()
                .any(|s| scheme.eq_ignore_ascii_case(s))
        {
            return (Cow::Borrowed(url), false);
        }
    }
    match malformed_credential_password(u) {
        Some(removed) => (Cow::Owned(REDACTED_STORED_ADDRESS.to_string()), removed),
        None => (Cow::Borrowed(url), false),
    }
}


/// Bersihkan pola kredensial alamat di dalam teks
/// bebas yang tidak bisa diparse sebagai data utuh,
/// misalnya berkas karantina sesi rusak atau daftar
/// bacaan rusak (baldur): setiap authority
/// "skema://userinfo@host" dan "//userinfo@host"
/// yang berdiri sendiri dibersihkan di tempat,
/// struktur, judul, host, path, dan sisa teks lain
/// dipertahankan apa adanya. keep_username sama
/// artinya seperti clean_stored_url_password;
/// false membuang seluruh userinfo (daftar bacaan).
/// '@' terakhir di authority adalah pemisahnya,
/// persen-encoded tidak di-decode jadi tidak
/// menyamar jadi pemisah, dan authority berakhir
/// pada '/', '?', '#', spasi/kontrol, atau tanda
/// penutup teks/JSON, jadi kata sandi di query atau
/// fragment dan '@' di path tidak disentuh; alamat
/// bersarang di query yang bentuknya alamat utuh
/// ikut bersih karena polanya sama. Ini pembersihan
/// pola userinfo saja, bukan semua rahasia teks
/// bebas (hodr): kata sandi yang ditulis sebagai
/// teks biasa tanpa bentuk alamat tidak dikenali.
/// Boolean kedua true hanya bila kata sandi tidak
/// kosong benar-benar dibuang. Tanpa pola yang
/// berubah teks dikembalikan apa adanya.
pub fn clean_credential_text(
    text: &str,
    keep_username: bool,
) -> (std::borrow::Cow<'_, str>, bool) {
    use std::borrow::Cow;
    let bytes = text.as_bytes();
    let mut out: Option<String> = None;
    let mut copied = 0usize;
    let mut password_removed = false;
    let mut i = 0usize;
    while i < bytes.len() {
        // Calon authority berikutnya: "skema://" atau
        // "//" yang berdiri sendiri (diawali kutip,
        // spasi, kurung, atau awal teks).
        let scheme_at = text[i..].find("://").map(|p| i + p);
        let mut rel_at = None;
        let mut search = i;
        while let Some(p) = text[search..].find("//") {
            let pos = search + p;
            let before_ok = pos == 0
                || matches!(
                    bytes[pos - 1],
                    b'"' | b'\'' | b'(' | b'=' | b' ' | b'\t' | b'\n' | b'\r'
                );
            if before_ok {
                rel_at = Some(pos);
                break;
            }
            search = pos + 2;
        }
        let auth_start = match (scheme_at, rel_at) {
            (Some(c), Some(r)) if r < c => r + 2,
            (Some(c), _) => {
                // Skema harus berbentuk skema sah persis
                // sebelum "://"; kalau tidak, ini bukan
                // authority yang bisa dipastikan dan
                // dilewati apa adanya.
                let mut start = c;
                while start > 0
                    && (bytes[start - 1].is_ascii_alphanumeric()
                        || matches!(bytes[start - 1], b'+' | b'-' | b'.'))
                {
                    start -= 1;
                }
                if start == c || !scheme_shape_ok(&text[start..c]) {
                    i = c + 3;
                    continue;
                }
                c + 3
            }
            (None, Some(r)) => r + 2,
            (None, None) => break,
        };
        let mut auth_end = auth_start;
        while auth_end < bytes.len() {
            let b = bytes[auth_end];
            if b <= b' '
                || matches!(
                    b,
                    b'/' | b'?' | b'#' | b'"' | b'\'' | b'<' | b'>' | b'\\'
                        | b'`' | b'|' | b'^' | b'{' | b'}' | b')' | b','
                        | b';'
                )
            {
                break;
            }
            auth_end += 1;
        }
        let authority = &text[auth_start..auth_end];
        let Some((userinfo, hostport)) = authority.rsplit_once('@') else {
            i = auth_end.max(auth_start);
            continue;
        };
        if keep_username && !userinfo.contains(':') && !userinfo.is_empty() {
            i = auth_end;
            continue;
        }
        password_removed |= userinfo
            .split_once(':')
            .is_some_and(|(_, password)| !password.is_empty());
        let buf = out.get_or_insert_with(|| String::with_capacity(text.len()));
        buf.push_str(&text[copied..auth_start]);
        if keep_username {
            if let Some(name) = display_username(userinfo) {
                buf.push_str(name);
                buf.push('@');
            }
        }
        buf.push_str(hostport);
        copied = auth_end;
        i = auth_end;
    }
    match out {
        None => (Cow::Borrowed(text), false),
        Some(mut buf) => {
            buf.push_str(&text[copied..]);
            (Cow::Owned(buf), password_removed)
        }
    }
}

/// Enter di bilah alamat dengan teks persis tampilan bersih
/// alamat tab aktif (kata sandi tersembunyi, atau host IDN
/// tampil unicode) berarti muat ulang alamat tersimpan,
/// bukan navigasi ke teks tampilan yang kehilangan
/// kredensial (uzume). Teks yang disunting sedikit saja
/// bukan ini: navigasi membuka persis hasil suntingan
/// tanpa membawa kata sandi lama.
pub fn unchanged_display_enter(input: &str, stored_url: &str, always_punycode: bool) -> bool {
    let shown = display_url_with(stored_url, always_punycode);
    shown != stored_url.trim() && input.trim() == shown
}

/// Alamat yang boleh ditampilkan di address bar. Data URL internal
/// (hasil load_html home) tidak pernah ditampilkan apa adanya.
pub fn display_url(url: &str) -> String {
    display_url_with(url, false)
}

/// display_url dengan sakelar selalu-punycode profil
/// aktif. Host IDN aman tampil unicode, host ragu tetap
/// xn-- per label; skema, port, path, query, dan fragment
/// tidak pernah diubah. Kata sandi di userinfo tidak
/// pernah tampil di permukaan mana pun (frigg, hodr):
/// nama pengguna tampil apa adanya tanpa placeholder,
/// nama kosong tidak menampilkan userinfo. Berlaku juga
/// skema ber-authority selain http/https (ftp, ws, wss,
/// file berhost) dan view-source: beruserinfo. Alamat
/// tersimpan/yang dibuka tidak berubah.
pub fn display_url_with(url: &str, always_punycode: bool) -> String {
    let u = url.trim();
    if u.is_empty()
        || matches!(u, "hampa:home" | "hampa://home" | "hampa://beranda" | "about:blank")
        || u.starts_with("data:text/html")
    {
        return HOME_URL.to_string();
    }
    if u.starts_with("data:") {
        return "data:\u{2026}".to_string();
    }
    if let Some(inner) = strip_prefix_ci(u, "view-source:") {
        if is_http_url(inner) {
            return format!("view-source:{}", display_url_with(inner, always_punycode));
        }
        return format!("view-source:{}", strip_url_password(inner));
    }
    let Some((scheme, rest)) = u.split_once("://") else {
        return u.to_string();
    };
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return strip_url_password(u).into_owned();
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(authority_end);
    let (userinfo, hostport) = match authority.rsplit_once('@') {
        Some((user, hp)) => (Some(user), hp),
        None => (None, authority),
    };
    // Nama pengguna yang boleh tampil; None berarti tidak
    // ada userinfo tampil (tidak ada, atau nama kosong).
    let username = userinfo.and_then(display_username);
    if hostport.starts_with('[') {
        // IPv6 berkurung, bukan IDN; kata sandi tetap dibuang.
        return strip_url_password(u).into_owned();
    }
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => (h, Some(p)),
        _ => (hostport, None),
    };
    let needs_display = !host.is_ascii()
        || host
            .split('.')
            .any(|l| l.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("xn--")));
    if !needs_display {
        // Host biasa tampil apa adanya, kecuali kata sandi
        // userinfo yang wajib dibuang dari tampilan.
        return strip_url_password(u).into_owned();
    }
    let (core, trailing_dot) =
        match host.strip_suffix(['.', '\u{3002}', '\u{ff0e}', '\u{ff61}']) {
            Some(c) => (c, true),
            None => (host, false),
        };
    if core.is_empty() {
        return strip_url_password(u).into_owned();
    }
    let mut labels = Vec::new();
    for label in core.split(['.', '\u{3002}', '\u{ff0e}', '\u{ff61}']) {
        if label.is_empty() {
            // Host rusak tampil apa adanya, kata sandi tetap dibuang.
            return strip_url_password(u).into_owned();
        }
        labels.push(idn_display_label(label, always_punycode));
    }
    let mut out = String::with_capacity(u.len());
    out.push_str(scheme);
    out.push_str("://");
    if let Some(name) = username {
        out.push_str(name);
        out.push('@');
    }
    out.push_str(&labels.join("."));
    if trailing_dot {
        out.push('.');
    }
    if let Some(p) = port {
        out.push(':');
        out.push_str(p);
    }
    out.push_str(tail);
    out
}

/// Label tab yang ditampilkan: judul halaman apa adanya,
/// kecuali judul cadangan berupa host kanonis (tab baru
/// dibuka, sesi dipulihkan) ditampilkan lewat penjaga
/// homograf yang sama seperti bilah alamat, jadi label
/// tab tidak menampilkan xn-- mentah untuk IDN aman dan
/// tidak menampilkan unicode ragu.
pub fn tab_display_title(title: &str, url: &str, always_punycode: bool) -> String {
    if title.trim().is_empty() || host_of(url).as_deref() == Some(title) {
        if let Some(host) = host_of(&display_url_with(url, always_punycode)) {
            return host;
        }
    }
    title.to_string()
}

/// URL kanonis untuk disimpan di tab/sesi/riwayat: data URL home
/// kembali jadi alamat beranda, sisanya apa adanya.
pub fn canonical_url(url: &str) -> String {
    if url.starts_with("data:text/html") || matches!(url, "hampa:home" | "hampa://home") {
        HOME_URL.to_string()
    } else {
        url.to_string()
    }
}

/// PID root + semua turunannya dari daftar (pid, parent_pid).
/// Proses lain (mis. msedgewebview2 aplikasi lain) tidak ikut,
/// siklus parent tidak membuat loop.
pub fn descendant_pids(procs: &[(u32, u32)], root: u32) -> Vec<u32> {
    let mut mine = vec![root];
    let mut changed = true;
    while changed {
        changed = false;
        for (pid, parent) in procs {
            if *pid != root && mine.contains(parent) && !mine.contains(pid) {
                mine.push(*pid);
                changed = true;
            }
        }
    }
    mine
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Host asli alamat ber-authority, huruf kecil:
/// userinfo dibuang dengan '@' terakhir sebelum path
/// sebagai pemisah, jadi "bank.example@jahat.example"
/// host-nya jahat.example dan "nama:sandi@host"
/// host-nya host, bukan nama pengguna atau kata sandi.
/// Host IPv6 berkurung dikembalikan berkurung, port
/// tidak ikut. Tanpa "://" atau host kosong: None.
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split("://").nth(1)?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let hostport = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(after_bracket) = hostport.strip_prefix('[') {
        let end = after_bracket.find(']')?;
        &hostport[..end + 2]
    } else {
        hostport.split(':').next().unwrap_or("")
    };
    if host.is_empty() {
        None
    } else {
        Some(host.to_ascii_lowercase())
    }
}

/// Satu saran alamat dari bookmark/riwayat lokal profil aktif.
/// `bookmarked` true bila URL yang sama ada di bookmark, juga
/// bila entri riwayatnya yang cocok lebih dulu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressSuggestion {
    pub title: String,
    pub url: String,
    pub bookmarked: bool,
}

/// Batas saran alamat: tampil maks 8, pindai bookmark maks
/// 1.000 dan riwayat maks 2.000 entri terbaru per ketikan,
/// jadi mengetik tidak pernah memindai tanpa batas.
pub const MAX_ADDRESS_SUGGESTIONS: usize = 8;
pub const MAX_SUGGESTION_BOOKMARK_SCAN: usize = 1000;
pub const MAX_SUGGESTION_HISTORY_SCAN: usize = 2000;

/// Kunci dedupe saran: skema+host huruf kecil, path apa adanya
/// (huruf besar/kecil di path bisa beda halaman), garis miring
/// ekor dibuang supaya example.com dan example.com/ satu saran.
fn suggestion_key(url: &str) -> String {
    let u = url.trim().trim_end_matches('/');
    match u.find("://") {
        Some(i) => {
            let (scheme, rest) = u.split_at(i + 3);
            let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            format!(
                "{}{}{}",
                scheme.to_ascii_lowercase(),
                rest[..host_end].to_ascii_lowercase(),
                &rest[host_end..]
            )
        }
        None => u.to_string(),
    }
}

/// Peringkat kecocokan satu entri, kecil lebih dulu: awalan
/// host asli, host asli mengandung, awalan judul, judul
/// mengandung, path/query mengandung, lalu nama pengguna
/// mirip domain tepercaya saja (uzume). Skema tidak ikut dicocokkan,
/// jadi mengetik "h" tidak menyarankan semua situs https.
/// Awalan "www." di host dan skema/"www." yang diketik user
/// sama-sama ditoleransi. None bila tidak cocok sama sekali.
fn suggestion_rank(query: &str, title: &str, url: &str) -> Option<u8> {
    let host = host_of(url)?;
    let host_bare = host.strip_prefix("www.").unwrap_or(&host);
    let q = query
        .strip_prefix("https://")
        .or_else(|| query.strip_prefix("http://"))
        .unwrap_or(query);
    let q_bare = q.strip_prefix("www.").unwrap_or(q);
    // Host IDN cocok lewat bentuk kanonis xn-- maupun
    // tampilan unicode amannya, apa pun yang diketik.
    let alias = idn_search_alias(url);
    let alias_host = host_of(&alias).unwrap_or_default();
    let alias_bare = alias_host.strip_prefix("www.").unwrap_or(&alias_host);
    if host.starts_with(q)
        || host_bare.starts_with(q_bare)
        || (!alias_host.is_empty()
            && (alias_host.starts_with(q) || alias_bare.starts_with(q_bare)))
    {
        return Some(0);
    }
    if host.contains(q)
        || host_bare.contains(q_bare)
        || (!alias_host.is_empty()
            && (alias_host.contains(q) || alias_bare.contains(q_bare)))
    {
        return Some(1);
    }
    // Judul baru di-lowercase kalau host tidak cocok, supaya
    // ketikan tidak mengalokasi judul semua entri.
    let title_lower = title.trim().to_lowercase();
    if title_lower.starts_with(query) {
        return Some(2);
    }
    if title_lower.contains(query) {
        return Some(3);
    }
    // URL tanpa skema mengandung: path/query/fragmen, juga
    // ketikan host+path utuh seperti "example.com/halaman".
    // Skema sendiri tidak ikut, "https" tidak cocok semua.
    let clean = strip_url_password(url);
    let rest = clean.split("://").nth(1).unwrap_or("");
    if deceptive_username_host(url).is_none() {
        if rest.to_ascii_lowercase().contains(q) {
            return Some(4);
        }
        return None;
    }
    // Nama pengguna mirip domain tepercaya (uzume):
    // kecocokan host asli/path/query tetap peringkat 4,
    // kecocokan yang hanya lewat nama pengguna tetap
    // menemukan entri tetapi peringkat 5, di bawah
    // kecocokan host asli mana pun. Nama pengguna
    // dinilai bentuk tersimpan dan hasil decode persen
    // satu kali, kata sandi tidak pernah ikut.
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(authority_end);
    let hostport = authority.rsplit('@').next().unwrap_or(authority);
    if format!("{hostport}{tail}").to_ascii_lowercase().contains(q) {
        return Some(4);
    }
    let username = authority
        .rsplit_once('@')
        .and_then(|(userinfo, _)| display_username(userinfo))
        .unwrap_or("");
    if username.to_ascii_lowercase().contains(q)
        || percent_decode_once(username)
            .to_ascii_lowercase()
            .contains(q)
    {
        return Some(5);
    }
    None
}

/// Saran alamat lokal saat mengetik di kolom alamat, dari
/// bookmark dan riwayat profil aktif saja: tanpa jaringan,
/// tanpa saran mesin pencari, nol proses/renderer baru.
/// Query kosong atau spasi saja tidak menghasilkan saran;
/// minimal 1 karakter bukan spasi. Urutan: bookmark
/// mendahului riwayat; di dalam kelompok peringkat
/// kecocokan (lihat suggestion_rank), riwayat seri yang
/// terbaru dulu, bookmark seri urutan tersimpannya. URL
/// sama tampil satu (dedupe garis miring ekor) dan entri
/// bookmark yang menang. Hanya http/https yang disarankan.
/// `history` urutan tersimpan lama ke baru (at_unix detik);
/// yang dipindai maks 2.000 terbaru, bookmark maks 1.000
/// pertama. Hasil dipotong `limit` sesudah dedupe+urut.
/// Tab privat dan sekali pakai tidak pernah memanggil ini:
/// pemanggil menahan saran sama sekali di tab itu, termasuk
/// bookmark (keputusan Athena, bukan usul bookmark di privat).
pub fn address_suggestions(
    query: &str,
    bookmarks: &[(&str, &str)],
    history: &[(&str, &str, u64)],
    limit: usize,
) -> Vec<AddressSuggestion> {
    let q = query.trim().to_lowercase();
    if q.is_empty() || limit == 0 {
        return Vec::new();
    }
    // (bookmarked, peringkat, at_unix, indeks asal, judul, url)
    let mut candidates: Vec<(bool, u8, u64, usize, &str, &str)> = Vec::new();
    for (i, (title, url)) in bookmarks
        .iter()
        .take(MAX_SUGGESTION_BOOKMARK_SCAN)
        .enumerate()
    {
        // Alamat bookmark divalidasi ulang penuh (bukan
        // cuma awalan skema): entri hasil edit tangan
        // beruserinfo, berspasi, atau host tidak sah tidak
        // pernah disarankan, sama seperti saat dibuka.
        if !reading_list_url_ok(url) {
            continue;
        }
        if let Some(rank) = suggestion_rank(&q, title, url) {
            candidates.push((true, rank, 0, i, title, url));
        }
    }
    // Riwayat terbaru dulu supaya batas pindai memotong yang
    // paling lama, bukan yang paling baru.
    for (i, (title, url, at)) in history
        .iter()
        .rev()
        .take(MAX_SUGGESTION_HISTORY_SCAN)
        .enumerate()
    {
        let lower = url.to_ascii_lowercase();
        if !(lower.starts_with("http://") || lower.starts_with("https://")) {
            continue;
        }
        if let Some(rank) = suggestion_rank(&q, title, url) {
            candidates.push((false, rank, *at, i, title, url));
        }
    }
    candidates.sort_by(|a, b| {
        // Bookmark dulu, lalu peringkat; riwayat seri terbaru
        // dulu (at besar, lalu indeks dari belakang kecil =
        // lebih baru), bookmark seri urutan tersimpan.
        b.0.cmp(&a.0)
            .then(a.1.cmp(&b.1))
            .then(if a.0 { a.3.cmp(&b.3) } else { b.2.cmp(&a.2).then(a.3.cmp(&b.3)) })
    });
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<AddressSuggestion> = Vec::new();
    for (bookmarked, _, _, _, title, url) in candidates {
        if out.len() >= limit {
            break;
        }
        let key = suggestion_key(url);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        out.push(AddressSuggestion {
            title: if title.trim().is_empty() {
                host_of(url).unwrap_or_else(|| url.to_string())
            } else {
                title.to_string()
            },
            url: url.to_string(),
            bookmarked,
        });
    }
    out
}

/// Batas cari tab terbuka: hasil maks 50 baris, kueri yang
/// dipakai maks 128 karakter pertama. Saring metadata tab
/// yang sudah ada di memori saja, nol proses/renderer baru.
pub const MAX_TAB_SEARCH_RESULTS: usize = 50;
pub const MAX_TAB_SEARCH_QUERY_CHARS: usize = 128;

/// Tab mana yang boleh tampil di panel cari tab: hanya tab
/// sejenis dengan tab aktif. Panel dari tab normal hanya
/// tab normal (beranda normal ikut), dari tab privat hanya
/// tab privat, dari Sekali Pakai hanya Sekali Pakai, jadi
/// judul/alamat tab jenis lain tidak pernah bocor ke panel.
/// Jenis tidak dikenal tidak menampilkan apa pun.
pub fn tab_search_includes(active_kind: &str, tab_kind: &str) -> bool {
    matches!(active_kind, "normal" | "private" | "sekali-pakai")
        && active_kind == tab_kind
}

/// Hasil saring tab terbuka: indeks tab yang ditampilkan
/// (urutan strip, maks `limit`) dan jumlah semua yang
/// cocok, jadi hitungan "N dari M tab" di panel jujur
/// walau tampilannya dipotong (masukan Bragi), pola
/// HistorySearch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabSearch {
    pub indices: Vec<usize>,
    pub total: usize,
}

/// Saring tab terbuka menurut kueri, metadata memori saja
/// (masukan Skadi): tiap kata (pisah spasi) harus muncul
/// sebagai substring di judul, host, atau alamat tab yang
/// sama, kata boleh cocok di bidang berbeda, aturan lipat
/// kapital dan diakritik Latin sama persis dengan saring
/// bookmark/riwayat/daftar bacaan (masukan Forseti).
/// Judul kosong tetap ketemu lewat host+path alamatnya
/// (history_display_title). Kueri kosong/spasi saja
/// mengembalikan semua tab. Urutan masukan dipertahankan
/// (urutan tab tampil kiri-ke-kanan pemanggil, bukan
/// relevansi), judul+alamat sama tetap tampil baris
/// terpisah karena yang dikembalikan indeks, bukan judul
/// (masukan Hodr). Yang ditampilkan dipotong `limit`,
/// total menghitung semua yang cocok; kueri dipotong 128
/// karakter pertama sebelum ditokenkan. Tab tidur,
/// beranda, privat, dan sekali pakai disaring dari
/// metadata yang sudah di memori saja, tidak dibangunkan
/// dan tidak dibaca halamannya (masukan Frigg).
pub fn filter_open_tabs(
    tabs: &[(&str, &str)],
    query: &str,
    limit: usize,
) -> TabSearch {
    let capped: String = query.chars().take(MAX_TAB_SEARCH_QUERY_CHARS).collect();
    let tokens: Vec<String> = capped
        .split_whitespace()
        .map(fold_bookmark_search_text)
        .filter(|t| !t.is_empty())
        .collect();
    let mut indices: Vec<usize> = Vec::new();
    let mut total = 0usize;
    for (i, (title, url)) in tabs.iter().enumerate() {
        let cocok = if tokens.is_empty() {
            true
        } else {
            let title_fold = fold_bookmark_search_text(title);
            let host_fold = host_of(url)
                .map(|h| fold_bookmark_search_text(&h))
                .unwrap_or_default();
            // Kata sandi userinfo tidak ikut dicari: mengetiknya
        // tidak boleh menemukan entri ini.
        let url_fold = fold_bookmark_search_text(&strip_url_password(url));
            let alias_fold =
                fold_bookmark_search_text(&idn_search_alias(url));
            // Judul kosong tampil host+path; bentuk tampil
            // itu ikut dicari supaya yang terlihat persis
            // yang bisa diketik buat menemukannya.
            let display_fold =
                fold_bookmark_search_text(&history_display_title(title, url));
            tokens.iter().all(|t| {
                title_fold.contains(t.as_str())
                    || host_fold.contains(t.as_str())
                    || url_fold.contains(t.as_str())
                    || alias_fold.contains(t.as_str())
                    || display_fold.contains(t.as_str())
            })
        };
        if cocok {
            total += 1;
            if indices.len() < limit {
                indices.push(i);
            }
        }
    }
    TabSearch { indices, total }
}

/// Label hitungan panel cari tab: "N dari M tab"
/// (masukan Bragi), N semua yang cocok dan M semua tab
/// yang ikut dicari, angka berformat ribuan panel.
pub fn tab_search_count_label(matched: usize, total_tabs: usize, en: bool) -> String {
    if en {
        format!(
            "{} of {} tabs",
            format_grouped_count(matched, true),
            format_grouped_count(total_tabs, true)
        )
    } else {
        format!(
            "{} dari {} tab",
            format_grouped_count(matched, false),
            format_grouped_count(total_tabs, false)
        )
    }
}

/// Pindah sorotan panel cari tab satu langkah panah
/// atas/bawah (masukan Hathor): hanya sorotannya yang
/// pindah, fokus dan teks tetap di kolom cari. Sorotan
/// memutar di kedua ujung seperti pilihan saran alamat;
/// tanpa sorotan, bawah memilih hasil pertama dan atas
/// hasil terakhir. Hasil kosong tidak punya sorotan.
pub fn tab_search_highlight_move(
    current: Option<usize>,
    count: usize,
    down: bool,
) -> Option<usize> {
    if count == 0 {
        return None;
    }
    Some(match (current, down) {
        (None, true) => 0,
        (None, false) => count - 1,
        (Some(i), true) => (i + 1) % count,
        (Some(0), false) => count - 1,
        (Some(i), false) => i - 1,
    })
}

/// Baris sorotan panel cari tab dari id tab yang
/// disorot: sorotan terikat TabId stabil, bukan nomor
/// baris, jadi daftar yang berubah urutan/isi di antara
/// render tidak memindahkan sorotan ke tab lain
/// (masukan Khonsu). Id yang sudah tidak ada di hasil
/// (tab ditutup atau tidak lagi cocok) jatuh ke hasil
/// pertama; hasil kosong tidak punya baris sorotan.
pub fn tab_search_highlight_row(ids: &[u64], highlighted: Option<u64>) -> Option<usize> {
    if ids.is_empty() {
        return None;
    }
    Some(
        highlighted
            .and_then(|id| ids.iter().position(|x| *x == id))
            .unwrap_or(0),
    )
}

/// Domain iklan/tracker pihak ketiga umum. Titik integrasi blocking:
/// wry tidak mengekspos WebResourceRequested, jadi daftar ini dipakai
/// untuk memblokir navigasi main-frame + disiapkan untuk interceptor.
pub const BLOCKED_DOMAINS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "google-analytics.com",
    "googletagmanager.com",
    "facebook.net",
    "connect.facebook.net",
    "scorecardresearch.com",
    "amazon-adsystem.com",
    "adnxs.com",
    "adsrvr.org",
    "criteo.com",
    "outbrain.com",
    "taboola.com",
    "moatads.com",
    "hotjar.com",
    "mixpanel.com",
    "segment.io",
    "fullstory.com",
    "clarity.ms",
    "ads.yahoo.com",
    "adservice.google.com",
    "pagead2.googlesyndication.com",
    "tpc.googlesyndication.com",
    "static.doubleclick.net",
    "ad.doubleclick.net",
    "analytics.twitter.com",
    "ads.twitter.com",
    "bat.bing.com",
    "snap.licdn.com",
    "px.ads.linkedin.com",
    "tr.snapchat.com",
    "analytics.tiktok.com",
    "ads.tiktok.com",
    "mc.yandex.ru",
    "an.yandex.ru",
    "adsrvr.org",
    "bidswitch.net",
    "casalemedia.com",
    "contextweb.com",
    "lijit.com",
    "pubmatic.com",
    "rubiconproject.com",
    "smartadserver.com",
    "teads.tv",
    "yieldmo.com",
    "zedo.com",
    "adform.net",
    "adtech.de",
    "advertising.com",
    "bluekai.com",
    "demdex.net",
    "everesttech.net",
    "exelator.com",
    "krxd.net",
    "mathtag.com",
    "nexac.com",
    "quantserve.com",
    "rlcdn.com",
    "tapad.com",
    "turn.com",
];

pub fn is_blocked_host(host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    BLOCKED_DOMAINS
        .iter()
        .any(|d| h == *d || h.ends_with(&format!(".{d}")))
}

pub fn is_blocked_url(url: &str) -> bool {
    host_of(url).map(|h| is_blocked_host(&h)).unwrap_or(false)
}

/// Subresource (script/gambar/fetch/iframe/dll) yang harus diblokir
/// interceptor WebResourceRequested. Dokumen utama tidak di sini:
/// navigasi main-frame ditangani navigation handler, jadi membuka
/// situsnya langsung tidak ikut terpotong interceptor.
pub fn should_block_subresource(url: &str, is_document: bool) -> bool {
    !is_document && is_blocked_url(url)
}

/// Pola filter WebResourceRequested per domain terblokir.
pub fn adblock_filters() -> Vec<String> {
    let mut out = Vec::with_capacity(BLOCKED_DOMAINS.len() * 4);
    for d in BLOCKED_DOMAINS {
        for scheme in ["https", "http"] {
            out.push(format!("{scheme}://{d}/*"));
            out.push(format!("{scheme}://*.{d}/*"));
        }
    }
    out
}

/// Rentang zoom halaman yang sama dengan aksi zoomIn/zoomOut.
pub const ZOOM_MIN: f64 = 0.3;
pub const ZOOM_MAX: f64 = 3.0;
/// Batas entri zoom per situs per profil; yang paling lama tidak
/// dipakai dibuang lebih dulu.
pub const SITE_ZOOM_MAX_ENTRIES: usize = 200;

/// Kunci origin persis buat zoom per situs: `skema://host[:port]`.
/// Hanya http/https; beranda/internal/about/data/file tidak pernah
/// jadi entri. Host huruf kecil, userinfo dibuang, IPv6 berkurung,
/// subdomain/port/skema beda berarti entri beda. Port bawaan skema
/// (80/443) ditulis tanpa port, sama seperti origin web pada
/// umumnya, jadi `https://a:443` dan `https://a` satu entri.
pub fn site_origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    // Userinfo (user:pass@) bukan bagian origin.
    let hostport = authority.rsplit('@').next().unwrap_or("");
    if hostport.is_empty() || hostport.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (host, port) = if let Some(after_bracket) = hostport.strip_prefix('[') {
        // IPv6 berkurung, boleh berport: [::1], [2001:db8::1]:8080.
        let (inside, after) = after_bracket.split_once(']')?;
        if !inside.contains(':')
            || !inside
                .chars()
                .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.' | '%'))
        {
            return None;
        }
        let port = if after.is_empty() {
            None
        } else {
            Some(parse_origin_port(after.strip_prefix(':')?)?)
        };
        (format!("[{}]", inside.to_ascii_lowercase()), port)
    } else {
        let (host, port) = match hostport.split_once(':') {
            Some((h, p)) => {
                // Titik dua kedua berarti IPv6 tanpa kurung: bukan
                // authority yang sah.
                if p.contains(':') {
                    return None;
                }
                (h, Some(parse_origin_port(p)?))
            }
            None => (hostport, None),
        };
        let host = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
        if !valid_origin_host(&host) {
            return None;
        }
        (host, port)
    };
    let default_port = if scheme == "https" { 443 } else { 80 };
    match port {
        Some(p) if p != default_port => Some(format!("{scheme}://{host}:{p}")),
        _ => Some(format!("{scheme}://{host}")),
    }
}

fn parse_origin_port(p: &str) -> Option<u16> {
    if p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    // Port dinormalkan ke angka (080 -> 80) biar kunci tidak dobel.
    p.parse::<u32>()
        .ok()
        .filter(|n| (1..=65535).contains(n))
        .map(|n| n as u16)
}

fn valid_origin_host(host: &str) -> bool {
    if host.is_empty()
        || host.len() > 253
        || host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
    {
        return false;
    }
    // Bentuk IPv4 harus empat oktet 0-255; angka bertitik lain
    // (999.1.1.1, 1.2.3) bukan host yang sah.
    let labels: Vec<&str> = host.split('.').collect();
    if labels.iter().all(|l| l.chars().all(|c| c.is_ascii_digit())) {
        return labels.len() == 4
            && labels.iter().all(|l| l.parse::<u32>().map(|o| o <= 255).unwrap_or(false));
    }
    labels.iter().all(|l| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
    })
}

/// site_zoom di settings.json disimpan sebagai daftar pasangan
/// `[origin, zoom]` (Value mentah), bukan map f64: satu entri rusak
/// (bukan angka, di luar rentang, kunci tidak sah) dilewati di
/// sanitized() tanpa menggagalkan seluruh settings. Bentuk yang
/// bukan daftar sama sekali (mis. map/string hasil edit tangan)
/// jadi daftar kosong, pengaturan lain tetap terbaca.
fn de_site_zoom<'de, D>(deserializer: D) -> Result<Vec<serde_json::Value>, D::Error>
where
    D: Deserializer<'de>,
{
    // Tiap entri diambil sebagai teks JSON mentah dulu, baru
    // diparse sendiri-sendiri: angka di luar jangkauan f64 di
    // settings.json (mis. 1e400, bentuk inf yang bisa ditulis di
    // JSON) menggagalkan parse Value-nya sendiri saja, bukan
    // seluruh settings. Entri yang gagal parse dibuang di sini;
    // sisanya dibersihkan sanitized().
    let v = Box::<serde_json::value::RawValue>::deserialize(deserializer)?;
    let Ok(entries) = serde_json::from_str::<Vec<&serde_json::value::RawValue>>(v.get()) else {
        return Ok(Vec::new());
    };
    Ok(entries
        .iter()
        .filter_map(|e| serde_json::from_str::<serde_json::Value>(e.get()).ok())
        .collect())
}

/// Baca settings.json dengan toleransi per entri: token NaN /
/// Infinity / -Infinity di luar string (bukan JSON sah, tapi bisa
/// muncul dari edit tangan atau penulis lain) diganti null dulu
/// supaya entri site_zoom yang rusak itu saja yang dilewati
/// sanitized(), bukan seluruh file jatuh ke default. File yang
/// tetap tidak bisa diparse jadi Settings default, tidak crash.
pub fn parse_settings(text: &str) -> Settings {
    if let Ok(s) = serde_json::from_str::<Settings>(text) {
        return s.sanitized();
    }
    let cleaned = nullify_nonfinite_tokens(text);
    serde_json::from_str::<Settings>(&cleaned)
        .map(|s| s.sanitized())
        .unwrap_or_default()
}

fn nullify_nonfinite_tokens(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut in_string = false;
    while i < bytes.len() {
        let c = bytes[i] as char;
        if in_string {
            // Salin satu char UTF-8 utuh; escape menelan char berikut.
            let ch_len = text[i..].chars().next().map(|ch| ch.len_utf8()).unwrap_or(1);
            out.push_str(&text[i..i + ch_len]);
            i += ch_len;
            if c == '\\' && i < bytes.len() {
                let esc_len = text[i..].chars().next().map(|ch| ch.len_utf8()).unwrap_or(1);
                out.push_str(&text[i..i + esc_len]);
                i += esc_len;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == '"' {
            in_string = true;
            out.push(c);
            i += 1;
            continue;
        }
        let rest = &text[i..];
        let token_len = ["-Infinity", "Infinity", "NaN"]
            .iter()
            .find(|t| rest.starts_with(**t))
            .map(|t| t.len());
        if let Some(len) = token_len {
            let before_ok = out
                .chars()
                .last()
                .map(|p| !(p.is_ascii_alphanumeric() || p == '_'))
                .unwrap_or(true);
            let after_ok = rest[len..]
                .chars()
                .next()
                .map(|n| !(n.is_ascii_alphanumeric() || n == '_'))
                .unwrap_or(true);
            if before_ok && after_ok {
                out.push_str("null");
                i += len;
                continue;
            }
        }
        let ch_len = text[i..].chars().next().map(|ch| ch.len_utf8()).unwrap_or(1);
        out.push_str(&text[i..i + ch_len]);
        i += ch_len;
    }
    out
}

/// Aksen tunggal Hampa: biru cyan antariksa di atas hitam kebiruan.
/// Mode terang memakai biru lebih gelap supaya kontras teks tetap lolos.
pub const ACCENT_DARK: &str = "#57c8ff";
pub const ACCENT_LIGHT: &str = "#0b6fa8";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub dark: bool,
    pub lang: String,
    pub memory_limit_mb: u64,
    pub sekali_pakai_minutes: u64,
    pub dns: String,
    pub dns_custom: String,
    pub adblock: bool,
    pub idle_sleep_minutes: u64,
    pub profile: String,
    pub extensions: bool,
    /// Simpan kata sandi + isi otomatis formulir lewat
    /// penyimpanan profil WebView2 sendiri (Hampa tidak
    /// menyimpan kata sandi sendiri). Hanya tab normal yang
    /// mengikuti sakelar ini; tab privat dan Sekali Pakai
    /// selalu mati (password_autofill_enabled). Mematikan
    /// tidak menghapus yang sudah tersimpan.
    pub password_autofill: bool,
    /// Mesin pencari address bar: duckduckgo/bing/google/brave.
    pub search_engine: String,
    /// Selalu tampilkan host IDN sebagai punycode xn-- di
    /// permukaan baca (bilah alamat, panel, saran), tanpa
    /// pernah memaksa unicode bila penjaga homograf ragu.
    /// Bentuk yang disimpan, dibuka, dan disalin selalu
    /// kanonis xn-- apa pun nilai sakelar ini. Settings
    /// lama tanpa field ini berarti mati (tampil unicode
    /// hanya bila lolos penjaga homograf).
    #[serde(default)]
    pub always_punycode: bool,
    /// Urutan tampilan panel Bookmark profil ini saja.
    /// Memilih urutan hanya menulis settings.json profil
    /// ini; bookmarks.json dan ekspor tetap urutan
    /// tersimpan. Settings lama tanpa field ini, atau
    /// dengan nilai tidak dikenal, berarti Urutan
    /// tersimpan (de_bookmark_sort).
    #[serde(default, deserialize_with = "de_bookmark_sort")]
    pub bookmark_sort: BookmarkSort,
    /// Folder ekstensi yang dimatikan per satu (panel Ekstensi).
    pub disabled_extensions: Vec<String>,
    /// Zoom per situs profil ini: pasangan `[origin, zoom]`,
    /// urutan paling lama tidak dipakai di depan, paling baru di
    /// belakang. Zoom 100% tidak pernah disimpan (reset menghapus
    /// entri). Value mentah supaya entri rusak bisa dilewati
    /// satu-satu di sanitized(); baca/tulis lewat site_zoom_for /
    /// set_site_zoom saja.
    #[serde(default, deserialize_with = "de_site_zoom")]
    pub site_zoom: Vec<serde_json::Value>,
    /// Keputusan izin situs profil ini: tripel
    /// `[origin, jenis, diizinkan]`, urutan keputusan
    /// tertua di depan. Hanya keputusan "selalu" tab
    /// normal yang masuk sini; izin sekali dan tab
    /// privat/Sekali Pakai tidak pernah disimpan. Value
    /// mentah seperti site_zoom supaya entri rusak bisa
    /// dilewati satu-satu di sanitized(); baca/tulis
    /// lewat site_permission_peek / set_site_permission /
    /// revoke_site_permission saja.
    #[serde(default, deserialize_with = "de_site_zoom")]
    pub site_permissions: Vec<serde_json::Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dark: true,
            lang: "id".into(),
            memory_limit_mb: 1024,
            sekali_pakai_minutes: 15,
            dns: "system".into(),
            dns_custom: String::new(),
            adblock: true,
            idle_sleep_minutes: 10,
            profile: "Utama".into(),
            extensions: false,
            password_autofill: true,
            search_engine: "duckduckgo".into(),
            always_punycode: false,
            bookmark_sort: BookmarkSort::Stored,
            disabled_extensions: Vec::new(),
            site_zoom: Vec::new(),
            site_permissions: Vec::new(),
        }
    }
}

/// Satu entri site_zoom yang sah: pasangan `[origin, zoom]` dengan
/// origin persis bentuk kanonis site_origin() dan zoom angka
/// berhingga di rentang, bukan 100% (itu artinya tidak ada entri).
fn site_zoom_entry(e: &serde_json::Value) -> Option<(String, f64)> {
    let pair = e.as_array()?;
    if pair.len() != 2 {
        return None;
    }
    let origin = pair[0].as_str()?;
    if site_origin(origin).as_deref() != Some(origin) {
        return None;
    }
    let zoom = pair[1].as_f64()?;
    if !zoom.is_finite() || !(ZOOM_MIN..=ZOOM_MAX).contains(&zoom) || (zoom - 1.0).abs() <= 1e-9 {
        return None;
    }
    Some((origin.to_string(), zoom))
}

/// Bersihkan daftar site_zoom mentah: entri rusak dilewati satu-satu,
/// entri sah lain tetap dipakai. Origin dobel: yang terakhir menang
/// dan jadi paling baru dipakai. Batas 200, tertua dibuang.
fn clean_site_zoom(raw: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
    let mut out: Vec<serde_json::Value> = Vec::new();
    for e in &raw {
        let Some((origin, zoom)) = site_zoom_entry(e) else { continue };
        out.retain(|x| site_zoom_entry(x).map(|(o, _)| o != origin).unwrap_or(true));
        out.push(serde_json::json!([origin, zoom]));
    }
    if out.len() > SITE_ZOOM_MAX_ENTRIES {
        let drop = out.len() - SITE_ZOOM_MAX_ENTRIES;
        out.drain(..drop);
    }
    out
}

/// Batas keputusan izin situs tersimpan per profil;
/// keputusan tertua dibuang lebih dulu dan situsnya
/// ditanya lagi pada permintaan berikutnya.
pub const SITE_PERMISSION_MAX_ENTRIES: usize = 500;

/// Jenis izin situs yang dilaporkan host WebView2
/// (COREWEBVIEW2_PERMISSION_KIND). Kode di luar daftar
/// yang dikenal jadi Unknown dan selalu ditolak tanpa
/// dialog: izin yang tidak bisa dijelaskan jujur ke
/// user tidak pernah diizinkan diam-diam.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SitePermissionKind {
    Camera,
    Microphone,
    Geolocation,
    Notifications,
    ClipboardRead,
    FileReadWrite,
    OtherSensors,
    Midi,
    WindowManagement,
    Autoplay,
    LocalFonts,
    MultipleDownloads,
    Unknown(i32),
}

impl SitePermissionKind {
    /// Kode COREWEBVIEW2_PERMISSION_KIND dari host.
    pub fn from_code(code: i32) -> Self {
        match code {
            1 => Self::Microphone,
            2 => Self::Camera,
            3 => Self::Geolocation,
            4 => Self::Notifications,
            5 => Self::OtherSensors,
            6 => Self::ClipboardRead,
            7 => Self::MultipleDownloads,
            8 => Self::FileReadWrite,
            9 => Self::Autoplay,
            10 => Self::LocalFonts,
            11 => Self::Midi,
            12 => Self::WindowManagement,
            other => Self::Unknown(other),
        }
    }

    /// Kunci simpan stabil di settings.json; None buat
    /// Unknown (tidak pernah disimpan).
    pub fn key(&self) -> Option<&'static str> {
        Some(match self {
            Self::Camera => "camera",
            Self::Microphone => "microphone",
            Self::Geolocation => "geolocation",
            Self::Notifications => "notifications",
            Self::ClipboardRead => "clipboard-read",
            Self::FileReadWrite => "file-read-write",
            Self::OtherSensors => "other-sensors",
            Self::Midi => "midi",
            Self::WindowManagement => "window-management",
            Self::Autoplay => "autoplay",
            Self::LocalFonts => "local-fonts",
            Self::MultipleDownloads => "multiple-downloads",
            Self::Unknown(_) => return None,
        })
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "camera" => Self::Camera,
            "microphone" => Self::Microphone,
            "geolocation" => Self::Geolocation,
            "notifications" => Self::Notifications,
            "clipboard-read" => Self::ClipboardRead,
            "file-read-write" => Self::FileReadWrite,
            "other-sensors" => Self::OtherSensors,
            "midi" => Self::Midi,
            "window-management" => Self::WindowManagement,
            "autoplay" => Self::Autoplay,
            "local-fonts" => Self::LocalFonts,
            "multiple-downloads" => Self::MultipleDownloads,
            _ => return None,
        })
    }

    /// Izin yang menyentuh perangkat/data pribadi:
    /// hanya boleh ditanyakan di HTTPS atau HTTP
    /// loopback, di HTTP lain ditolak tanpa dialog.
    pub fn is_sensitive(&self) -> bool {
        matches!(
            self,
            Self::Camera
                | Self::Microphone
                | Self::Geolocation
                | Self::Notifications
                | Self::ClipboardRead
                | Self::FileReadWrite
                | Self::OtherSensors
                | Self::Midi
                | Self::WindowManagement
        )
    }

    /// Izin ringan yang tidak ditanyakan lewat panel:
    /// tanpa keputusan tersimpan, perilaku bawaan host
    /// yang berlaku (mis. putar otomatis media tidak
    /// memunculkan pertanyaan tiap halaman). Keputusan
    /// tersimpan hasil edit tangan tetap dihormati.
    pub fn is_host_default(&self) -> bool {
        matches!(
            self,
            Self::Autoplay | Self::LocalFonts | Self::MultipleDownloads
        )
    }

    pub fn label(&self, en: bool) -> String {
        match (self, en) {
            (Self::Camera, false) => "Kamera".into(),
            (Self::Camera, true) => "Camera".into(),
            (Self::Microphone, false) => "Mikrofon".into(),
            (Self::Microphone, true) => "Microphone".into(),
            (Self::Geolocation, false) => "Lokasi".into(),
            (Self::Geolocation, true) => "Location".into(),
            (Self::Notifications, false) => "Notifikasi".into(),
            (Self::Notifications, true) => "Notifications".into(),
            (Self::ClipboardRead, false) => "Baca papan klip".into(),
            (Self::ClipboardRead, true) => "Clipboard read".into(),
            (Self::FileReadWrite, false) => "Baca/tulis berkas".into(),
            (Self::FileReadWrite, true) => "File read/write".into(),
            (Self::OtherSensors, false) => "Sensor lain".into(),
            (Self::OtherSensors, true) => "Other sensors".into(),
            (Self::Midi, false) => "Perangkat MIDI".into(),
            (Self::Midi, true) => "MIDI devices".into(),
            (Self::WindowManagement, false) => "Kelola jendela".into(),
            (Self::WindowManagement, true) => "Window management".into(),
            (Self::Autoplay, false) => "Putar otomatis media".into(),
            (Self::Autoplay, true) => "Media autoplay".into(),
            (Self::LocalFonts, false) => "Font lokal".into(),
            (Self::LocalFonts, true) => "Local fonts".into(),
            (Self::MultipleDownloads, false) => "Unduhan otomatis ganda".into(),
            (Self::MultipleDownloads, true) => "Multiple automatic downloads".into(),
            (Self::Unknown(code), false) => format!("Izin tidak dikenal (kode {code})"),
            (Self::Unknown(code), true) => format!("Unknown permission (code {code})"),
        }
    }
}

/// Hasil gerbang izin buat satu permintaan: boleh
/// ditanyakan ke user (dengan origin kanonik peminta),
/// ditolak tanpa dialog, atau diserahkan ke perilaku
/// bawaan host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionGate {
    Ask(String),
    Deny,
    HostDefault,
}

/// Host loopback saja (localhost, subdomain .localhost,
/// 127.0.0.0/8, ::1). IP privat lain bukan loopback:
/// HTTP ke sana tetap menolak izin sensitif.
pub fn is_loopback_host(host: &str) -> bool {
    let h = host.trim().trim_start_matches('[').trim_end_matches(']');
    let h = h.to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".localhost") {
        return true;
    }
    if let Ok(ip) = h.parse::<std::net::Ipv4Addr>() {
        return ip.is_loopback();
    }
    if let Ok(ip) = h.parse::<std::net::Ipv6Addr>() {
        return ip.is_loopback();
    }
    false
}

fn origin_host(origin: &str) -> &str {
    let authority = origin.split_once("://").map(|(_, a)| a).unwrap_or("");
    if let Some(rest) = authority.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    }
}

/// Gerbang izin dari URI peminta yang dilaporkan host
/// (origin frame peminta, bukan situs utama: iframe
/// lintas origin tidak mewarisi izin situs utama).
/// Origin buram/tidak pasti (data:, blob:, file:,
/// about:, kosong, rusak) ditolak. HTTPS boleh
/// ditanya; HTTP hanya loopback; HTTP publik dan IP
/// privat menolak izin sensitif tanpa dialog.
pub fn permission_gate(uri: &str, kind: SitePermissionKind) -> PermissionGate {
    if matches!(kind, SitePermissionKind::Unknown(_)) {
        return PermissionGate::Deny;
    }
    let Some(origin) = site_origin(uri) else {
        return PermissionGate::Deny;
    };
    if kind.is_host_default() {
        return PermissionGate::HostDefault;
    }
    if origin.starts_with("https://") || is_loopback_host(origin_host(&origin)) {
        PermissionGate::Ask(origin)
    } else {
        PermissionGate::Deny
    }
}

/// Satu entri site_permissions yang sah: tripel
/// `[origin, jenis, diizinkan]` dengan origin kanonik,
/// jenis dikenal, dan keputusan boolean. Entri yang
/// gerbangnya menolak (mis. kamera HTTP publik hasil
/// edit tangan) ikut dibuang supaya panel tidak
/// menampilkan keputusan yang tidak pernah berlaku.
fn site_permission_entry(
    e: &serde_json::Value,
) -> Option<(String, SitePermissionKind, bool)> {
    let triple = e.as_array()?;
    if triple.len() != 3 {
        return None;
    }
    let origin = triple[0].as_str()?;
    if site_origin(origin).as_deref() != Some(origin) {
        return None;
    }
    let kind = SitePermissionKind::from_key(triple[1].as_str()?)?;
    let allowed = triple[2].as_bool()?;
    if permission_gate(origin, kind) == PermissionGate::Deny {
        return None;
    }
    Some((origin.to_string(), kind, allowed))
}

/// Bersihkan daftar site_permissions mentah: entri
/// rusak dilewati satu-satu, pasangan origin+jenis
/// dobel yang terakhir menang dan jadi paling baru.
/// Batas 500, tertua dibuang.
fn clean_site_permissions(raw: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
    // Satu lintasan dari belakang: kemunculan terakhir
    // pasangan origin+jenis yang menang, urutan relatif
    // keputusan yang bertahan tetap seperti semula.
    let mut seen: std::collections::HashSet<(String, SitePermissionKind)> =
        std::collections::HashSet::new();
    let mut out: Vec<serde_json::Value> = Vec::new();
    for e in raw.iter().rev() {
        let Some((origin, kind, allowed)) = site_permission_entry(e) else {
            continue;
        };
        if seen.insert((origin.clone(), kind)) {
            out.push(serde_json::json!([origin, kind.key(), allowed]));
        }
    }
    out.reverse();
    if out.len() > SITE_PERMISSION_MAX_ENTRIES {
        let drop = out.len() - SITE_PERMISSION_MAX_ENTRIES;
        out.drain(..drop);
    }
    out
}

/// Label keputusan tersimpan dua bahasa.
pub fn permission_decision_label(allowed: bool, en: bool) -> &'static str {
    match (allowed, en) {
        (true, false) => "Selalu diizinkan",
        (true, true) => "Always allowed",
        (false, false) => "Selalu ditolak",
        (false, true) => "Always denied",
    }
}

/// Urutan tetap baris izin panel Info situs: kamera,
/// mikrofon, lokasi, notifikasi, lalu jenis lain yang
/// dilaporkan host. Urutan ini tidak mengikuti waktu
/// keputusan berubah, jadi baris tidak berpindah-pindah
/// sesudah satu izin dicabut atau disimpan ulang.
pub const SITE_PERMISSION_ORDER: [SitePermissionKind; 12] = [
    SitePermissionKind::Camera,
    SitePermissionKind::Microphone,
    SitePermissionKind::Geolocation,
    SitePermissionKind::Notifications,
    SitePermissionKind::ClipboardRead,
    SitePermissionKind::FileReadWrite,
    SitePermissionKind::OtherSensors,
    SitePermissionKind::Midi,
    SitePermissionKind::WindowManagement,
    SitePermissionKind::Autoplay,
    SitePermissionKind::LocalFonts,
    SitePermissionKind::MultipleDownloads,
];

/// Label pendek keputusan di panel Info situs. Panel
/// profil (Izin situs) tetap memakai label "selalu"
/// di atas; di sini barisnya sudah jelas izin situs
/// aktif yang tersimpan.
pub fn site_permission_decision_label(allowed: bool, en: bool) -> &'static str {
    match (allowed, en) {
        (true, false) => "Diizinkan",
        (true, true) => "Allowed",
        (false, false) => "Ditolak",
        (false, true) => "Denied",
    }
}

impl Settings {
    pub fn sanitized(mut self) -> Self {
        self.sekali_pakai_minutes = self.sekali_pakai_minutes.clamp(5, 60);
        self.memory_limit_mb = self.memory_limit_mb.clamp(256, 16384);
        if self.lang != "en" {
            self.lang = "id".into();
        }
        const DNS: &[&str] = &[
            "system",
            "google",
            "cloudflare",
            "quad9",
            "adguard",
            "opendns",
            "cleanbrowsing",
            "custom",
        ];
        if !DNS.contains(&self.dns.as_str()) {
            self.dns = "system".into();
        }
        if !SEARCH_ENGINES.contains(&self.search_engine.as_str()) {
            self.search_engine = "duckduckgo".into();
        }
        if !PROFILES.contains(&self.profile.as_str()) {
            self.profile = "Utama".into();
        }
        self.disabled_extensions.retain(|d| {
            !d.is_empty() && !d.contains('/') && !d.contains('\\') && d != ".."
        });
        self.disabled_extensions.sort();
        self.disabled_extensions.dedup();
        self.site_zoom = clean_site_zoom(std::mem::take(&mut self.site_zoom));
        self.site_permissions =
            clean_site_permissions(std::mem::take(&mut self.site_permissions));
        self
    }

    /// Zoom tersimpan buat origin URL ini, tanpa mengubah urutan
    /// LRU (buat tab tidur/restore yang belum benar-benar dibuka).
    /// None = tidak ada entri atau URL bukan http/https.
    pub fn site_zoom_peek(&self, url: &str) -> Option<f64> {
        let origin = site_origin(url)?;
        self.site_zoom.iter().rev().find_map(|e| {
            let (o, z) = site_zoom_entry(e)?;
            (o == origin).then_some(z)
        })
    }

    /// Zoom tersimpan buat origin URL ini sekaligus menandai
    /// entri itu paling baru dipakai (pindah ke belakang), buat
    /// navigasi/bangun tab yang benar-benar menampilkan situsnya.
    /// Pemanggil menyimpan settings kalau hasilnya Some supaya
    /// urutan LRU ikut tersimpan.
    pub fn site_zoom_for(&mut self, url: &str) -> Option<f64> {
        let origin = site_origin(url)?;
        let pos = self
            .site_zoom
            .iter()
            .rposition(|e| site_zoom_entry(e).map(|(o, _)| o == origin).unwrap_or(false))?;
        let entry = self.site_zoom.remove(pos);
        let zoom = site_zoom_entry(&entry).map(|(_, z)| z)?;
        self.site_zoom.push(entry);
        Some(zoom)
    }

    /// Simpan zoom buat origin URL ini. Zoom 100% (reset) menghapus
    /// entri. URL bukan http/https, zoom bukan angka berhingga, atau
    /// di luar rentang 0.3..=3.0 ditolak (false, tidak ada yang
    /// berubah). Entri yang ditulis jadi paling baru dipakai;
    /// melewati 200 entri, yang paling lama tidak dipakai dibuang.
    pub fn set_site_zoom(&mut self, url: &str, zoom: f64) -> bool {
        let Some(origin) = site_origin(url) else { return false };
        if !zoom.is_finite() || !(ZOOM_MIN..=ZOOM_MAX).contains(&zoom) {
            return false;
        }
        self.site_zoom = clean_site_zoom(std::mem::take(&mut self.site_zoom));
        self.site_zoom
            .retain(|e| site_zoom_entry(e).map(|(o, _)| o != origin).unwrap_or(true));
        if (zoom - 1.0).abs() > 1e-9 {
            self.site_zoom
                .push(serde_json::json!([origin, zoom]));
            if self.site_zoom.len() > SITE_ZOOM_MAX_ENTRIES {
                let drop = self.site_zoom.len() - SITE_ZOOM_MAX_ENTRIES;
                self.site_zoom.drain(..drop);
            }
        }
        true
    }

    /// Keputusan izin tersimpan buat origin kanonik +
    /// jenis ini, tanpa mengubah urutan. None = belum
    /// ada keputusan, tanyakan ke user.
    pub fn site_permission_peek(
        &self,
        origin: &str,
        kind: SitePermissionKind,
    ) -> Option<bool> {
        self.site_permissions.iter().rev().find_map(|e| {
            let (o, k, allowed) = site_permission_entry(e)?;
            (o == origin && k == kind).then_some(allowed)
        })
    }

    /// Semua keputusan tersimpan, paling baru dulu,
    /// buat panel Izin situs profil aktif.
    pub fn site_permissions_list(&self) -> Vec<(String, SitePermissionKind, bool)> {
        self.site_permissions
            .iter()
            .rev()
            .filter_map(site_permission_entry)
            .collect()
    }

    /// Keputusan tersimpan buat origin URL ini saja,
    /// dalam urutan tetap SITE_PERMISSION_ORDER. URL
    /// dinormalisasi lewat site_origin() yang sama
    /// dengan kunci simpan izin (skema + host huruf
    /// kecil + port bukan bawaan, tanpa userinfo/path),
    /// jadi panel tidak pernah memakai kunci kedua yang
    /// beda. Subdomain, skema, dan port lain adalah
    /// origin lain dan tidak ikut. Entri rusak dilewati
    /// satu-satu; pasangan dobel yang terakhir menang.
    /// URL bukan http/https: kosong.
    pub fn site_permissions_for_origin(
        &self,
        url: &str,
    ) -> Vec<(SitePermissionKind, bool)> {
        let Some(origin) = site_origin(url) else {
            return Vec::new();
        };
        let mut found: Vec<(SitePermissionKind, bool)> = Vec::new();
        for e in &self.site_permissions {
            let Some((o, kind, allowed)) = site_permission_entry(e) else {
                continue;
            };
            if o != origin {
                continue;
            }
            if let Some(slot) = found.iter_mut().find(|(k, _)| *k == kind) {
                slot.1 = allowed;
            } else {
                found.push((kind, allowed));
            }
        }
        SITE_PERMISSION_ORDER
            .iter()
            .filter_map(|kind| {
                found
                    .iter()
                    .find(|(k, _)| k == kind)
                    .map(|(_, allowed)| (*kind, *allowed))
            })
            .collect()
    }

    /// Cabut semua keputusan tersimpan origin URL ini
    /// sekaligus, langsung tanpa konfirmasi di pemanggil:
    /// mencabut izin adalah aksi privasi yang harus
    /// segera berlaku buat permintaan berikutnya.
    /// Origin lain tidak disentuh, entri rusak dilewati
    /// apa adanya. Mengembalikan jumlah keputusan sah
    /// yang terhapus; nol berarti tidak ada yang berubah.
    pub fn revoke_site_permissions_for_origin(&mut self, url: &str) -> usize {
        let Some(origin) = site_origin(url) else {
            return 0;
        };
        let mut removed = 0usize;
        self.site_permissions.retain(|e| {
            match site_permission_entry(e) {
                Some((o, _, _)) if o == origin => {
                    removed += 1;
                    false
                }
                _ => true,
            }
        });
        removed
    }

    /// Simpan keputusan "selalu" buat origin kanonik +
    /// jenis ini. Origin tidak kanonik, jenis tidak
    /// dikenal, atau gerbang menolak (HTTP bukan
    /// loopback buat izin sensitif) ditolak: false,
    /// tidak ada yang berubah. Melewati 500 entri,
    /// keputusan tertua dibuang.
    pub fn set_site_permission(
        &mut self,
        origin: &str,
        kind: SitePermissionKind,
        allowed: bool,
    ) -> bool {
        if site_origin(origin).as_deref() != Some(origin)
            || permission_gate(origin, kind) != PermissionGate::Ask(origin.to_string())
        {
            return false;
        }
        self.site_permissions =
            clean_site_permissions(std::mem::take(&mut self.site_permissions));
        self.site_permissions.retain(|e| {
            site_permission_entry(e)
                .map(|(o, k, _)| !(o == origin && k == kind))
                .unwrap_or(true)
        });
        self.site_permissions
            .push(serde_json::json!([origin, kind.key(), allowed]));
        if self.site_permissions.len() > SITE_PERMISSION_MAX_ENTRIES {
            let drop = self.site_permissions.len() - SITE_PERMISSION_MAX_ENTRIES;
            self.site_permissions.drain(..drop);
        }
        true
    }

    /// Cabut keputusan tersimpan origin + jenis ini;
    /// permintaan berikutnya ditanyakan lagi. True
    /// bila memang ada entri yang terhapus.
    pub fn revoke_site_permission(
        &mut self,
        origin: &str,
        kind: SitePermissionKind,
    ) -> bool {
        let before = self.site_permissions.len();
        self.site_permissions.retain(|e| {
            site_permission_entry(e)
                .map(|(o, k, _)| !(o == origin && k == kind))
                .unwrap_or(true)
        });
        self.site_permissions.len() != before
    }

    pub fn accent(&self) -> &'static str {
        if self.dark { ACCENT_DARK } else { ACCENT_LIGHT }
    }

    /// Template DoH untuk pilihan DNS, None untuk sistem.
    pub fn doh_template(&self) -> Option<String> {
        let t = match self.dns.as_str() {
            "google" => "https://dns.google/dns-query",
            "cloudflare" => "https://cloudflare-dns.com/dns-query",
            "quad9" => "https://dns.quad9.net/dns-query",
            "adguard" => "https://dns.adguard-dns.com/dns-query",
            "opendns" => "https://doh.opendns.com/dns-query",
            "cleanbrowsing" => "https://doh.cleanbrowsing.org/doh/family-filter/",
            "custom" if self.dns_custom.starts_with("https://") => {
                return Some(self.dns_custom.clone())
            }
            _ => return None,
        };
        Some(t.to_string())
    }

    /// Satu string argumen untuk SEMUA WebView dalam satu environment.
    /// Argumen berbeda di user data folder yang sama membuat WebView
    /// gagal dibuat, dan argumen tambahan menggusur bawaan wry, jadi
    /// bawaan wry (SmartScreen mati dll) disertakan lagi eksplisit.
    /// Flag hemat: tanpa spare renderer, satu renderer per situs,
    /// plafon renderer, tanpa back-forward cache, cache disk dibatasi.
    pub fn browser_args(&self) -> String {
        let mut enable = "RemoveRedirectionBitmap".to_string();
        let mut extra = String::new();
        if let Some(t) = self.doh_template() {
            enable.push_str(",DnsOverHttps");
            extra = format!(
                " --dns-over-https-mode=secure --dns-over-https-templates={t}"
            );
        }
        let ext = if self.extensions { "" } else { "--disable-extensions" };
        format!(
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,SpareRendererForSitePerProcess,BackForwardCache,Translate,MediaRouter,OptimizationHints \
             --enable-features={enable} --process-per-site --renderer-process-limit=6 --disable-gpu --in-process-gpu --disable-software-rasterizer {ext} --disable-component-update --disable-background-networking \
             --disk-cache-size=134217728 --media-cache-size=67108864{extra}"
        )
    }
}

/// Simpan kata sandi + isi otomatis formulir boleh jalan di
/// tab ini? Hanya tab normal yang mengikuti sakelar profil;
/// tab privat, Sekali Pakai, dan jenis asing selalu mati apa
/// pun sakelarnya, jadi tab privat tidak pernah membalik
/// sakelar profil dan tidak pernah menyimpan/mengisi. Nilai
/// kind persis Kind::as_str di main.rs.
pub fn password_autofill_enabled(setting: bool, kind: &str) -> bool {
    setting && kind == "normal"
}

/// Satu ekstensi unpacked yang terpasang di folder extensions.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtensionInfo {
    pub folder: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub permissions: Vec<String>,
    pub manifest_version: u64,
    pub valid: bool,
    pub error: String,
}

/// Baca manifest.json ekstensi Chrome. Manifest rusak tidak bikin
/// aplikasi crash: valid=false dengan alasan terus terang, ekstensi
/// itu tidak dimuat. Nama __MSG_..__ (i18n) jatuh ke nama folder.
pub fn parse_extension_manifest(folder: &str, json: &str) -> ExtensionInfo {
    let mut info = ExtensionInfo {
        folder: folder.to_string(),
        name: folder.to_string(),
        version: String::new(),
        description: String::new(),
        permissions: Vec::new(),
        manifest_version: 0,
        valid: false,
        error: String::new(),
    };
    let v: serde_json::Value = match serde_json::from_str(json) {
        Ok(v) => v,
        Err(e) => {
            info.error = format!("manifest.json rusak: {e}");
            return info;
        }
    };
    info.manifest_version = v.get("manifest_version").and_then(|x| x.as_u64()).unwrap_or(0);
    if info.manifest_version != 2 && info.manifest_version != 3 {
        info.error = format!("manifest_version {} tidak didukung", info.manifest_version);
        return info;
    }
    if let Some(n) = v.get("name").and_then(|x| x.as_str()) {
        if !n.starts_with("__MSG_") && !n.trim().is_empty() {
            info.name = n.trim().to_string();
        }
    }
    info.version = v.get("version").and_then(|x| x.as_str()).unwrap_or("").to_string();
    if let Some(d) = v.get("description").and_then(|x| x.as_str()) {
        if !d.starts_with("__MSG_") {
            info.description = d.trim().to_string();
        }
    }
    for key in ["permissions", "host_permissions", "optional_permissions", "optional_host_permissions"] {
        if let Some(arr) = v.get(key).and_then(|x| x.as_array()) {
            for item in arr {
                if let Some(p) = item.as_str() {
                    if !info.permissions.iter().any(|x| x == p) {
                        info.permissions.push(p.to_string());
                    }
                }
            }
        }
    }
    // Izin content script host ikut ditampilkan: itu yang paling
    // menentukan halaman mana yang bisa dibaca/diubah ekstensi.
    if let Some(arr) = v.get("content_scripts").and_then(|x| x.as_array()) {
        for cs in arr {
            if let Some(matches) = cs.get("matches").and_then(|x| x.as_array()) {
                for m in matches {
                    if let Some(p) = m.as_str() {
                        let label = format!("content: {p}");
                        if !info.permissions.contains(&label) {
                            info.permissions.push(label);
                        }
                    }
                }
            }
        }
    }
    info.valid = true;
    info
}

/// Ekstensi yang benar-benar dimuat: valid, tidak dimatikan per satu.
pub fn extension_enabled(info: &ExtensionInfo, disabled: &[String]) -> bool {
    info.valid && !disabled.iter().any(|d| d == &info.folder)
}

/// URL dari argumen baris perintah (klik tautan saat Hampa jadi
/// browser default, atau `hampa.exe https://...`). Hanya http/https
/// yang diterima; argumen lain diabaikan.
pub fn startup_url<I: Iterator<Item = String>>(args: I) -> Option<String> {
    args.skip(1).find(|a| a.starts_with("http://") || a.starts_with("https://"))
}

/// Tab Sekali Pakai kedaluwarsa?
pub fn sekali_pakai_expired(created_unix: u64, now_unix: u64, minutes: u64) -> bool {
    now_unix >= created_unix.saturating_add(minutes.clamp(5, 60) * 60)
}

pub fn sekali_pakai_remaining_secs(created_unix: u64, now_unix: u64, minutes: u64) -> u64 {
    created_unix
        .saturating_add(minutes.clamp(5, 60) * 60)
        .saturating_sub(now_unix)
}

/// Kebijakan tidur: tab bukan aktif yang idle melewati batas, atau
/// semua tab bukan aktif bila RAM melewati batas memori.
pub fn should_sleep(
    is_active: bool,
    idle_secs: u64,
    idle_limit_minutes: u64,
    ram_mb: u64,
    ram_limit_mb: u64,
) -> bool {
    if is_active {
        return false;
    }
    if ram_limit_mb > 0 && ram_mb > ram_limit_mb {
        return true;
    }
    idle_limit_minutes > 0 && idle_secs >= idle_limit_minutes * 60
}

/// Rasio RAM 0..=1 terhadap batas, buat lebar bar meter RAM.
/// Batas tab bangun: maks 3 WebView hidup (aktif + 2 terakhir dipakai).
/// Indeks tab latar yang harus tidur, paling lama tidak dipakai dulu.
pub fn tabs_to_sleep(awake: &[(usize, u64)], active: usize, max_awake: usize) -> Vec<usize> {
    if awake.len() <= max_awake {
        return Vec::new();
    }
    let mut latar: Vec<(usize, u64)> = awake.iter().copied().filter(|(i, _)| *i != active).collect();
    latar.sort_by_key(|(_, idle)| std::cmp::Reverse(*idle));
    latar.into_iter().take(awake.len() - max_awake).map(|(i, _)| i).collect()
}

/// Posisi sisip duplikat tab: tepat di kanan tab asal, tidak
/// pernah melewati ujung daftar. Duplikat tab ter-pin tidak ikut
/// ter-pin, jadi ia mendarat tepat sesudah grup pin di kiri
/// supaya grup pin tetap utuh di ujung kiri.
pub fn duplicate_insert_index(active: usize, tab_count: usize, pinned: &[bool]) -> usize {
    if pinned.get(active) == Some(&true) {
        pinned_count(pinned).min(tab_count)
    } else {
        (active + 1).min(tab_count)
    }
}

/// Posisi sisip + grup tab hasil `target=_blank`/
/// `window.open` (Baldur/Khonsu): tepat sesudah jangkar
/// (tab sumber, atau anak terakhir dari sumber yang sama
/// supaya beberapa bukaan berurutan mempertahankan urutan
/// kliknya), tab baru langsung aktif di pemanggil. Jenis
/// mengikuti jenis tertangkap tab sumber dan tidak pernah
/// diubah grup/pin: grup hanya diteruskan ke anak normal
/// dari sumber bergrup (grup memang hanya buat tab normal
/// bukan beranda tidak tersemat, lihat can_group_tab;
/// privat/sekali pakai tidak pernah bergrup supaya tidak
/// meninggalkan jejak di sesi tersimpan). Pin tidak
/// diwarisi: anak sumber tersemat mendarat sebagai tab
/// tak-tersemat pertama sesudah zona pin, tanpa grup.
/// Jangkar hilang (tab sumber sudah ditutup sebelum event
/// diproses): anak tetap sejenis jenis tertangkapnya dan
/// mendarat di ujung strip, tanpa grup (Freya).
pub fn new_window_insert(
    anchor: Option<usize>,
    kind: &str,
    url: &str,
    pinned: &[bool],
    groups: &[Option<String>],
) -> (usize, Option<String>) {
    let count = pinned.len().min(groups.len());
    let Some(anchor) = anchor.filter(|a| *a < count) else {
        return (count, None);
    };
    if pinned[anchor] {
        return (duplicate_insert_index(anchor, count, pinned), None);
    }
    let group = if can_group_tab(kind, url, false) {
        groups[anchor].clone()
    } else {
        None
    };
    ((anchor + 1).min(count), group)
}

/// Posisi sisip + grup tab "Tempel dan jalan": tepat sesudah
/// tab aktif dan masuk grup yang sama seperti duplikat,
/// kecuali tab aktif ter-pin (mendarat sesudah grup pin,
/// tidak ikut ter-pin, tanpa grup) dan tab aktif di grup
/// terlipat (tab baru di luar grup, sesudah anggota terakhir
/// grup itu supaya anggota grup tetap bersebelahan dan hasil
/// tempel langsung terlihat tanpa membuka lipatan).
pub fn paste_go_insert(
    active: usize,
    pinned: &[bool],
    groups: &[Option<String>],
    collapsed: &[String],
) -> (usize, Option<String>) {
    if pinned.get(active) == Some(&true) {
        return (duplicate_insert_index(active, pinned.len(), pinned), None);
    }
    match groups.get(active).and_then(|g| g.as_ref()) {
        Some(g) if collapsed.iter().any(|c| c == g) => {
            let after_last = groups
                .iter()
                .rposition(|x| x.as_deref() == Some(g.as_str()))
                .map(|i| i + 1)
                .unwrap_or(active + 1);
            (after_last.min(groups.len()), None)
        }
        Some(g) => ((active + 1).min(groups.len()), Some(g.clone())),
        None => ((active + 1).min(groups.len()), None),
    }
}

/// Jumlah tab ter-pin dalam daftar.
pub fn pinned_count(pinned: &[bool]) -> usize {
    pinned.iter().filter(|p| **p).count()
}

/// Tab yang boleh di-pin: hanya tab normal yang bukan beranda.
/// Tab privat, sekali pakai, dan beranda ditolak.
pub fn can_pin_tab(kind: &str, url: &str) -> bool {
    kind == "normal" && url != HOME_URL
}

/// Indeks tujuan pin: tab asal dikeluarkan dulu dari daftar,
/// lalu disisipkan di indeks ini, yaitu di ujung grup pin kiri.
/// Tab yang sudah ter-pin tidak berpindah.
pub fn pin_insert_index(pinned: &[bool], active: usize) -> usize {
    if pinned.get(active) == Some(&true) {
        return active;
    }
    pinned_count(pinned).min(pinned.len().saturating_sub(1))
}

/// Indeks tujuan lepas pin: tab asal dikeluarkan dulu, lalu
/// disisipkan tepat sesudah grup pin yang tersisa. Tab yang
/// tidak ter-pin tidak berpindah.
pub fn unpin_insert_index(pinned: &[bool], active: usize) -> usize {
    if pinned.get(active) != Some(&true) {
        return active;
    }
    pinned_count(pinned).saturating_sub(1)
}

/// Urutan indeks hasil partisi stabil: tab ter-pin dulu, lalu
/// sisanya, urutan relatif di dalam tiap grup dipertahankan.
/// Dipakai saat memulihkan sesi supaya grup pin kembali di kiri
/// walau sesi lama urutannya campur.
pub fn pinned_partition_order(pinned: &[bool]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..pinned.len()).filter(|i| pinned[*i]).collect();
    order.extend((0..pinned.len()).filter(|i| !pinned[*i]));
    order
}

/// Batas tumpukan tab tertutup yang bisa dipulihkan
/// (Ctrl+Shift+T). Tumpukan hidup di memori sesi saja, tidak
/// pernah ditulis ke disk: tab privat dan sekali pakai tidak
/// masuk, dan restart mengosongkannya.
pub const MAX_CLOSED_TABS: usize = 25;

/// Batas tumpukan grup tertutup yang bisa dipulihkan utuh
/// (Pangu 28 Des 19.01: maks 10 grup). Sama seperti tab
/// tertutup: memori sesi saja, tidak ke disk/log/sinkron
/// (Bastet; beda usul Frigg bertahan restart ditolak demi
/// privasi dan konsistensi tumpukan tab tertutup), restart
/// mengosongkannya, tab privat/sekali pakai tidak masuk.
pub const MAX_CLOSED_GROUPS: usize = 10;

/// Nama grup hasil pulihan: nama asal dipertahankan, kecuali
/// grup terbuka sudah memakai nama itu, maka akhiran
/// "(pulihan)"/"(restored)" (Agni) supaya tidak gabung atau
/// menimpa grup yang masih terbuka. Akhiran berulang bila
/// nama berakhiran pun sudah dipakai.
pub fn restored_group_name(existing: &[String], name: &str, en: bool) -> String {
    if !existing.iter().any(|g| g == name) {
        return name.to_string();
    }
    let suffix = if en { " (restored)" } else { " (pulihan)" };
    let mut candidate = format!("{name}{suffix}");
    while existing.iter().any(|g| g == &candidate) {
        candidate.push_str(suffix);
    }
    candidate
}

/// Label menu pulihkan grup tertutup (Bixia/Fengbo): menu
/// saja tanpa shortcut baru, menyebut nama grup dan jumlah
/// tab persis; kosong berarti tidak ada yang bisa
/// dipulihkan, label jujur dan item nonaktif.
pub fn restore_closed_group_label(name: &str, count: usize, en: bool) -> String {
    if count == 0 {
        return if en {
            "Restore closed group (none)".into()
        } else {
            "Pulihkan grup tertutup (tidak ada)".into()
        };
    }
    if en {
        format!("Restore closed group \u{201c}{name}\u{201d} ({count} tabs)")
    } else {
        format!("Pulihkan grup tertutup \u{201c}{name}\u{201d} ({count} tab)")
    }
}

/// Toast sesudah grup dipulihkan (Bixia): nama hasil akhir
/// dan jumlah tab yang benar-benar dipulihkan.
pub fn restored_group_toast(name: &str, count: usize, en: bool) -> String {
    if en {
        format!("Group \u{201c}{name}\u{201d} restored \u{b7} {count} tab(s)")
    } else {
        format!("Grup \u{201c}{name}\u{201d} dipulihkan \u{b7} {count} tab")
    }
}

/// Tab yang boleh masuk tumpukan pulih: hanya tab normal bukan
/// beranda. Privat/sekali pakai ditolak supaya URL-nya tidak
/// tertinggal di mana pun sesudah ditutup.
/// Indeks tab tujuan Ctrl+angka (putusan Athena 27 Des 04.01):
/// penomoran urutan tampil apa adanya, pin/beranda/privat/sekali
/// pakai semua terhitung. Ctrl+9 selalu tab terakhir berapa pun
/// jumlahnya; Ctrl+1..8 di luar jumlah tab diam (None), tidak
/// melompat ke tab terakhir sebagai pengganti.
pub fn tab_index_for_digit(digit: u32, tab_count: usize) -> Option<usize> {
    if tab_count == 0 || !(1..=9).contains(&digit) {
        return None;
    }
    if digit == 9 {
        return Some(tab_count - 1);
    }
    let index = (digit - 1) as usize;
    (index < tab_count).then_some(index)
}

pub fn can_reopen_tab(kind: &str, url: &str) -> bool {
    kind == "normal" && url != HOME_URL
}

/// Tab yang boleh dimuat ulang (Ctrl+R/F5, hard reload
/// Ctrl+Shift+R/Ctrl+F5): hanya tab aktif yang webview-nya
/// memang hidup dan bukan beranda native, jadi beranda tidak
/// pernah membuat WebView2 baru dan tab tidur latar tidak
/// dibangunkan diam-diam (Athena/Bragi). Privat dan sekali
/// pakai boleh, riwayatnya tetap tidak ditulis.
pub fn can_reload_tab(url: &str, has_view: bool) -> bool {
    has_view && url != HOME_URL && !url.is_empty()
}

/// Tab yang boleh dihentikan muatannya (Esc/menu, Athena/
/// Hoenir/Hermod 27 Des 13.01): sama batas reload, hanya
/// tab aktif yang webview-nya hidup dan bukan beranda, jadi
/// beranda tidak membuat WebView2 baru dan tab tidur latar
/// tidak dibangunkan. Stop tidak mengubah url/judul dan
/// tidak dicatat riwayat; unduhan berkas eksplisit yang
/// sudah jalan tidak ikut dibatalkan (Hermod).
pub fn can_stop_tab(url: &str, has_view: bool) -> bool {
    can_reload_tab(url, has_view)
}

/// Pintasan riwayat Alt+Left/Alt+Right (Athena/Hel/Skadi):
/// modifier harus persis Alt saja. Ctrl+Alt (termasuk AltGr,
/// yang di Windows terbaca Ctrl+Alt) dan Alt+Shift tidak
/// menavigasi. Di editor teks (kolom alamat, ganti nama grup,
/// kolom cari, kolom teks halaman) Alt+panah tetap gerakan
/// kursor per kata, bukan navigasi, jadi di sini ditolak.
/// key huruf kecil gaya KeyboardEvent.key ("arrowleft").
pub fn history_nav_shortcut(
    key: &str,
    alt: bool,
    ctrl: bool,
    shift: bool,
    meta: bool,
    in_text_editor: bool,
) -> Option<&'static str> {
    if in_text_editor || !alt || ctrl || shift || meta {
        return None;
    }
    match key {
        "arrowleft" => Some("back"),
        "arrowright" => Some("forward"),
        _ => None,
    }
}

/// Tab yang boleh mundur/maju riwayat (Alt+Left/Alt+Right dan
/// tombol toolbar, jalur yang sama): hanya tab aktif yang
/// webview-nya hidup dan bukan beranda native, jadi beranda
/// diam tanpa membuat WebView2 baru dan tab tidur latar tidak
/// dibangunkan. Di ujung riwayat go_back/go_forward gagal
/// diam-diam. Privat dan sekali pakai bergerak di riwayatnya
/// sendiri, tidak ditulis ke sesi/riwayat.
pub fn can_history_nav_tab(url: &str, has_view: bool) -> bool {
    can_reload_tab(url, has_view)
}

/// Alamat yang boleh disalin ke clipboard (Ctrl+Shift+C/menu,
/// Athena/Set): hanya URL committed http/https/file, persis
/// apa adanya kecuali kata sandi di userinfo yang tidak
/// pernah ikut tersalin (khonsu: clipboard bisa dibaca
/// aplikasi lain dan riwayat clipboard); nama pengguna
/// yang memang tampil di bilah alamat dipertahankan.
/// Beranda native, about:blank, dan URL internal lain
/// (hampa:, about:, data:, javascript:, dst) menghasilkan
/// None, jadi clipboard lama tidak ditimpa. Jenis tab
/// tidak diperiksa di sini: tab privat dan sekali pakai
/// boleh disalin karena tindakan sadar user, dan salin
/// sendiri tidak menulis URL ke riwayat, sesi, atau log.
pub fn copyable_address(url: &str) -> Option<String> {
    let ada_isi = (url.starts_with("http://") && url.len() > "http://".len())
        || (url.starts_with("https://") && url.len() > "https://".len())
        || (url.starts_with("file:") && url.len() > "file:".len());
    ada_isi.then(|| strip_url_password(url).into_owned())
}

/// Batas judul pada salinan judul+alamat, dalam char.
/// Judul lebih panjang dipotong dan diakhiri … supaya
/// penerima tahu judulnya tidak utuh; alamat tidak pernah
/// dipotong.
pub const COPY_TITLE_MAX_CHARS: usize = 300;

/// Judul bersih buat salinan judul+alamat (menu, tanpa
/// shortcut): karakter kontrol dan baris baru diratakan
/// jadi spasi, spasi beruntun dirapatkan, ujung dipangkas,
/// dan karakter pengarah teks tersembunyi (bidi) dibuang
/// supaya judul tidak bisa menyisipkan baris alamat palsu
/// atau menipu arah bacaan. Emoji dan teks RTL dipertahankan
/// apa adanya. Hasil kosong berarti tidak ada judul yang
/// layak disalin.
pub fn clean_copy_title(title: &str) -> String {
    clean_copy_title_capped(title, COPY_TITLE_MAX_CHARS)
}

/// Inti pembersih judul salinan dengan batas char yang
/// bisa dipilih pemanggil: menu salin tunggal memakai
/// COPY_TITLE_MAX_CHARS, daftar semua tab memakai batas
/// lebih pendek supaya payload daftar tetap ramping.
/// Aturan bersihnya persis sama, hanya batas potongnya
/// beda.
fn clean_copy_title_capped(title: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for c in title.chars() {
        // Pengarah teks tersembunyi dibuang, bukan jadi spasi:
        // LRM/RLM/ALM, embedding/override bidi, isolate bidi,
        // dan BOM. ZWJ (U+200D) dipertahankan buat emoji gabungan.
        if matches!(
            c,
            '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}' | '\u{feff}'
        ) {
            continue;
        }
        if c.is_control() || c.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(c);
    }
    if out.chars().count() <= max_chars {
        return out;
    }
    // Potong ke batas char, mundur dari tengah rangkaian
    // emoji/tanda gabung supaya tidak membelahnya, lalu
    // akhiri … sebagai tanda jujur judul dipotong.
    let chars: Vec<char> = out.chars().collect();
    let mut cut = max_chars - 1;
    while cut > 0 {
        let next = chars[cut];
        let prev = chars[cut - 1];
        let joins_next = matches!(next, '\u{200d}' | '\u{fe0e}' | '\u{fe0f}'
            | '\u{1f3fb}'..='\u{1f3ff}' | '\u{0300}'..='\u{036f}');
        if joins_next || prev == '\u{200d}' {
            cut -= 1;
        } else {
            break;
        }
    }
    let mut truncated: String = chars[..cut].iter().collect();
    while truncated.ends_with(' ') {
        truncated.pop();
    }
    truncated.push('…');
    truncated
}

/// Teks salinan menu "Salin judul dan alamat": dua baris,
/// judul bersih lalu alamat apa adanya termasuk
/// query/fragment (klik eksplisit user), kecuali kata
/// sandi userinfo yang tidak pernah ikut tersalin. Judul
/// kosong/spasi saja menghasilkan alamat saja satu baris,
/// tanpa teks pengganti. Alamat yang tidak boleh disalin
/// (copyable_address None: beranda, about:, data:,
/// javascript:, internal lain) menghasilkan None, jadi
/// clipboard lama tidak ditimpa.
pub fn copy_title_address_text(title: &str, url: &str) -> Option<String> {
    let address = copyable_address(url)?;
    let title = clean_copy_title(title);
    if title.is_empty() {
        Some(address.to_string())
    } else {
        Some(format!("{title}\n{address}"))
    }
}

/// Keadaan menu "Salin judul dan alamat" tab aktif:
/// "ok" bila alamatnya boleh disalin (termasuk tab tidur
/// dan tab privat/sekali pakai, dari judul+alamat di
/// memori tab tanpa membangunkan), "home" buat beranda
/// native, "invalid" buat about:/data:/javascript:/internal
/// lain. Selain ok item menu nonaktif berlabel alasannya.
pub fn copy_title_address_state(url: &str) -> &'static str {
    if url == HOME_URL {
        "home"
    } else if copyable_address(url).is_some() {
        "ok"
    } else {
        "invalid"
    }
}

/// Host video/sosial yang dikenal memakai parameter `si`
/// dan `feature` sebagai penanda berbagi/pelacak (freya):
/// hanya di host ini (termasuk subdomainnya) kedua nama
/// itu dibuang. Di host lain `si`/`feature` bisa berarti
/// isi halaman yang sah, jadi dipertahankan.
const CLEAN_ADDRESS_SHARE_HOSTS: &[&str] = &[
    "youtube.com",
    "youtu.be",
    "instagram.com",
    "facebook.com",
    "fb.watch",
    "x.com",
    "twitter.com",
    "tiktok.com",
    "spotify.com",
    "twitch.tv",
    "vimeo.com",
    "soundcloud.com",
];

/// Host mentah dari URL http/https: sesudah "://", sebelum
/// '/', '?', atau '#', tanpa userinfo dan port, huruf
/// kecil, titik ujung dibuang. None bila bukan http/https
/// atau host kosong. String mentah saja, tanpa decode.
fn clean_address_host(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))?;
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
    // IPv6 literal [..]:port: host di dalam kurung.
    let host = if let Some(end) = host_port.find(']') {
        &host_port[..=end]
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

/// Decode persen tepat satu kali khusus nama parameter
/// (urd, hermod): %XX heksadesimal jadi byte-nya, persen
/// tidak valid dipertahankan apa adanya, hasil huruf kecil
/// ASCII. Nilai dan segmen yang dipertahankan tidak pernah
/// di-decode atau di-encode ulang, dan decode ganda dilarang
/// (utm%255Fsource sesudah satu decode utm%5Fsource, tidak
/// cocok, dipertahankan).
fn decode_param_name_once(name: &str) -> Vec<u8> {
    let bytes = name.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| -> Option<u8> {
            match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                b'A'..=b'F' => Some(b - b'A' + 10),
                _ => None,
            }
        };
        let decoded = if bytes[i] == b'%' && i + 2 < bytes.len() {
            match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                (Some(hi), Some(lo)) => Some(hi * 16 + lo),
                _ => None,
            }
        } else {
            None
        };
        if let Some(byte) = decoded {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out.make_ascii_lowercase();
    out
}

/// Nama ter-decode ini penanda pelacak yang dikenal?
/// utm_* berawalan dengan akhiran sesudah garis bawah
/// (hermod); nama klik iklan/sosial khas vendor persis
/// (freya); hsa_/matomo_/piwik_ hanya sufiks vendor yang
/// dikenal (sif), bukan awalan bebas, dan pk_ juga hanya
/// dua nama persis karena pk_id/pk_token rawan tabrakan
/// parameter aplikasi. Nama berisiko fungsional tidak
/// dibuang: _ga/_gl (sesi lintas domain), igsh (hanya
/// bermakna di host asalnya), s_cid/id/ref (terlalu
/// generik). si/feature hanya di host video/sosial dikenal.
fn is_tracking_name(name: &[u8], share_host: bool) -> bool {
    (name.len() > 4 && name.starts_with(b"utm_"))
        || matches!(
            name,
            b"fbclid"
                | b"gclid"
                | b"msclkid"
                | b"mc_eid"
                | b"igshid"
                | b"dclid"
                | b"twclid"
                | b"yclid"
                | b"ttclid"
                | b"li_fat_id"
                | b"mc_cid"
                | b"gad_source"
                | b"srsltid"
                | b"mkt_tok"
                | b"vero_id"
                | b"wickedid"
                | b"rb_clickid"
                | b"pk_campaign"
                | b"pk_kwd"
                | b"hsa_acc"
                | b"hsa_cam"
                | b"hsa_grp"
                | b"hsa_ad"
                | b"hsa_src"
                | b"hsa_tgt"
                | b"hsa_kw"
                | b"hsa_mt"
                | b"hsa_net"
                | b"hsa_ver"
                | b"matomo_campaign"
                | b"matomo_kwd"
                | b"matomo_source"
                | b"matomo_medium"
                | b"matomo_content"
                | b"piwik_campaign"
                | b"piwik_kwd"
        )
        || (share_host && matches!(name, b"si" | b"feature"))
}

/// Segmen query/fragment ini parameter pelacak? Nama mentah
/// sebelum '=' harfiah pertama di-decode persen tepat satu
/// kali lalu dicocokkan utuh tanpa peka huruf besar/kecil
/// (urd, hermod), jadi utm%5Fsource dikenali. Bentuk yang
/// nama ter-decode-nya diawali pelacak dikenal + '=' (mis.
/// dclid%3Dabc atau dclid%3D=abc) ikut dibuang karena
/// sebagian server men-decode ulang lalu memisah di situ;
/// nama sah berbentuk begitu langka.
fn is_tracking_param(raw_name: &str, share_host: bool) -> bool {
    let name = decode_param_name_once(raw_name);
    if is_tracking_name(&name, share_host) {
        return true;
    }
    match name.iter().position(|&b| b == b'=') {
        Some(eq) => is_tracking_name(&name[..eq], share_host),
        None => false,
    }
}

/// Bersihkan daftar segmen '&' query atau fragment
/// query-like: segmen pelacak dibuang (termasuk berulang,
/// bernilai kosong, tanpa '='), segmen lain dipertahankan
/// persis urutan dan encoding mentahnya. Mengembalikan
/// segmen tersisa dan jumlah yang dibuang.
fn clean_param_segments<'a>(segments: &'a str, share_host: bool) -> (Vec<&'a str>, usize) {
    let mut kept: Vec<&str> = Vec::new();
    let mut removed = 0usize;
    for segment in segments.split('&') {
        let name = segment.split('=').next().unwrap_or("");
        if is_tracking_param(name, share_host) {
            removed += 1;
        } else {
            kept.push(segment);
        }
    }
    (kept, removed)
}

/// Fragment ini berbentuk query (surtur)? Hanya fragment
/// seperti "utm_source=x&bagian=2": tidak diawali '/', tidak
/// mengandung '?', dan segmen pertamanya nama=nilai dengan
/// nama berisi huruf/angka/'_'/'-'/'.'/'%' saja. Fragment
/// rute SPA "#/rute?..." dan fragment biasa "#komentar"
/// bukan query-like dan tidak pernah disentuh.
fn fragment_is_query_like(fragment: &str) -> bool {
    if fragment.starts_with('/') || fragment.contains('?') {
        return false;
    }
    let first = fragment.split('&').next().unwrap_or("");
    let Some(eq) = first.find('=') else {
        return false;
    };
    let name = &first[..eq];
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'%'))
}

/// Alamat bersih buat menu "Salin alamat bersih", tautan
/// Markdown, dan QR: satu inti dan satu daftar pelacak
/// yang sama persis buat semua menu (forseti), URL
/// http/https tab aktif tanpa parameter pelacak, beserta
/// jumlah parameter yang dibuang. Kerja di string mentah
/// (hermod): query dipisah '&', nama dikenali sebelum '='
/// harfiah pertama sesudah decode persen tepat satu kali
/// khusus nama (urd), segmen lain dipertahankan persis
/// urutan dan encoding-nya (persen, plus, nilai kosong,
/// nama berulang, segmen kosong), tidak pernah
/// decode-encode ulang. Fragment query-like
/// "#utm_source=x&bagian=2" dibersihkan kunci pelacaknya
/// saja, fragment rute SPA "#/rute?..." dan fragment biasa
/// dipertahankan persis (surtur); URL tanpa parameter
/// disalin apa adanya tanpa menambah '?', dan bila semua
/// parameter dibuang tidak ada '?' atau '#' menggantung.
/// Selain http/https (beranda, file:, data:, blob:,
/// mailto:, internal lain) hasilnya None, clipboard lama
/// tidak ditimpa (forseti). Murni memori: pemanggil hanya
/// menulis hasil sekali ke clipboard/QR, tanpa jejak
/// disk/log (skadi), nol proses/renderer/fetch baru.
pub fn clean_address(url: &str) -> Option<(String, usize)> {
    let host = clean_address_host(url)?;
    let share_host = CLEAN_ADDRESS_SHARE_HOSTS
        .iter()
        .any(|known| host == *known || host.ends_with(&format!(".{known}")));
    let (before_fragment, fragment) = match url.find('#') {
        Some(i) => (&url[..i], Some(&url[i + 1..])),
        None => (url, None),
    };
    let (base, query) = match before_fragment.find('?') {
        Some(q) => (&before_fragment[..q], Some(&before_fragment[q + 1..])),
        None => (before_fragment, None),
    };
    let mut removed = 0usize;
    let clean_query = query.map(|query| {
        let (kept, gone) = clean_param_segments(query, share_host);
        removed += gone;
        kept
    });
    let clean_fragment = fragment.map(|fragment| {
        if fragment_is_query_like(fragment) {
            let (kept, gone) = clean_param_segments(fragment, share_host);
            removed += gone;
            kept
        } else {
            vec![fragment]
        }
    });
    if removed == 0 {
        // Salinan bersih dan QR adalah permukaan berbagi:
        // seluruh userinfo dibuang, bukan hanya kata sandi
        // (khonsu), sama seperti tautan Markdown.
        return Some((strip_address_userinfo(url), 0));
    }
    let mut out = base.to_string();
    if let Some(kept) = clean_query.filter(|kept| kept.iter().any(|segment| !segment.is_empty())) {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(kept) =
        clean_fragment.filter(|kept| kept.iter().any(|segment| !segment.is_empty()))
    {
        out.push('#');
        out.push_str(&kept.join("&"));
    }
    Some((strip_address_userinfo(&out), removed))
}

/// Keadaan menu "Salin alamat bersih" tab aktif: "ok"
/// hanya http/https, "home" buat beranda native,
/// "invalid" buat file:/data:/blob:/mailto:/internal lain.
/// Selain ok item menu nonaktif berlabel alasannya.
pub fn clean_address_state(url: &str) -> &'static str {
    if url == HOME_URL {
        "home"
    } else if clean_address_host(url).is_some() {
        "ok"
    } else {
        "invalid"
    }
}

/// Toast sesudah menyalin alamat bersih (frigg): menyebut
/// jumlah parameter pelacak yang dibuang, atau jujur
/// bilang tidak ada yang dibuang bila alamat sudah bersih.
pub fn clean_address_toast(removed: usize, en: bool) -> String {
    match (en, removed) {
        (true, 0) => "Address copied, no tracking parameters".into(),
        (false, 0) => "Alamat tersalin, tidak ada parameter pelacak".into(),
        (true, 1) => "Clean address copied, 1 tracking parameter removed".into(),
        (false, 1) => "Alamat bersih tersalin, 1 parameter pelacak dibuang".into(),
        (true, n) => format!("Clean address copied, {n} tracking parameters removed"),
        (false, n) => format!("Alamat bersih tersalin, {n} parameter pelacak dibuang"),
    }
}

/// Buang userinfo (nama pengguna dan kata sandi) dari
/// alamat http/https supaya salinan bersih, QR, dan tautan
/// Markdown yang dibagikan tidak ikut membocorkan
/// kredensial (hermod, sigyn, khonsu).
/// Bagian lain alamat tidak disentuh sama sekali.
fn strip_address_userinfo(url: &str) -> String {
    let Some(scheme_end) = url.find("://") else {
        return url.to_string();
    };
    let rest = &url[scheme_end + 3..];
    let authority_len = rest
        .find(['/', '?', '#'])
        .unwrap_or(rest.len());
    let authority = &rest[..authority_len];
    match authority.rfind('@') {
        Some(at) => format!(
            "{}://{}",
            &url[..scheme_end],
            &rest[at + 1..]
        ),
        None => url.to_string(),
    }
}

/// Escape teks tautan Markdown: backslash di-escape lebih
/// dulu, lalu kurung siku, supaya judul tidak menutup teks
/// tautan lebih awal atau mengubah arti escape berikutnya
/// (sif, freya, forseti).
fn escape_markdown_link_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '[' | ']') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Tujuan tautan Markdown dari alamat bersih: bentuk biasa
/// apa adanya, kecuali alamat mengandung spasi, kurung,
/// kurung sudut, atau backslash yang bisa merusak tujuan
/// biasa; saat itu tujuan dibungkus `<...>` (sif, freya)
/// dengan backslash dan kurung sudut di-escape di dalamnya.
/// Persen encoding yang sah dipertahankan apa adanya, tidak
/// di-escape ulang (freya). Karakter kontrol tidak boleh
/// memecah format satu baris, jadi di-persen-encode.
fn markdown_link_destination(address: &str) -> String {
    let needs_angle = address
        .chars()
        .any(|c| matches!(c, ' ' | '(' | ')' | '<' | '>' | '\\') || c.is_control());
    if !needs_angle {
        return address.to_string();
    }
    let mut out = String::with_capacity(address.len() + 2);
    out.push('<');
    for c in address.chars() {
        if c.is_control() {
            for byte in c.to_string().as_bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
            continue;
        }
        if matches!(c, '\\' | '<' | '>') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('>');
    out
}

/// Teks salinan menu "Salin tautan Markdown bersih": satu tautan
/// Markdown `[judul](alamat bersih)` dari judul dan alamat
/// tab aktif. Alamat bersih memakai inti clean_address yang
/// sama dengan menu salin alamat bersih (parameter pelacak
/// yang dikenal dibuang, parameter lain/urutan/encoding
/// dan fragment bukan query-like dipertahankan; tidak
/// diklaim semua pelacak
/// hilang), lalu userinfo dibuang supaya kredensial tidak
/// ikut terbagikan. Judul dibersihkan clean_copy_title yang
/// sama (baris baru/tab/kontrol diratakan jadi spasi,
/// spasi beruntun dirapatkan, bidi tersembunyi dibuang),
/// lalu kurung siku dan backslash di-escape. Judul kosong
/// sesudah dibersihkan memakai nama host sebagai teks
/// tautan (sif, urd, forseti), bukan alamat penuh yang
/// panjang dan berulang. Hanya http/https berhost; beranda,
/// file:, data:, blob:, javascript:, dan internal lain
/// hasilnya None, clipboard lama tidak ditimpa (urd).
/// Murni memori: pemanggil hanya menulis hasil sekali ke
/// clipboard sistem atas klik eksplisit, tanpa jejak
/// riwayat, sesi, log, atau disk (surtur).
pub fn markdown_link_text(title: &str, url: &str) -> Option<String> {
    markdown_link_text_capped(title, url, COPY_TITLE_MAX_CHARS)
}

/// Inti tautan Markdown satu tab dengan batas judul yang
/// bisa dipilih pemanggil: menu tunggal memakai batas
/// judul salinan biasa, daftar semua tab memakai batas
/// lebih pendek. Alamat bersih, userinfo, escape, dan
/// pengganti judul kosong persis sama di keduanya.
fn markdown_link_text_capped(title: &str, url: &str, title_max_chars: usize) -> Option<String> {
    let (clean, _) = clean_address(url)?;
    let address = strip_address_userinfo(&clean);
    let title = clean_copy_title_capped(title, title_max_chars);
    let text = if title.is_empty() {
        clean_address_host(url).unwrap_or_else(|| address.clone())
    } else {
        title
    };
    Some(format!(
        "[{}]({})",
        escape_markdown_link_text(&text),
        markdown_link_destination(&address)
    ))
}

/// Keadaan menu "Salin tautan Markdown bersih" tab aktif: sama
/// persis dengan menu salin alamat bersih, "ok" hanya
/// http/https, "home" beranda native, "invalid" skema
/// lain. Tab tidur dinilai dari alamat di memori tanpa
/// dibangunkan; tab privat dan sekali pakai yang alamatnya
/// sah tetap ok (urd, surtur).
pub fn markdown_link_state(url: &str) -> &'static str {
    clean_address_state(url)
}

/// Label menu salin tautan Markdown (forseti): polos bila
/// boleh, beralasan jujur (dan nonaktif) bila beranda atau
/// bukan alamat web. Tanpa shortcut keyboard, menu saja.
pub fn markdown_link_label(state: &str, en: bool) -> &'static str {
    match (en, state) {
        (true, "ok") => "Copy clean Markdown link",
        (false, "ok") => "Salin tautan Markdown bersih",
        (true, "home") => "Copy clean Markdown link (home page has no web address)",
        (false, "home") => "Salin tautan Markdown bersih (beranda tidak punya alamat web)",
        (true, _) => "Copy clean Markdown link (only web addresses can be copied)",
        (false, _) => "Salin tautan Markdown bersih (hanya alamat web yang bisa disalin)",
    }
}

/// Toast sesudah menyalin tautan Markdown (forseti):
/// mengonfirmasi judul dan alamat bersih tersalin tanpa
/// menampilkan judul atau alamat aslinya, jadi judul tab
/// privat tidak bocor ke layar. Judul kosong yang diganti
/// nama host disebut jujur sebagai alamat saja.
pub fn markdown_link_toast(title_included: bool, en: bool) -> &'static str {
    match (en, title_included) {
        (true, true) => "Title and clean address copied as Markdown",
        (false, true) => "Judul dan alamat bersih tersalin sebagai Markdown",
        (true, false) => "Clean address copied as Markdown",
        (false, false) => "Alamat bersih tersalin sebagai Markdown",
    }
}

/// Toast kegagalan salin tautan Markdown: jujur gagal,
/// tanpa memuat judul/alamat dan tanpa salinan cadangan
/// ke berkas apa pun (surtur, skadi).
pub fn markdown_link_failure_toast(en: bool) -> &'static str {
    if en {
        "Failed to copy Markdown link"
    } else {
        "Gagal menyalin tautan Markdown"
    }
}

/// Batas menu "Salin semua tautan tab sebagai Markdown":
/// maks 200 tab web sekali salin, judul per tab maks 160
/// char sesudah dibersihkan (lebih pendek dari batas 300
/// menu salin tunggal, supaya daftar panjang tetap
/// ramping), dan payload Markdown utuh maks 512 KiB.
/// Melewati batas mana pun penyalinan ditolak utuh, tidak
/// pernah salinan parsial (idun).
pub const COPY_ALL_MARKDOWN_MAX_TABS: usize = 200;
pub const COPY_ALL_MARKDOWN_TITLE_MAX_CHARS: usize = 160;
pub const COPY_ALL_MARKDOWN_MAX_BYTES: usize = 512 * 1024;

/// Satu tab sebagai masukan daftar Markdown semua tab:
/// jenis ("normal"/"private"/"sekali-pakai"), judul, dan
/// alamat committed dari memori tab. Urutan slice adalah
/// urutan tampil kiri ke kanan, termasuk tab tersemat di
/// posisinya dan anggota grup terlipat di posisi grupnya;
/// pemanggil tidak mengurutkan ulang apa pun (bixia,
/// baldur).
pub struct MarkdownTabRef<'a> {
    pub kind: &'a str,
    pub title: &'a str,
    pub url: &'a str,
}

/// Tab ini ikut daftar Markdown semua tab? Hanya tab
/// normal beralamat http/https berhost (pangu): tab
/// privat dan sekali pakai dilewati seluruhnya supaya
/// judul dan alamatnya tidak masuk clipboard, begitu
/// juga beranda native dan halaman internal/non-web.
/// Tab tersemat, tidur, dan grup terlipat tidak dibedakan
/// di sini; yang dinilai hanya jenis dan alamat di
/// memori, jadi tab tidur tidak perlu dibangunkan.
pub fn all_tabs_markdown_eligible(kind: &str, url: &str) -> bool {
    kind == "normal" && clean_address_host(url).is_some()
}

/// Hasil daftar Markdown semua tab yang siap ditulis
/// sekali ke clipboard: teks daftar "- [judul](alamat
/// bersih)" per baris, jumlah tersalin, dan jumlah tab
/// yang dilewati (digabung tanpa rincian kategori,
/// supaya keberadaan tab privat tidak bocor; pangu,
/// fengbo).
pub struct AllTabsMarkdown {
    pub text: String,
    pub copied: usize,
    pub skipped: usize,
}

/// Alasan daftar Markdown semua tab tidak dibuat; pada
/// semua kasus clipboard lama tidak diubah pemanggil.
#[derive(Debug, PartialEq, Eq)]
pub enum AllTabsMarkdownError {
    /// Tidak ada tab web normal yang bisa disalin.
    NoWebTabs { skipped: usize },
    /// Tab web normal melewati batas sekali salin.
    TooManyTabs { eligible: usize, skipped: usize },
    /// Payload Markdown melewati batas byte.
    PayloadTooLarge { eligible: usize, skipped: usize },
}

/// Teks daftar menu "Salin semua tautan tab sebagai
/// Markdown": satu baris "- [judul](alamat bersih)" per
/// tab normal http/https, persis urutan tampil masukan.
/// Alamat bersih dan escape judul memakai inti yang sama
/// persis dengan menu salin tautan Markdown tunggal
/// (parameter pelacak dikenal dibuang, userinfo dibuang,
/// parameter lain/urutan/encoding dan fragment bukan
/// query-like dipertahankan;
/// bastet), hanya batas judulnya 160 char. Alamat sama
/// yang muncul di beberapa tab dipertahankan semuanya,
/// tidak dideduplikasi, karena judul dan konteks tabnya
/// bisa beda (baldur). Judul kosong memakai nama host
/// seperti menu tunggal (bixia). Tab privat/sekali
/// pakai, beranda, dan alamat non-web dilewati dan hanya
/// dihitung jumlahnya. Nol tab web, lebih dari 200 tab
/// web, atau payload lebih dari 512 KiB menghasilkan
/// Err dan tidak ada teks parsial (idun, fengbo). Murni
/// memori: tidak membangunkan tab tidur, tidak membuat
/// proses/renderer/fetch, pemanggil menulis hasil sekali
/// ke clipboard lokal (eir).
pub fn all_tabs_markdown_text(
    tabs: &[MarkdownTabRef],
) -> Result<AllTabsMarkdown, AllTabsMarkdownError> {
    let eligible = tabs
        .iter()
        .filter(|tab| all_tabs_markdown_eligible(tab.kind, tab.url))
        .count();
    let skipped = tabs.len() - eligible;
    if eligible == 0 {
        return Err(AllTabsMarkdownError::NoWebTabs { skipped });
    }
    if eligible > COPY_ALL_MARKDOWN_MAX_TABS {
        return Err(AllTabsMarkdownError::TooManyTabs { eligible, skipped });
    }
    let mut lines: Vec<String> = Vec::with_capacity(eligible);
    let mut bytes = 0usize;
    for tab in tabs {
        if !all_tabs_markdown_eligible(tab.kind, tab.url) {
            continue;
        }
        // Layak berarti http/https berhost, jadi inti
        // tautan tunggal selalu menghasilkan teks.
        let Some(link) = markdown_link_text_capped(
            tab.title,
            tab.url,
            COPY_ALL_MARKDOWN_TITLE_MAX_CHARS,
        ) else {
            continue;
        };
        bytes += link.len() + 2 + usize::from(!lines.is_empty());
        if bytes > COPY_ALL_MARKDOWN_MAX_BYTES {
            return Err(AllTabsMarkdownError::PayloadTooLarge { eligible, skipped });
        }
        lines.push(format!("- {link}"));
    }
    Ok(AllTabsMarkdown {
        copied: lines.len(),
        skipped,
        text: lines.join("\n"),
    })
}

/// Keadaan menu "Salin semua tautan tab sebagai
/// Markdown" dari jumlah tab web normal yang layak:
/// "ok" bila 1..=200, "empty" bila tidak ada tab web
/// yang bisa disalin, "toomany" bila melewati batas.
/// Selain ok item menu nonaktif berlabel alasannya,
/// jadi clipboard tidak tertimpa hasil kosong atau
/// daftar raksasa (fengbo, idun).
pub fn all_tabs_markdown_state(eligible: usize) -> &'static str {
    if eligible == 0 {
        "empty"
    } else if eligible > COPY_ALL_MARKDOWN_MAX_TABS {
        "toomany"
    } else {
        "ok"
    }
}

/// Label menu salin semua tautan Markdown mengikuti
/// bahasa UI (fengbo): polos bila boleh, beralasan jujur
/// (dan nonaktif) bila tidak ada tab web atau tab web
/// melewati batas. Tanpa shortcut keyboard, menu saja.
pub fn all_tabs_markdown_label(state: &str, en: bool) -> &'static str {
    match (en, state) {
        (true, "ok") => "Copy all tab links as Markdown",
        (false, "ok") => "Salin semua tautan tab sebagai Markdown",
        (true, "toomany") => "Copy all tab links as Markdown (maximum 200 tabs)",
        (false, "toomany") => "Salin semua tautan tab sebagai Markdown (maksimal 200 tab)",
        (true, _) => "Copy all tab links as Markdown (no web tabs to copy)",
        (false, _) => {
            "Salin semua tautan tab sebagai Markdown (tidak ada tab web yang bisa disalin)"
        }
    }
}

/// Toast sesudah menyalin semua tautan Markdown
/// (fengbo): menyebut jumlah tersalin dan, bila ada,
/// jumlah dilewati digabung tanpa rincian kategori,
/// judul, atau alamat, supaya tab privat tidak bocor
/// (pangu). Bagian dilewati disembunyikan bila nol;
/// bahasa Inggris memakai bentuk tunggal untuk 1.
pub fn all_tabs_markdown_toast(copied: usize, skipped: usize, en: bool) -> String {
    match (en, copied, skipped) {
        (true, 1, 0) => "1 link copied".into(),
        (true, 1, s) => format!("1 link copied, {s} skipped"),
        (true, n, 0) => format!("{n} links copied"),
        (true, n, s) => format!("{n} links copied, {s} skipped"),
        (false, n, 0) => format!("{n} tautan tersalin"),
        (false, n, s) => format!("{n} tautan tersalin, {s} dilewati"),
    }
}

/// Toast bila tidak ada tautan yang tersalin (pangu):
/// clipboard tidak diubah, yang disebut hanya jumlah
/// tab yang dilewati digabung.
pub fn all_tabs_markdown_empty_toast(skipped: usize, en: bool) -> String {
    if en {
        format!("No links copied, {skipped} skipped")
    } else {
        format!("Tidak ada tautan yang disalin, {skipped} tab dilewati")
    }
}

/// Toast penolakan batas salin semua tautan (idun):
/// jujur ditolak utuh, tidak ada salinan parsial dan
/// clipboard lama tidak diubah.
pub fn all_tabs_markdown_limit_toast(error: &AllTabsMarkdownError, en: bool) -> String {
    match (error, en) {
        (AllTabsMarkdownError::TooManyTabs { eligible, .. }, true) => format!(
            "Too many web tabs ({eligible}), maximum {COPY_ALL_MARKDOWN_MAX_TABS}; nothing copied"
        ),
        (AllTabsMarkdownError::TooManyTabs { eligible, .. }, false) => format!(
            "Terlalu banyak tab web ({eligible}), maksimal {COPY_ALL_MARKDOWN_MAX_TABS}; tidak ada yang disalin"
        ),
        (AllTabsMarkdownError::PayloadTooLarge { .. }, true) => {
            "Link list is too large (maximum 512 KiB); nothing copied".into()
        }
        (AllTabsMarkdownError::PayloadTooLarge { .. }, false) => {
            "Daftar tautan terlalu besar (maksimal 512 KiB); tidak ada yang disalin".into()
        }
        (AllTabsMarkdownError::NoWebTabs { skipped }, _) => {
            all_tabs_markdown_empty_toast(*skipped, en)
        }
    }
}

/// Toast kegagalan clipboard salin semua tautan: jujur
/// gagal tanpa menyebut jumlah sukses, judul, atau
/// alamat, dan tanpa salinan cadangan ke berkas
/// (fengbo, idun).
pub fn all_tabs_markdown_failure_toast(en: bool) -> &'static str {
    if en {
        "Failed to copy all tab links as Markdown"
    } else {
        "Gagal menyalin semua tautan tab sebagai Markdown"
    }
}

/// Batas alamat QR: bentuk ternormalisasi sesudah alamat
/// bersih terbatas maks 700 byte (pangu). Versi QR maks 20
/// koreksi error M; kapasitas byte versi 20-M sebenarnya
/// 666 byte, jadi alamat 667-700 byte tetap ditolak jujur
/// sebagai terlalu panjang, tidak pernah QR terpotong.
pub const QR_ADDRESS_MAX_BYTES: usize = 700;
pub const QR_MAX_VERSION: u8 = 20;

/// Hasil encoder QR lokal: modul hitam/putih tanpa quiet
/// zone (panel yang menambah 4 modul putih di sekeliling).
/// Hidup di memori saja selama panel terbuka (hel).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrCode {
    pub version: u8,
    pub size: usize,
    modules: Vec<bool>,
}

impl QrCode {
    pub fn is_dark(&self, x: usize, y: usize) -> bool {
        x < self.size && y < self.size && self.modules[y * self.size + x]
    }
}

/// Alamat yang masuk QR: alamat bersih yang sama persis
/// dengan menu salin alamat bersih dan Markdown (forseti),
/// satu inti clean_address dan satu daftar pelacak buat
/// semua menu, tanpa batas khusus QR. Hanya http/https
/// berhost; selain itu None.
pub fn qr_address(url: &str) -> Option<String> {
    clean_address(url).map(|(clean, _)| clean)
}

/// Keadaan menu QR tab aktif: "ok" hanya http/https yang
/// alamat bersihnya muat, "home" beranda native, "toolong"
/// alamat bersih lewat batas byte/kapasitas versi 20-M,
/// "invalid" skema lain. Tab privat dan sekali pakai
/// boleh (hel): klik eksplisit, hasil hanya bitmap memori
/// panel. Tab tidur dinilai dari alamat tersimpan, tidak
/// dibangunkan (uzume).
pub fn qr_menu_state(url: &str, kind: &str) -> &'static str {
    if !matches!(kind, "normal" | "private" | "sekali-pakai") {
        return "invalid";
    }
    if url == HOME_URL {
        return "home";
    }
    match qr_address(url) {
        None => "invalid",
        Some(clean) if clean.len() > QR_ADDRESS_MAX_BYTES => "toolong",
        Some(clean) if clean.len() > qr_byte_capacity(QR_MAX_VERSION) => "toolong",
        Some(_) => "ok",
    }
}

/// Label menu QR: polos bila boleh, beralasan jujur (dan
/// nonaktif) bila beranda, alamat terlalu panjang, atau
/// bukan alamat web. Tanpa shortcut keyboard, menu saja.
pub fn qr_menu_label(state: &str, en: bool) -> &'static str {
    match (en, state) {
        (true, "ok") => "Show QR code for this tab's address",
        (false, "ok") => "Tampilkan kode QR alamat tab ini",
        (true, "home") => {
            "Show QR code for this tab's address (home page has no web address)"
        }
        (false, "home") => {
            "Tampilkan kode QR alamat tab ini (beranda tidak punya alamat web)"
        }
        (true, "toolong") => {
            "Show QR code for this tab's address (address is too long for a QR code)"
        }
        (false, "toolong") => {
            "Tampilkan kode QR alamat tab ini (alamat terlalu panjang buat kode QR)"
        }
        (true, _) => {
            "Show QR code for this tab's address (only web addresses can be shown)"
        }
        (false, _) => {
            "Tampilkan kode QR alamat tab ini (hanya alamat web yang bisa ditampilkan)"
        }
    }
}

/// Peringatan panel QR: siapa pun di sekitar bisa memindai
/// kode yang sedang tampil, termasuk alamat privat.
pub fn qr_panel_warning(en: bool) -> &'static str {
    if en {
        "Anyone nearby can scan this code while it is shown. Close the panel when you are done."
    } else {
        "Orang di sekitar bisa memindai kode ini selama tampil. Tutup panel sesudah selesai."
    }
}

/// Toast penolakan QR: jujur terlalu panjang atau gagal,
/// tanpa memuat alamatnya.
pub fn qr_failure_toast(too_long: bool, en: bool) -> &'static str {
    match (en, too_long) {
        (true, true) => "Address is too long for a QR code",
        (false, true) => "Alamat terlalu panjang buat kode QR",
        (true, false) => "Failed to show QR code",
        (false, false) => "Gagal menampilkan kode QR",
    }
}

/// QR alamat tab: alamat bersih terbatas + matriksnya,
/// dibuat lokal offline mode byte UTF-8 koreksi error M.
/// None bila bukan http/https atau terlalu panjang.
pub fn qr_encode_address(url: &str) -> Option<(String, QrCode)> {
    let clean = qr_address(url)?;
    let code = qr_encode_bytes(clean.as_bytes())?;
    Some((clean, code))
}

/// Codeword koreksi error per blok, level M, versi 1-20.
const QR_EC_PER_BLOCK_M: [usize; 20] = [
    10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26,
];
/// Jumlah blok koreksi error, level M, versi 1-20.
const QR_NUM_BLOCKS_M: [usize; 20] = [
    1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16,
];

/// Bit data mentah satu versi sebelum dibagi codeword:
/// rumus geometri modul fungsi (finder, timing, alignment,
/// format, dan info versi mulai versi 7).
fn qr_raw_data_bits(version: u8) -> usize {
    let v = version as usize;
    let mut result = (16 * v + 128) * v + 64;
    if v >= 2 {
        let num_align = v / 7 + 2;
        result -= (25 * num_align - 10) * num_align - 55;
        if v >= 7 {
            result -= 36;
        }
    }
    result
}

fn qr_data_codewords(version: u8) -> usize {
    let total = qr_raw_data_bits(version) / 8;
    total
        - QR_EC_PER_BLOCK_M[(version - 1) as usize]
            * QR_NUM_BLOCKS_M[(version - 1) as usize]
}

/// Kapasitas mode byte satu versi level M: penanda mode
/// 4 bit + panjang 8 bit (versi 1-9) atau 16 bit (10-20).
fn qr_byte_capacity(version: u8) -> usize {
    let count_bits = if version <= 9 { 8 } else { 16 };
    (qr_data_codewords(version) * 8 - 4 - count_bits) / 8
}

/// Encoder QR ditulis sendiri tanpa crate baru: mode byte,
/// koreksi error M, versi terkecil 1-20 yang muat, mask
/// dipilih skor penalti terendah. Data lewat 700 byte atau
/// tidak muat versi 20-M hasilnya None, tidak terpotong.
pub fn qr_encode_bytes(data: &[u8]) -> Option<QrCode> {
    if data.len() > QR_ADDRESS_MAX_BYTES {
        return None;
    }
    let version = (1..=QR_MAX_VERSION).find(|v| data.len() <= qr_byte_capacity(*v))?;
    let data_cw = qr_data_codewords(version);
    // Bitstream: mode byte 0100, panjang, isi, terminator,
    // sejajar byte, lalu byte pengisi EC/11 bergantian.
    let mut bits: Vec<bool> = Vec::with_capacity(data_cw * 8);
    let push_bits = |value: usize, count: usize, bits: &mut Vec<bool>| {
        for i in (0..count).rev() {
            bits.push((value >> i) & 1 != 0);
        }
    };
    push_bits(0b0100, 4, &mut bits);
    push_bits(data.len(), if version <= 9 { 8 } else { 16 }, &mut bits);
    for byte in data {
        push_bits(*byte as usize, 8, &mut bits);
    }
    let capacity_bits = data_cw * 8;
    let terminator = (capacity_bits - bits.len()).min(4);
    bits.resize(bits.len() + terminator, false);
    while bits.len() % 8 != 0 {
        bits.push(false);
    }
    let mut pad = 0xECusize;
    while bits.len() < capacity_bits {
        push_bits(pad, 8, &mut bits);
        pad ^= 0xEC ^ 0x11;
    }
    let mut codewords: Vec<u8> = Vec::with_capacity(data_cw);
    for chunk in bits.chunks_exact(8) {
        codewords.push(chunk.iter().fold(0u8, |acc, b| (acc << 1) | *b as u8));
    }
    let interleaved = qr_add_error_correction(&codewords, version);
    Some(qr_draw_matrix(version, &interleaved))
}

/// Bagi data ke blok-blok level M (blok pendek dulu),
/// hitung Reed-Solomon tiap blok, lalu selang-seling
/// codeword data dan sesudahnya codeword koreksi.
fn qr_add_error_correction(data: &[u8], version: u8) -> Vec<u8> {
    let num_blocks = QR_NUM_BLOCKS_M[(version - 1) as usize];
    let ec_len = QR_EC_PER_BLOCK_M[(version - 1) as usize];
    let total = qr_raw_data_bits(version) / 8;
    let num_short = num_blocks - total % num_blocks;
    let short_len = total / num_blocks;
    let divisor = qr_rs_divisor(ec_len);
    let mut blocks: Vec<Vec<u8>> = Vec::with_capacity(num_blocks);
    let mut k = 0usize;
    for i in 0..num_blocks {
        let dat_len = short_len - ec_len + usize::from(i >= num_short);
        let block_data = &data[k..k + dat_len];
        k += dat_len;
        let mut block = block_data.to_vec();
        block.extend(qr_rs_remainder(block_data, &divisor));
        blocks.push(block);
    }
    debug_assert_eq!(k, data.len());
    let mut result: Vec<u8> = Vec::with_capacity(total);
    let max_data = blocks
        .iter()
        .map(|b| b.len() - ec_len)
        .max()
        .unwrap_or(0);
    for i in 0..max_data {
        for block in &blocks {
            if i < block.len() - ec_len {
                result.push(block[i]);
            }
        }
    }
    for i in 0..ec_len {
        for block in &blocks {
            result.push(block[block.len() - ec_len + i]);
        }
    }
    result
}

/// Perkalian GF(256) polinomial primitif 0x11D.
fn qr_gf_mul(x: u8, y: u8) -> u8 {
    let mut z: u16 = 0;
    for i in (0..8).rev() {
        z = (z << 1) ^ (((z >> 7) & 1) * 0x11D);
        if (y >> i) & 1 != 0 {
            z ^= x as u16;
        }
    }
    z as u8
}

/// Pembagi Reed-Solomon derajat `degree` (akar 2^0..).
fn qr_rs_divisor(degree: usize) -> Vec<u8> {
    let mut result = vec![0u8; degree];
    result[degree - 1] = 1;
    let mut root = 1u8;
    for _ in 0..degree {
        for j in 0..degree {
            result[j] = qr_gf_mul(result[j], root);
            if j + 1 < degree {
                result[j] ^= result[j + 1];
            }
        }
        root = qr_gf_mul(root, 0x02);
    }
    result
}

fn qr_rs_remainder(data: &[u8], divisor: &[u8]) -> Vec<u8> {
    let mut result = vec![0u8; divisor.len()];
    for byte in data {
        let factor = byte ^ result.remove(0);
        result.push(0);
        for (i, coef) in divisor.iter().enumerate() {
            result[i] ^= qr_gf_mul(*coef, factor);
        }
    }
    result
}

/// Matriks kerja encoder: modul + penanda modul fungsi.
struct QrMatrix {
    size: usize,
    modules: Vec<bool>,
    function: Vec<bool>,
}

impl QrMatrix {
    fn set_function(&mut self, x: i32, y: i32, dark: bool) {
        if x >= 0 && y >= 0 && (x as usize) < self.size && (y as usize) < self.size {
            let i = y as usize * self.size + x as usize;
            self.modules[i] = dark;
            self.function[i] = true;
        }
    }
    fn get(&self, x: usize, y: usize) -> bool {
        self.modules[y * self.size + x]
    }
}

fn qr_bit(value: usize, i: usize) -> bool {
    (value >> i) & 1 != 0
}

/// Posisi pusat pola alignment satu versi (kosong versi 1).
fn qr_alignment_positions(version: u8) -> Vec<i32> {
    if version == 1 {
        return Vec::new();
    }
    let v = version as i32;
    let num = v / 7 + 2;
    let step = (v * 4 + num * 2 + 1) / (num * 2 - 2) * 2;
    let size = v * 4 + 17;
    let mut result = vec![0; num as usize];
    result[0] = 6;
    let mut pos = size - 7;
    for i in (1..num as usize).rev() {
        result[i] = pos;
        pos -= step;
    }
    result
}

/// Gambar pola fungsi: timing, tiga finder + separator,
/// alignment, cadangan format, dan info versi >= 7.
fn qr_draw_function_patterns(m: &mut QrMatrix, version: u8) {
    let size = m.size as i32;
    for i in 0..size {
        let dark = i % 2 == 0;
        m.set_function(6, i, dark);
        m.set_function(i, 6, dark);
    }
    for (cx, cy) in [(3, 3), (size - 4, 3), (3, size - 4)] {
        for dy in -4i32..=4 {
            for dx in -4i32..=4 {
                let dist = dx.abs().max(dy.abs());
                m.set_function(cx + dx, cy + dy, dist != 2 && dist != 4);
            }
        }
    }
    let align = qr_alignment_positions(version);
    for (i, cy) in align.iter().enumerate() {
        for (j, cx) in align.iter().enumerate() {
            let corner = (i == 0 && j == 0)
                || (i == 0 && j == align.len() - 1)
                || (i == align.len() - 1 && j == 0);
            if corner {
                continue;
            }
            for dy in -2..=2 {
                for dx in -2..=2 {
                    m.set_function(cx + dx, cy + dy, dx.abs().max(dy.abs()) != 1);
                }
            }
        }
    }
    qr_draw_format_bits(m, 0);
    if version >= 7 {
        let mut rem = version as usize;
        for _ in 0..12 {
            rem = (rem << 1) ^ (((rem >> 11) & 1) * 0x1F25);
        }
        let bits = (version as usize) << 12 | rem;
        for i in 0..18 {
            let dark = qr_bit(bits, i);
            m.set_function(size - 11 + (i % 3) as i32, (i / 3) as i32, dark);
            m.set_function((i / 3) as i32, size - 11 + (i % 3) as i32, dark);
        }
    }
}

/// Bit format level M (indikator 00) + mask, BCH(15,5)
/// generator 0x537, ditopeng 0x5412, dua salinan + modul
/// gelap tetap.
fn qr_draw_format_bits(m: &mut QrMatrix, mask: usize) {
    let size = m.size as i32;
    let data = mask; // level M = 0b00 di dua bit atas
    let mut rem = data;
    for _ in 0..10 {
        rem = (rem << 1) ^ (((rem >> 9) & 1) * 0x537);
    }
    let bits = ((data << 10) | rem) ^ 0x5412;
    for i in 0..6 {
        m.set_function(8, i as i32, qr_bit(bits, i));
    }
    m.set_function(8, 7, qr_bit(bits, 6));
    m.set_function(8, 8, qr_bit(bits, 7));
    m.set_function(7, 8, qr_bit(bits, 8));
    for i in 9..15 {
        m.set_function(14 - i as i32, 8, qr_bit(bits, i));
    }
    for i in 0..8 {
        m.set_function(size - 1 - i as i32, 8, qr_bit(bits, i));
    }
    for i in 8..15 {
        m.set_function(8, size - 15 + i as i32, qr_bit(bits, i));
    }
    m.set_function(8, size - 8, true);
}

fn qr_mask_bit(mask: usize, x: usize, y: usize) -> bool {
    match mask {
        0 => (x + y) % 2 == 0,
        1 => y % 2 == 0,
        2 => x % 3 == 0,
        3 => (x + y) % 3 == 0,
        4 => (y / 2 + x / 3) % 2 == 0,
        5 => (x * y) % 2 + (x * y) % 3 == 0,
        6 => ((x * y) % 2 + (x * y) % 3) % 2 == 0,
        _ => ((x + y) % 2 + (x * y) % 3) % 2 == 0,
    }
}

fn qr_apply_mask(m: &mut QrMatrix, mask: usize) {
    for y in 0..m.size {
        for x in 0..m.size {
            let i = y * m.size + x;
            if !m.function[i] && qr_mask_bit(mask, x, y) {
                m.modules[i] = !m.modules[i];
            }
        }
    }
}

/// Skor penalti mask: rentang sewarna >= 5, blok 2x2,
/// pola mirip finder dengan empat modul terang di satu
/// sisi, dan proporsi gelap menjauhi 50%.
fn qr_penalty(m: &QrMatrix) -> i64 {
    let size = m.size;
    let mut result: i64 = 0;
    // Rentang baris dan kolom.
    for y in 0..size {
        let mut run_color = m.get(0, y);
        let mut run_len = 1i64;
        for x in 1..size {
            if m.get(x, y) == run_color {
                run_len += 1;
            } else {
                if run_len >= 5 {
                    result += 3 + (run_len - 5);
                }
                run_color = m.get(x, y);
                run_len = 1;
            }
        }
        if run_len >= 5 {
            result += 3 + (run_len - 5);
        }
    }
    for x in 0..size {
        let mut run_color = m.get(x, 0);
        let mut run_len = 1i64;
        for y in 1..size {
            if m.get(x, y) == run_color {
                run_len += 1;
            } else {
                if run_len >= 5 {
                    result += 3 + (run_len - 5);
                }
                run_color = m.get(x, y);
                run_len = 1;
            }
        }
        if run_len >= 5 {
            result += 3 + (run_len - 5);
        }
    }
    // Blok 2x2 sewarna.
    for y in 0..size - 1 {
        for x in 0..size - 1 {
            let c = m.get(x, y);
            if c == m.get(x + 1, y) && c == m.get(x, y + 1) && c == m.get(x + 1, y + 1) {
                result += 3;
            }
        }
    }
    // Pola mirip finder 1011101 dengan empat terang.
    const PATTERNS: [[bool; 11]; 2] = [
        [true, false, true, true, true, false, true, false, false, false, false],
        [false, false, false, false, true, false, true, true, true, false, true],
    ];
    for y in 0..size {
        for x in 0..size.saturating_sub(10) {
            for pattern in &PATTERNS {
                if (0..11).all(|i| m.get(x + i, y) == pattern[i]) {
                    result += 40;
                }
            }
        }
    }
    for x in 0..size {
        for y in 0..size.saturating_sub(10) {
            for pattern in &PATTERNS {
                if (0..11).all(|i| m.get(x, y + i) == pattern[i]) {
                    result += 40;
                }
            }
        }
    }
    // Proporsi modul gelap.
    let dark = m.modules.iter().filter(|b| **b).count() as i64;
    let total = (size * size) as i64;
    let k = ((dark * 20 - total * 10).abs() + total - 1) / total - 1;
    if k > 0 {
        result += k * 10;
    }
    result
}

/// Susun matriks akhir: pola fungsi, bit data zigzag dari
/// kanan bawah (kolom timing 6 dilewati), bit sisa nol,
/// lalu mask penalti terendah beserta bit formatnya.
fn qr_draw_matrix(version: u8, data: &[u8]) -> QrCode {
    let size = version as usize * 4 + 17;
    let mut base = QrMatrix {
        size,
        modules: vec![false; size * size],
        function: vec![false; size * size],
    };
    qr_draw_function_patterns(&mut base, version);
    let total_bits = qr_raw_data_bits(version);
    let mut i = 0usize;
    let mut right = size as i32 - 1;
    while right >= 1 {
        if right == 6 {
            right = 5;
        }
        for vert in 0..size {
            for j in 0..2 {
                let x = (right - j) as usize;
                let upward = ((right + 1) & 2) == 0;
                let y = if upward { size - 1 - vert } else { vert };
                let idx = y * size + x;
                if !base.function[idx] {
                    let dark = i < data.len() * 8
                        && (data[i / 8] >> (7 - i % 8)) & 1 != 0;
                    base.modules[idx] = dark;
                    i += 1;
                }
            }
        }
        right -= 2;
    }
    debug_assert_eq!(i, total_bits);
    let mut best: Option<(i64, QrMatrix)> = None;
    for mask in 0..8 {
        let mut candidate = QrMatrix {
            size,
            modules: base.modules.clone(),
            function: base.function.clone(),
        };
        qr_apply_mask(&mut candidate, mask);
        qr_draw_format_bits(&mut candidate, mask);
        let penalty = qr_penalty(&candidate);
        if best.as_ref().map(|(p, _)| penalty < *p).unwrap_or(true) {
            best = Some((penalty, candidate));
        }
    }
    let (_, chosen) = best.expect("delapan mask selalu ada");
    QrCode {
        version,
        size,
        modules: chosen.modules,
    }
}

/// Tujuan kursor lompat per kata di editor teks (Alt+Left/
/// Alt+Right di kolom alamat/ganti nama grup/cari): kiri ke
/// awal kata sebelumnya, kanan ke awal kata berikutnya. Kata
/// = alfanumerik dan garis bawah; sisanya pemisah. caret dan
/// hasil indeks char, dijepit ke rentang teks.
pub fn word_jump_target(chars: &[char], caret: usize, forward: bool) -> usize {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut i = caret.min(chars.len());
    if forward {
        while i < chars.len() && is_word(chars[i]) {
            i += 1;
        }
        while i < chars.len() && !is_word(chars[i]) {
            i += 1;
        }
    } else {
        while i > 0 && !is_word(chars[i - 1]) {
            i -= 1;
        }
        while i > 0 && is_word(chars[i - 1]) {
            i -= 1;
        }
    }
    i
}

/// Indeks char dari offset UTF-16 (satuan seleksi EDIT Win32);
/// offset di tengah pasangan surrogate dibulatkan ke char-nya.
pub fn char_index_for_utf16(chars: &[char], utf16_offset: usize) -> usize {
    let mut acc = 0;
    for (i, c) in chars.iter().enumerate() {
        if acc >= utf16_offset {
            return i;
        }
        acc += c.len_utf16();
    }
    chars.len()
}

/// Offset UTF-16 dari indeks char (kebalikan di atas).
pub fn utf16_offset_for_char(chars: &[char], char_index: usize) -> usize {
    chars.iter().take(char_index).map(|c| c.len_utf16()).sum()
}

/// Target tutup massal (tutup tab lain / tutup tab di kanan)
/// dari tab jangkar: hanya tab sejenis dengan jangkar (aksi
/// massal tidak menyeberang batas privat/sekali-pakai, Baldur),
/// tab tersemat tidak pernah ikut (janji pin, Athena), jangkar
/// sendiri tidak ikut. Hasil urutan menurun (kanan ke kiri)
/// supaya penghapusan tidak menggeser indeks target berikutnya
/// dan tumpukan pulihkan menerima yang paling dekat jangkar
/// paling akhir, jadi Ctrl+Shift+T memulihkannya lebih dulu.
pub fn close_tab_targets(
    kinds: &[&str],
    pinned: &[bool],
    anchor: usize,
    right_only: bool,
) -> Vec<usize> {
    let Some(anchor_kind) = kinds.get(anchor) else {
        return Vec::new();
    };
    (0..kinds.len())
        .rev()
        .filter(|&i| {
            i != anchor
                && (!right_only || i > anchor)
                && kinds[i] == *anchor_kind
                && !pinned.get(i).copied().unwrap_or(false)
        })
        .collect()
}

/// Posisi sisip tab pulih: posisi asalnya, dijepit ke daftar
/// sekarang dan tidak pernah masuk grup pin di kiri.
pub fn reopen_insert_index(original: usize, tab_count: usize, pinned: &[bool]) -> usize {
    original.min(tab_count).max(pinned_count(pinned).min(tab_count))
}

/// Batas grup tab bernama (Fenrir): maks 20 grup, nama maks
/// 24 karakter. Grup cuma label di tab yang sudah ada, nol
/// proses dan renderer baru, tab tidur tetap tidur.
pub const MAX_TAB_GROUPS: usize = 20;
pub const MAX_GROUP_NAME_CHARS: usize = 24;

/// Tab yang boleh masuk grup: normal, bukan beranda, tidak
/// tersemat (Athena/Hoenir). Privat dan sekali pakai ditolak
/// supaya grup tidak meninggalkan jejak tab itu di sesi.
pub fn can_group_tab(kind: &str, url: &str, pinned: bool) -> bool {
    kind == "normal" && url != HOME_URL && !pinned
}

/// Nama grup dari sesi dibersihkan: kosong/spasi saja atau
/// mengandung karakter kontrol jadi tidak bergrup, kelebihan
/// panjang dipotong 24 karakter. Nilai rusak tidak pernah
/// menggagalkan muat sesi, tabnya dimuat tanpa grup.
pub fn sanitize_group_name(raw: Option<&str>) -> Option<String> {
    let nama = raw?.trim();
    if nama.is_empty() || nama.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(nama.chars().take(MAX_GROUP_NAME_CHARS).collect())
}

/// Nama grup baru otomatis: "Grup N" terkecil yang belum
/// dipakai, None kalau sudah 20 grup. Nama sama dari sesi
/// lama adalah grup yang sama, tidak digabung diam-diam
/// selain lewat nama persis itu.
pub fn new_group_name(existing: &[Option<String>]) -> Option<String> {
    let mut unik: Vec<&str> = Vec::new();
    for g in existing.iter().flatten() {
        if !unik.contains(&g.as_str()) {
            unik.push(g.as_str());
        }
    }
    if unik.len() >= MAX_TAB_GROUPS {
        return None;
    }
    (1..=MAX_TAB_GROUPS + 1)
        .map(|n| format!("Grup {n}"))
        .find(|calon| !unik.contains(&calon.as_str()))
}

/// Indeks tujuan tab yang masuk grup: tab asal dikeluarkan
/// dulu, lalu disisipkan tepat sesudah anggota terakhir grup
/// tujuan supaya anggota selalu bersebelahan (Athena). Grup
/// tujuan kosong/tidak ada: tab tidak berpindah.
pub fn group_join_index(
    groups: &[Option<String>],
    active: usize,
    target: &str,
) -> usize {
    let Some(last) = groups
        .iter()
        .rposition(|g| g.as_deref() == Some(target))
    else {
        return active;
    };
    if last == active {
        return active;
    }
    // Sesudah tab asal dikeluarkan, anggota terakhir bergeser
    // satu ke kiri kalau tab asal ada di kirinya.
    if active < last { last } else { last + 1 }
}

/// Ganti nama grup tab (Athena/Set/Sigyn 27 Des 09.01).
/// Grup diidentifikasi namanya persis, jadi nama baru yang
/// bentrok dengan grup lain ditolak: kalau diterima dua grup
/// menyatu diam-diam dan anggota/lipatannya tercampur. Nama
/// kosong, cuma spasi, atau berkarakter kontrol ditolak;
/// kelebihan panjang dipotong MAX_GROUP_NAME_CHARS sama
/// seperti nama dari sesi. Nama sama persis sesudah trim
/// adalah no-op yang sah. Grup terlipat ikut berganti nama.
/// Urutan tab dan keadaan tidur tidak disentuh: nol proses
/// atau renderer baru. None berarti ditolak, tidak ada yang
/// berubah.
pub fn rename_tab_group(
    groups: &[Option<String>],
    collapsed: &[String],
    old: &str,
    new_raw: &str,
) -> Option<(Vec<Option<String>>, Vec<String>)> {
    if group_member_count(groups, old) == 0 {
        return None;
    }
    let new = sanitize_group_name(Some(new_raw))?;
    if new != old && group_member_count(groups, &new) > 0 {
        return None;
    }
    let groups = groups
        .iter()
        .map(|g| {
            if g.as_deref() == Some(old) {
                Some(new.clone())
            } else {
                g.clone()
            }
        })
        .collect();
    let collapsed = collapsed
        .iter()
        .map(|c| if c == old { new.clone() } else { c.clone() })
        .collect();
    Some((groups, collapsed))
}

/// Indeks tab yang tampil di tab bar sesudah grup terlipat
/// disembunyikan (Athena/Fenrir 27 Des 08.01): anggota
/// pertama grup terlipat tetap tampil sebagai label grup,
/// anggota sisanya tersembunyi tapi tetap hidup/tidur apa
/// adanya. Urutan tab tidak berubah, nol proses baru.
pub fn visible_tab_indices(
    groups: &[Option<String>],
    collapsed: &[String],
) -> Vec<usize> {
    let mut label_sudah: Vec<&str> = Vec::new();
    let mut tampil = Vec::new();
    for (i, g) in groups.iter().enumerate() {
        match g {
            Some(nama) if collapsed.iter().any(|c| c == nama) => {
                if !label_sudah.contains(&nama.as_str()) {
                    label_sudah.push(nama.as_str());
                    tampil.push(i);
                }
            }
            _ => tampil.push(i),
        }
    }
    tampil
}

/// Jumlah anggota grup bernama itu, buat label grup terlipat.
pub fn group_member_count(groups: &[Option<String>], nama: &str) -> usize {
    groups.iter().filter(|g| g.as_deref() == Some(nama)).count()
}

/// Daftar grup terlipat dari sesi dibersihkan (Frigg): hanya
/// nama sah yang grupnya benar-benar ada, tanpa duplikat;
/// nilai rusak berarti grup itu terbuka, anggota utuh.
pub fn sanitize_collapsed_groups(
    raw: &[String],
    groups: &[Option<String>],
) -> Vec<String> {
    let mut hasil: Vec<String> = Vec::new();
    for nama in raw {
        if let Some(bersih) = sanitize_group_name(Some(nama)) {
            if group_member_count(groups, &bersih) > 0 && !hasil.contains(&bersih) {
                hasil.push(bersih);
            }
        }
    }
    hasil
}

/// Tutup semua tab dalam grup bernama (Athena/Freya/Hodr
/// 27 Des 10.01): target anggota grup itu saja, urutan kanan
/// ke kiri supaya tumpukan pulihkan memulihkan anggota paling
/// kiri lebih dulu dan indeks tidak bergeser. Anggota
/// terlipat ikut tertutup, itu maksud perintahnya. Fokus
/// sesudahnya: tab aktif di luar grup tetap; tab aktif di
/// dalam grup pindah ke tab luar grup terdekat di kanan grup,
/// kalau tidak ada di kiri; tidak ada tab luar grup sama
/// sekali None, pemanggil membuka beranda native. Nol proses
/// atau renderer baru, tab tidur anggota tidak dibangunkan
/// cuma buat ditutup.
pub fn close_group_plan(
    groups: &[Option<String>],
    active: usize,
    nama: &str,
) -> (Vec<usize>, Option<usize>) {
    let targets: Vec<usize> = groups
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, g)| g.as_deref() == Some(nama))
        .map(|(i, _)| i)
        .collect();
    if targets.is_empty() {
        return (targets, Some(active).filter(|a| *a < groups.len()));
    }
    if active < groups.len() && groups[active].as_deref() != Some(nama) {
        return (targets, Some(active));
    }
    let kanan = groups
        .iter()
        .enumerate()
        .skip(active.saturating_add(1))
        .find(|(_, g)| g.as_deref() != Some(nama))
        .map(|(i, _)| i);
    let fokus = kanan.or_else(|| {
        groups
            .iter()
            .enumerate()
            .take(active.min(groups.len()))
            .rev()
            .find(|(_, g)| g.as_deref() != Some(nama))
            .map(|(i, _)| i)
    });
    (targets, fokus)
}

/// Tab terlihat berikutnya buat Ctrl+Tab: anggota tersembunyi
/// grup terlipat dilewati (Athena). Active yang tersembunyi
/// mulai dari label grupnya.
pub fn next_visible_index(
    groups: &[Option<String>],
    collapsed: &[String],
    active: usize,
    dir: i64,
) -> Option<usize> {
    let tampil = visible_tab_indices(groups, collapsed);
    if tampil.is_empty() {
        return None;
    }
    let posisi = tampil
        .iter()
        .position(|i| *i == active)
        .or_else(|| tampil.iter().rposition(|i| *i < active))
        .unwrap_or(0);
    let n = tampil.len() as i64;
    Some(tampil[(posisi as i64 + dir).rem_euclid(n) as usize])
}


/// Tujuan geser tab aktif satu langkah kiri/kanan
/// (Ctrl+Shift+PageUp/PageDown, Athena/Baldur/Skadi
/// 27 Des 11.01): indeks akhir tab aktif sesudah digeser,
/// None berarti diam di tepi atau batas wilayahnya, tidak
/// memutar. Tab tersemat hanya bertukar di dalam kelompok
/// pin, tab bergrup hanya di dalam grupnya, tab lain
/// (normal, privat, sekali pakai, beranda) bertukar dengan
/// tetangga tak tersemat tak bergrup dan melompati satu
/// blok grup bersebelahan utuh (terlipat atau terbuka)
/// tanpa bergabung dan tanpa membuka lipatan, supaya
/// anggota grup tetap bersebelahan. Nol proses/renderer
/// baru, tab tidur tidak dibangunkan cuma buat digeser.
pub fn move_tab_target(
    pinned: &[bool],
    groups: &[Option<String>],
    active: usize,
    dir: i64,
) -> Option<usize> {
    if active >= pinned.len() || active >= groups.len() || dir == 0 {
        return None;
    }
    let step: i64 = if dir < 0 { -1 } else { 1 };
    let neighbor = active as i64 + step;
    if neighbor < 0 || neighbor as usize >= pinned.len() {
        return None;
    }
    let neighbor = neighbor as usize;
    if pinned[active] {
        return pinned[neighbor].then_some(neighbor);
    }
    if let Some(grup) = &groups[active] {
        return (groups[neighbor].as_deref() == Some(grup.as_str())).then_some(neighbor);
    }
    if pinned[neighbor] {
        return None;
    }
    if let Some(grup) = &groups[neighbor] {
        // Lompati blok grup bersebelahan utuh ke sisi lain.
        let mut far = neighbor;
        loop {
            let next = far as i64 + step;
            if next < 0 || next as usize >= groups.len() {
                break;
            }
            if groups[next as usize].as_deref() != Some(grup.as_str()) {
                break;
            }
            far = next as usize;
        }
        // Indeks akhir sesudah tab aktif dicabut: bergerak
        // kanan mendarat di posisi anggota terakhir blok,
        // bergerak kiri di posisi anggota pertama blok.
        return Some(far);
    }
    Some(neighbor)
}

pub fn ram_ratio(ram_mb: u64, ram_limit_mb: u64) -> f64 {
    if ram_limit_mb == 0 {
        return 0.0;
    }
    (ram_mb as f64 / ram_limit_mb as f64).clamp(0.0, 1.0)
}


/// Batas bookmark yang diterima dari satu file impor.
pub const MAX_BOOKMARK_IMPORT: usize = 1000;

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(end) = tail.find(';').filter(|e| *e <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let ent = &tail[1..end];
        let decoded = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix('#')
                .and_then(|n| {
                    if let Some(hex) = n.strip_prefix(['x', 'X']) {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        n.parse::<u32>().ok()
                    }
                })
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// Kunci dedupe URL impor: skema+host huruf kecil, garis miring
/// ekor di path akar dibuang, jadi example.com dan example.com/
/// dianggap satu bookmark.
fn import_key(url: &str) -> String {
    let u = url.trim();
    let lower = u.to_ascii_lowercase();
    let trimmed = lower.trim_end_matches('/');
    trimmed.to_string()
}

/// Parse file ekspor bookmark Netscape (Chrome/Firefox/Edge):
/// ambil pasangan (judul, url) dari tag <A HREF=...>. Folder
/// diratakan karena bookmark Hampa cuma judul+url. Hanya
/// http/https yang diterima; javascript:, data:, file: dan
/// skema lain dibuang. Duplikat dibuang, hasil dibatasi
/// MAX_BOOKMARK_IMPORT. Tanpa crate tambahan biar exe tetap kecil.
pub fn parse_bookmark_import(html: &str) -> Vec<(String, String)> {
    let lower = html.to_ascii_lowercase();
    let mut out: Vec<(String, String)> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut pos = 0;
    while out.len() < MAX_BOOKMARK_IMPORT {
        let Some(rel) = lower[pos..].find("<a ") else { break };
        let tag_start = pos + rel;
        let Some(rel_end) = lower[tag_start..].find('>') else { break };
        let tag_end = tag_start + rel_end;
        let tag = &html[tag_start..tag_end];
        let tag_lower = &lower[tag_start..tag_end];
        pos = tag_end + 1;
        let Some(href_rel) = tag_lower.find("href") else { continue };
        let after = &tag[href_rel + 4..];
        let after = after.trim_start();
        let Some(after) = after.strip_prefix('=') else { continue };
        let after = after.trim_start();
        let url_raw = if let Some(q) = after.chars().next().filter(|c| *c == '"' || *c == '\'') {
            let inner = &after[1..];
            match inner.find(q) {
                Some(e) => &inner[..e],
                None => continue,
            }
        } else {
            after.split_whitespace().next().unwrap_or("")
        };
        let url = decode_entities(url_raw.trim());
        let url_lower = url.to_ascii_lowercase();
        if !(url_lower.starts_with("http://") || url_lower.starts_with("https://")) {
            continue;
        }
        let key = import_key(&url);
        if seen.contains(&key) {
            continue;
        }
        // Judul: teks sampai </a>, tag di dalamnya dibuang.
        let title = match lower[pos..].find("</a>") {
            Some(rel_close) => {
                let raw = &html[pos..pos + rel_close];
                let clean = decode_entities(&strip_tags(raw));
                clean.split_whitespace().collect::<Vec<_>>().join(" ")
            }
            None => String::new(),
        };
        let title: String = if title.is_empty() {
            host_of(&url).unwrap_or_else(|| url.clone())
        } else {
            title.chars().take(200).collect()
        };
        seen.push(key);
        out.push((title, url));
    }
    out
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            // Karakter kontrol (termasuk newline) dan penanda
            // arah teks diratakan jadi spasi supaya satu entri
            // tidak pecah jadi dua baris dan judul hasil edit
            // tangan tidak bisa menyamar lewat bidi override
            // di berkas ekspor (masukan Baldur).
            c if c.is_control()
                || matches!(
                    c,
                    '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'
                ) =>
            {
                out.push(' ')
            }
            _ => out.push(c),
        }
    }
    out
}

/// Ekspor bookmark ke format Netscape yang bisa diimpor balik
/// Chrome/Firefox/Edge dan Hampa sendiri. Semua rata di satu
/// <DL> karena bookmark Hampa cuma judul+url, tanpa folder.
/// Judul kosong diekspor sebagai url-nya.
pub fn export_bookmarks_html(bookmarks: &[(String, String)], add_date: u64) -> String {
    let mut out = String::from(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
    );
    for (title, url) in bookmarks {
        // Kata sandi userinfo tidak pernah masuk berkas
        // ekspor; data tersimpan tidak diubah.
        let clean = strip_url_password(url);
        let label = if title.trim().is_empty() { clean.as_ref() } else { title.as_str() };
        out.push_str(&format!(
            "    <DT><A HREF=\"{}\" ADD_DATE=\"{add_date}\">{}</A>\n",
            escape_html(&clean),
            escape_html(label)
        ));
    }
    out.push_str("</DL><p>\n");
    out
}

/// Ekspor riwayat penjelajahan profil aktif ke format
/// Netscape Bookmark yang sama dengan ekspor bookmark,
/// jadi berkasnya bisa diimpor browser lain (dan Hampa
/// sendiri sebagai bookmark). Satu format saja, tanpa
/// CSV/JSON. Masukan adalah snapshot entri tersimpan
/// profil aktif urutan lama ke baru dan urutan itu
/// dipertahankan apa adanya: tiap kejadian riwayat
/// tetap satu baris, termasuk alamat sama yang
/// dikunjungi lagi di waktu berbeda (masukan Urd),
/// dengan ADD_DATE waktu kunjungan entri itu sendiri.
/// Judul kosong diekspor sebagai url-nya. Tab
/// privat/sekali pakai tidak pernah masuk riwayat
/// tersimpan, jadi tidak ada jalurnya ikut ke sini;
/// profil lain juga tidak, pemanggil hanya menyerahkan
/// snapshot profil aktifnya (masukan Baldur/Hel).
/// Berkas hasil tidak terenkripsi dan berisi alamat
/// lengkap; konfirmasi di UI wajib menyebut itu
/// sebelum ekspor jalan.
pub fn export_history_html(entries: &[(&str, &str, u64)]) -> String {
    let mut out = String::from(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>History</TITLE>\n<H1>History</H1>\n<DL><p>\n",
    );
    for (title, url, at_unix) in entries {
        let clean = strip_url_password(url);
        let label = if title.trim().is_empty() { clean.as_ref() } else { title };
        out.push_str(&format!(
            "    <DT><A HREF=\"{}\" ADD_DATE=\"{at_unix}\">{}</A>\n",
            escape_html(&clean),
            escape_html(label)
        ));
    }
    out.push_str("</DL><p>\n");
    out
}

/// Nama berkas bawaan ekspor riwayat dari waktu lokal
/// pemanggil (masukan Maat): hampa-riwayat-YYYYMMDD-
/// HHmmss.html, semua bidang dua digit kecuali tahun
/// empat digit, jadi urutan nama sama dengan urutan
/// waktu dan tidak ada karakter yang dilarang Windows.
pub fn history_export_filename(
    year: u32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
) -> String {
    format!("hampa-riwayat-{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}.html")
}

/// Favicon tab: hanya dari stream GetFavicon WebView2 (ikon yang
/// sudah diambil mesin web buat halaman itu), nol unduhan
/// terpisah, nol fetch /favicon.ico, nol parsing HTML. Tab
/// privat/sekali pakai boleh menampilkan favicon selama tab
/// hidup, sama seperti judul, tapi tidak pernah disimpan ke
/// disk, cache profil, sesi, atau riwayat; tutup tab, favicon
/// ikut dibuang. Tab tidur mempertahankannya di memori struktur
/// tab saja; sesudah restart kembali penanda netral.
pub const FAVICON_MAX_BYTES: usize = 64 * 1024;
pub const FAVICON_MAX_DIM: u32 = 256;
pub const FAVICON_SIZE: usize = 16;
pub const FAVICON_CACHE_MAX: usize = 128;
/// Piksel favicon siap gambar: 16x16 BGRA premultiplied
/// (format AlphaBlend AC_SRC_ALPHA), 1 KiB per ikon.
pub type FaviconPixels = std::sync::Arc<[u8; FAVICON_SIZE * FAVICON_SIZE * 4]>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FaviconFormat {
    Png,
    Ico,
}

/// Format dari magic byte saja; SVG/GIF/WebP/JPEG/HTML dan
/// magic lain ditolak. ICO kursor (.cur, 00 00 02 00) bukan
/// favicon dan ikut ditolak.
pub fn favicon_format(bytes: &[u8]) -> Option<FaviconFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(FaviconFormat::Png)
    } else if bytes.starts_with(&[0, 0, 1, 0]) {
        Some(FaviconFormat::Ico)
    } else {
        None
    }
}

/// Dimensi PNG dari chunk IHDR pertama; None kalau struktur
/// awalnya tidak sah. CRC tidak diperiksa di sini, decoder
/// yang menolak PNG rusak.
pub fn favicon_png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if favicon_format(bytes) != Some(FaviconFormat::Png) || bytes.len() < 24 {
        return None;
    }
    // Panjang chunk IHDR selalu 13, tipenya tepat sesudah magic.
    if bytes[8..12] != [0, 0, 0, 13] || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

/// Entri PNG tertanam terbaik di ICO: dimensi terbesar yang
/// masih <= 256 (byte dimensi 0 berarti 256), buat hasil
/// downscale 16x16 paling bersih. Entri BMP/DIB lama tidak
/// diterima; stream GetFavicon diminta format PNG, jadi ICO
/// hanya jalur jaga-jaga dan entri PNG-nya yang dipakai.
pub fn favicon_ico_png_entry(bytes: &[u8]) -> Option<&[u8]> {
    if favicon_format(bytes) != Some(FaviconFormat::Ico) || bytes.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes(bytes[4..6].try_into().ok()?) as usize;
    if count == 0 || count > 64 {
        return None;
    }
    let mut best: Option<(u32, &[u8])> = None;
    for i in 0..count {
        let at = 6 + i * 16;
        let entry = bytes.get(at..at + 16)?;
        let dim = |b: u8| if b == 0 { 256 } else { b as u32 };
        let (w, h) = (dim(entry[0]), dim(entry[1]));
        let size = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
        let offset = u32::from_le_bytes(entry[12..16].try_into().ok()?) as usize;
        let data = match bytes.get(offset..offset.checked_add(size)?) {
            Some(d) => d,
            None => continue,
        };
        if favicon_format(data) != Some(FaviconFormat::Png) {
            continue;
        }
        // Dimensi entri dan IHDR harus sama-sama dalam batas.
        let Some((pw, ph)) = favicon_png_dimensions(data) else {
            continue;
        };
        if w > FAVICON_MAX_DIM || h > FAVICON_MAX_DIM || pw > FAVICON_MAX_DIM || ph > FAVICON_MAX_DIM
        {
            continue;
        }
        let score = pw.max(ph);
        if best.map(|(s, _)| score > s).unwrap_or(true) {
            best = Some((score, data));
        }
    }
    best.map(|(_, d)| d)
}

/// Gerbang sebelum decode: ukuran, magic, dan dimensi sumber.
/// Rusak/terlalu besar/format tak didukung berarti penanda
/// netral, tab tetap jalan, tidak ada retry unduh sendiri.
pub fn validate_favicon_bytes(bytes: &[u8]) -> Option<FaviconFormat> {
    if bytes.is_empty() || bytes.len() > FAVICON_MAX_BYTES {
        return None;
    }
    match favicon_format(bytes)? {
        FaviconFormat::Png => {
            let (w, h) = favicon_png_dimensions(bytes)?;
            (w <= FAVICON_MAX_DIM && h <= FAVICON_MAX_DIM).then_some(FaviconFormat::Png)
        }
        FaviconFormat::Ico => favicon_ico_png_entry(bytes).map(|_| FaviconFormat::Ico),
    }
}

/// Origin ternormalisasi buat kunci cache favicon:
/// `skema://host:port-efektif` (masukan Pangu). Port bawaan
/// skema ditulis eksplisit (https 443, http 80), jadi
/// `https://a.test`, `https://a.test:443`, dan URL penuh
/// `https://a.test/halaman` satu kunci yang sama, sedangkan
/// skema, host, atau port non-bawaan yang beda tetap entri
/// beda. Host huruf kecil dan titik ekor dibuang lewat
/// site_origin; userinfo tidak pernah masuk kunci. None
/// buat bukan http/https atau host tidak sah.
pub fn favicon_origin_key(url: &str) -> Option<String> {
    let origin = site_origin(url)?;
    let (scheme, hostport) = origin.split_once("://")?;
    let has_port = if let Some(rest) = hostport.strip_prefix('[') {
        // IPv6 berkurung: port hanya sesudah kurung tutup.
        rest.split_once(']')
            .map(|(_, after)| after.starts_with(':'))
            .unwrap_or(false)
    } else {
        hostport.contains(':')
    };
    if has_port {
        Some(origin)
    } else {
        let port = if scheme == "https" { 443 } else { 80 };
        Some(format!("{origin}:{port}"))
    }
}

/// Kunci cache favicon: profil + origin ternormalisasi
/// (favicon_origin_key). Pemisah NUL tidak mungkin muncul di
/// nama profil maupun origin, jadi kunci dua profil tidak
/// pernah bertabrakan (partisi per profil, masukan Hermod):
/// saran dan tab hanya membaca kunci profil aktif. Masukan
/// yang bukan URL/origin http/https sah dipakai apa adanya
/// sebagai kunci mentah, tidak pernah cocok dengan entri
/// yang disimpan dari origin sah.
pub fn favicon_cache_key(profile: &str, origin: &str) -> String {
    let normalized = favicon_origin_key(origin).unwrap_or_else(|| origin.to_string());
    format!("{profile}\0{normalized}")
}

/// Favicon buat satu saran alamat: hanya membaca cache
/// memori profil aktif (peek, urutan LRU tidak berubah
/// karena mengetik), tanpa unduh/fetch baru dan tanpa
/// menulis cache. Belum pernah dibuka di sesi ini (atau
/// sudah terbuang dari cache) berarti None dan pemanggil
/// menggambar penanda netral di slot yang sama. Tab privat
/// dan sekali pakai tidak pernah sampai sini: saran sama
/// sekali ditahan di tab itu, jadi ikon tidak bocor
/// (masukan Urd).
pub fn suggestion_favicon(
    cache: &FaviconCache,
    profile: &str,
    url: &str,
) -> Option<FaviconPixels> {
    favicon_origin_key(url)?;
    cache.peek(&favicon_cache_key(profile, url))
}

/// Cache favicon memori saja, maks 128 entri, LRU. Hanya tab
/// normal yang membaca/menulis; privat dan sekali pakai tidak
/// pernah masuk sini. Dibuang saat penuh (yang paling lama
/// tidak dipakai), ganti profil (proses baru, cache kosong),
/// dan tidak pernah menyentuh disk.
#[derive(Default)]
pub struct FaviconCache {
    entries: Vec<(String, FaviconPixels)>,
}

impl FaviconCache {
    pub fn get(&mut self, key: &str) -> Option<FaviconPixels> {
        let pos = self.entries.iter().position(|(k, _)| k == key)?;
        let entry = self.entries.remove(pos);
        let pixels = entry.1.clone();
        self.entries.push(entry);
        Some(pixels)
    }

    /// Baca tanpa menyentuh urutan LRU: daftar saran alamat
    /// membaca cache tiap ketikan dan tidak boleh membuat
    /// ikon yang cuma disarankan jadi awet mengalahkan ikon
    /// tab yang benar-benar dibuka.
    pub fn peek(&self, key: &str) -> Option<FaviconPixels> {
        self.entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, pixels)| pixels.clone())
    }

    pub fn put(&mut self, key: String, pixels: FaviconPixels) {
        if let Some(pos) = self.entries.iter().position(|(k, _)| *k == key) {
            self.entries.remove(pos);
        }
        self.entries.push((key, pixels));
        while self.entries.len() > FAVICON_CACHE_MAX {
            self.entries.remove(0);
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Keputusan favicon saat navigasi mulai: origin sama boleh
/// mempertahankan ikon, origin beda atau bukan http/https
/// dibersihkan ke penanda netral sampai FaviconChanged origin
/// baru tiba.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FaviconNav {
    Keep,
    Clear,
}

pub fn favicon_nav_action(current_origin: Option<&str>, new_url: &str) -> FaviconNav {
    match (current_origin, site_origin(new_url)) {
        (Some(cur), Some(new)) if cur == new => FaviconNav::Keep,
        _ => FaviconNav::Clear,
    }
}

/// Hasil GetFavicon hanya diterima kalau tokennya lebih baru
/// dari watermark tab (navigasi beda origin menaikkan
/// watermark, jadi hasil permintaan lama selalu basi) dan
/// origin saat meminta masih origin URL tab sekarang.
pub fn favicon_result_current(
    token: u64,
    tab_watermark: u64,
    request_origin: &str,
    current_url: &str,
) -> bool {
    token > tab_watermark
        && site_origin(current_url).as_deref() == Some(request_origin)
}

/// Huruf penanda netral saat tidak ada favicon: huruf/angka
/// pertama host, kalau tidak ada dari judul, terakhir 'H'.
pub fn neutral_favicon_letter(title: &str, url: &str) -> char {
    let host = host_of(url).unwrap_or_default();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    host.chars()
        .chain(title.chars())
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().next().unwrap_or(c))
        .unwrap_or('H')
}

/// Kecilkan BGRA non-premultiplied (hasil decode) jadi 16x16
/// BGRA premultiplied siap AlphaBlend, rata-rata kotak dengan
/// bobot alfa supaya tepi transparan tidak menggelapkan ikon.
/// Sumber 1..=256 px, stride boleh lebih besar dari w*4 dan
/// boleh negatif (baris bawah ke atas, Scan0 menunjuk baris
/// pertama yang digambar). Hanya hasil 16x16 yang disimpan.
pub fn downscale_bgra_to_16(
    src: &[u8],
    w: u32,
    h: u32,
    stride: i32,
) -> Option<[u8; FAVICON_SIZE * FAVICON_SIZE * 4]> {
    if w == 0 || h == 0 || w > FAVICON_MAX_DIM || h > FAVICON_MAX_DIM {
        return None;
    }
    let row_bytes = (w as usize).checked_mul(4)?;
    if (stride.unsigned_abs() as usize) < row_bytes {
        return None;
    }
    let need = (stride.unsigned_abs() as usize)
        .checked_mul(h as usize - 1)?
        .checked_add(row_bytes)?;
    if src.len() < need {
        return None;
    }
    let pixel = |x: u32, y: u32| -> [u32; 4] {
        let at = y as i64 * stride as i64 + x as i64 * 4;
        // Stride negatif: Scan0 baris teratas, baris berikut di
        // alamat lebih kecil; pemanggil menyerahkan slice yang
        // dimulai dari alamat terkecil, jadi geser di sini.
        let at = if stride < 0 {
            at + (h as i64 - 1) * stride.unsigned_abs() as i64
        } else {
            at
        } as usize;
        [
            src[at] as u32,
            src[at + 1] as u32,
            src[at + 2] as u32,
            src[at + 3] as u32,
        ]
    };
    let mut out = [0u8; FAVICON_SIZE * FAVICON_SIZE * 4];
    for dy in 0..FAVICON_SIZE as u32 {
        let y0 = dy * h / FAVICON_SIZE as u32;
        let y1 = ((dy + 1) * h / FAVICON_SIZE as u32).max(y0 + 1).min(h);
        for dx in 0..FAVICON_SIZE as u32 {
            let x0 = dx * w / FAVICON_SIZE as u32;
            let x1 = ((dx + 1) * w / FAVICON_SIZE as u32).max(x0 + 1).min(w);
            let (mut b, mut g, mut r, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = pixel(x, y);
                    let alpha = p[3] as u64;
                    b += p[0] as u64 * alpha;
                    g += p[1] as u64 * alpha;
                    r += p[2] as u64 * alpha;
                    a += alpha;
                    n += 1;
                }
            }
            let at = (dy as usize * FAVICON_SIZE + dx as usize) * 4;
            if a > 0 && n > 0 {
                // Premultiplied: kanal * alfa / 255, dirata-rata
                // per piksel sumber.
                out[at] = (b / (255 * n)) as u8;
                out[at + 1] = (g / (255 * n)) as u8;
                out[at + 2] = (r / (255 * n)) as u8;
                out[at + 3] = (a / n) as u8;
            }
        }
    }
    Some(out)
}

/// Maks operation unduhan WebView2 yang ditahan buat jeda/
/// lanjutkan/batalkan: lebih dari ini yang tertua dilepas,
/// unduhannya sendiri tetap jalan, cuma tidak bisa dijeda
/// atau dibatalkan dari panel dan panel bilang begitu.
pub const MAX_DOWNLOAD_OPERATIONS: usize = 32;

/// Persen unduhan buat panel: hanya ada kalau totalnya
/// diketahui (total > 0). Total tidak diketahui berarti
/// tidak ada persen karangan, pemanggil menampilkan byte
/// diterima saja. Hasil selalu 0..=100, byte diterima di
/// luar rentang (negatif/kelebihan) dijepit.
pub fn download_percent(received: i64, total: i64) -> Option<u32> {
    if total <= 0 {
        return None;
    }
    let received = received.clamp(0, total) as i128;
    Some((received * 100 / total as i128) as u32)
}

/// Ukuran byte ringkas buat baris unduhan: B/KB/MB/GB/TB,
/// satu desimal yang dibuang kalau nol. Negatif dianggap 0.
pub fn format_bytes(bytes: i64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes.max(0) as f64;
    let mut unit = 0;
    // Ambang 1023.95: nilai yang dibulatkan satu desimal
    // jadi 1024.0 naik satuan, bukan tampil "1024.0 KB".
    while value >= 1023.95 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} B", bytes.max(0))
    } else {
        let text = format!("{value:.1}");
        format!("{} {}", text.strip_suffix(".0").unwrap_or(&text), UNITS[unit])
    }
}

/// Kecepatan unduhan buat panel: sampel byte diterima dari
/// operation WebView2 yang memang sudah dibaca tiap tick,
/// minimal 500 ms antar sampel yang diterima, ring sampel
/// 5 detik terakhir, dan EWMA alpha 0,3 supaya angka tidak
/// melonjak-lonjak tiap tick. Nol timer/proses/renderer/
/// fetch baru: pemanggil hanya menyampel saat panel Unduhan
/// terbuka dan unduhannya berjalan. Jeda, terminal, byte
/// mundur, atau celah sampel lebih dari jendela (panel lama
/// tertutup, lanjut sesudah jeda) mereset jendela, jadi
/// kecepatan sesudah lanjut tidak melonjak dari byte lama.
/// Entri privat/Sekali Pakai memakai jalur yang sama persis
/// dan tidak meninggalkan catatan baru: tracker ini memori
/// sesi saja seperti daftar unduhannya.
pub const DOWNLOAD_SPEED_MIN_SAMPLE_MS: u64 = 500;
pub const DOWNLOAD_SPEED_WINDOW_MS: u64 = 5_000;
pub const DOWNLOAD_SPEED_EWMA_ALPHA: f64 = 0.3;
/// ETA hanya tampil bila byte benar-benar bertambah dalam
/// rentang ini; unduhan macet tidak dijanjikan sisa waktu
/// dari kecepatan lama yang sudah basi.
pub const DOWNLOAD_SPEED_PROGRESS_FRESH_MS: u64 = 3_000;

#[derive(Clone, Debug, Default)]
pub struct DownloadSpeed {
    /// Ring (ms monoton, byte diterima); sampel minimal
    /// 500 ms dan jendela 5 detik membatasinya ~11 entri.
    samples: Vec<(u64, i64)>,
    ewma_bps: Option<f64>,
    last_progress_ms: Option<u64>,
}

impl DownloadSpeed {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Satu sampel dari tick yang sudah ada. State selain
    /// "jalan" (jeda/selesai/gagal/dibatalkan/asing) mereset:
    /// label jeda yang tampil, bukan ETA basi, dan lanjut
    /// sesudahnya mulai dari garis dasar baru.
    pub fn observe(&mut self, state: &str, received: i64, now_ms: u64) {
        if state != "jalan" {
            self.reset();
            return;
        }
        let received = received.max(0);
        let Some(&(last_ms, last_received)) = self.samples.last() else {
            self.samples.push((now_ms, received));
            return;
        };
        if received < last_received {
            // Byte mundur (unduhan mulai ulang): garis dasar
            // baru, bukan kecepatan negatif/karangan.
            self.reset();
            self.samples.push((now_ms, received));
            return;
        }
        let dt = now_ms.saturating_sub(last_ms);
        if dt < DOWNLOAD_SPEED_MIN_SAMPLE_MS {
            // Terlalu rapat: garis dasar dipertahankan, delta
            // byte-nya ikut sampel berikutnya yang diterima.
            return;
        }
        if dt > DOWNLOAD_SPEED_WINDOW_MS {
            // Celah panjang: rata-rata lama tidak sah lagi,
            // mulai menghitung dari sampel ini.
            self.reset();
            self.samples.push((now_ms, received));
            return;
        }
        let delta = received - last_received;
        let instant = delta as f64 * 1000.0 / dt as f64;
        self.ewma_bps = Some(match self.ewma_bps {
            None => instant,
            Some(ewma) => {
                DOWNLOAD_SPEED_EWMA_ALPHA * instant
                    + (1.0 - DOWNLOAD_SPEED_EWMA_ALPHA) * ewma
            }
        });
        if delta > 0 {
            self.last_progress_ms = Some(now_ms);
        }
        self.samples.push((now_ms, received));
        self.samples
            .retain(|(t, _)| now_ms.saturating_sub(*t) <= DOWNLOAD_SPEED_WINDOW_MS);
    }

    /// Kecepatan halus byte/detik; None berarti masih
    /// menghitung (belum ada dua sampel yang diterima).
    pub fn bps(&self) -> Option<f64> {
        self.ewma_bps
    }
}

/// Sisa detik perkiraan: hanya bila total diketahui, masih
/// ada sisa byte, kecepatan positif, dan byte bertambah
/// baru-baru ini. Di luar itu None, bukan angka karangan.
pub fn download_eta_secs(
    speed: &DownloadSpeed,
    received: i64,
    total: i64,
    now_ms: u64,
) -> Option<u64> {
    let bps = speed.bps()?;
    if !bps.is_finite() || bps <= 0.0 || total <= 0 || received < 0 || received >= total {
        return None;
    }
    let fresh = speed
        .last_progress_ms
        .is_some_and(|t| now_ms.saturating_sub(t) <= DOWNLOAD_SPEED_PROGRESS_FRESH_MS);
    if !fresh {
        return None;
    }
    Some((((total - received) as f64) / bps).ceil() as u64)
}

/// Kecepatan ringkas B/KB/MB/GB/TB per detik, satu desimal
/// yang dibuang kalau nol; pemisah desimal koma untuk
/// bahasa Indonesia dan titik untuk Inggris, mengikuti
/// label panel. Negatif/NaN tampil 0 B/s.
pub fn format_download_speed(bps: f64, en: bool) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut value = if bps.is_finite() { bps.max(0.0) } else { 0.0 };
    let mut unit = 0;
    while value >= 1023.95 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} B/s", value.round() as u64)
    } else {
        let text = format!("{value:.1}");
        let text = text.strip_suffix(".0").unwrap_or(&text);
        let text = if en {
            text.to_string()
        } else {
            text.replace('.', ",")
        };
        format!("{text} {}/s", UNITS[unit])
    }
}

/// Sisa waktu ringkas: MM:SS di bawah sejam, H:MM:SS di
/// atasnya.
pub fn format_download_eta(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Segmen kecepatan baris panel, maks ~36 huruf, mis.
/// "1,2 MB/s · ETA 03:20". Hanya unduhan berjalan yang
/// punya segmen: jeda diganti label jeda barisnya sendiri,
/// terminal tidak menampilkan kecepatan basi. Awalnya
/// "menghitung kecepatan…" sampai sampel kedua diterima;
/// ETA hanya ikut bila download_eta_secs mengizinkan.
pub fn download_speed_label(
    speed: &DownloadSpeed,
    state: &str,
    received: i64,
    total: i64,
    now_ms: u64,
    en: bool,
) -> String {
    if state != "jalan" {
        return String::new();
    }
    let Some(bps) = speed.bps() else {
        return if en {
            "calculating speed…".into()
        } else {
            "menghitung kecepatan…".into()
        };
    };
    let mut label = format_download_speed(bps, en);
    if let Some(secs) = download_eta_secs(speed, received, total, now_ms) {
        label.push_str(" · ETA ");
        label.push_str(&format_download_eta(secs));
    }
    label
}

/// Keputusan klik baris panel Unduhan dari state entri dan
/// CanResume operation-nya. State persis string entri di
/// main.rs: jalan/jeda/selesai/gagal/dibatalkan. Jeda yang
/// tidak bisa dilanjutkan, gagal, dibatalkan, dan state
/// asing tidak membuka apa pun dari baris utamanya;
/// membatalkan jalan/jeda lewat baris "Batalkan unduhan"
/// di bawahnya, bukan klik baris utama.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadClick {
    Pause,
    Resume,
    OpenFolder,
    Nothing,
}

pub fn download_click_action(state: &str, can_resume: bool) -> DownloadClick {
    match state {
        "jalan" => DownloadClick::Pause,
        "jeda" if can_resume => DownloadClick::Resume,
        "selesai" => DownloadClick::OpenFolder,
        _ => DownloadClick::Nothing,
    }
}

/// Entri unduhan terminal (selesai/gagal/dibatalkan)
/// boleh dihapus dari daftar panel dan ikut dibersihkan;
/// berjalan/jeda tidak, supaya hapus entri tidak pernah
/// jadi pembatalan terselubung dan operation-nya tidak
/// dilepas. Berkas di disk (termasuk parsial yang mungkin
/// tertinggal sesudah batal) tidak pernah ikut terhapus
/// oleh hapus entri.
pub fn download_terminal(state: &str) -> bool {
    matches!(state, "selesai" | "gagal" | "dibatalkan")
}

/// Entri unduhan aktif (berjalan/jeda) yang boleh
/// dibatalkan dari panel lewat baris "Batalkan unduhan"
/// di bawahnya. Selesai/gagal/dibatalkan dan state asing
/// tidak pernah dibatalkan; jeda yang tidak bisa
/// dilanjutkan tetap boleh dibatalkan karena batal tidak
/// butuh dukungan lanjut dari server.
pub fn download_cancelable(state: &str) -> bool {
    matches!(state, "jalan" | "jeda")
}

/// Entri unduhan yang boleh dicoba lagi dari panel lewat
/// baris "Coba lagi" di bawahnya: gagal dan dibatalkan
/// sama-sama, karena keduanya mungkin perlu dimulai
/// ulang secara sengaja. Selesai tidak (berkasnya sudah
/// ada), berjalan/jeda tidak (unduhannya masih hidup),
/// state asing tidak. Coba lagi adalah unduhan baru dari
/// URL tersimpan, bukan melanjutkan byte parsial lama.
pub fn download_retryable(state: &str) -> bool {
    matches!(state, "gagal" | "dibatalkan")
}

/// URL tersimpan yang boleh dicoba lagi: hanya http dan
/// https. Skema lain (file, data, blob, javascript,
/// skema khusus aplikasi) tidak pernah dimulai ulang
/// dari panel, entri tetap gagal/dibatalkan apa adanya.
pub fn download_retry_url_ok(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Entri unduhan yang berkasnya boleh dibuka dari panel
/// lewat baris "Buka berkas"/"Buka folder" di bawahnya:
/// hanya selesai. Berjalan/jeda berkasnya belum utuh,
/// gagal/dibatalkan berkasnya parsial atau tidak ada,
/// state asing tidak pernah dibuka.
pub fn download_openable(state: &str) -> bool {
    state == "selesai"
}

/// Baris panel Unduhan: baris "Bersihkan yang selesai,
/// gagal, dan dibatalkan" di paling atas hanya bila ada
/// entri terminal, lalu tiap entri satu baris utama,
/// entri aktif satu baris "Batalkan unduhan" tepat di
/// bawahnya, entri selesai baris "Buka berkas" lalu
/// "Buka folder" lalu "Hapus dari daftar" tepat di
/// bawahnya, dan entri gagal/dibatalkan satu baris "Coba
/// lagi" lalu satu baris "Hapus dari daftar" tepat di
/// bawahnya (aksi paling sering dulu, destruktif
/// terakhir). `pos` posisi tampil (terbaru dulu).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadPanelRow {
    Clear,
    Main(usize),
    Cancel(usize),
    OpenFile(usize),
    OpenFolder(usize),
    Retry(usize),
    Delete(usize),
}

/// Petakan baris panel ke entri tampil dari state-nya
/// urutan tampil (terbaru dulu). Tanpa entri terminal
/// tidak ada baris bersihkan, jadi konfirmasi kosong
/// tidak pernah bisa dipersenjatai. Baris di luar
/// daftar None: pemanggil tidak melakukan apa-apa.
pub fn download_panel_row(row: usize, states: &[&str]) -> Option<DownloadPanelRow> {
    let mut at = 0usize;
    if states.iter().any(|st| download_terminal(st)) {
        if row == 0 {
            return Some(DownloadPanelRow::Clear);
        }
        at = 1;
    }
    for (pos, state) in states.iter().enumerate() {
        if row == at {
            return Some(DownloadPanelRow::Main(pos));
        }
        at += 1;
        if download_cancelable(state) {
            if row == at {
                return Some(DownloadPanelRow::Cancel(pos));
            }
            at += 1;
        } else if download_terminal(state) {
            if download_openable(state) {
                if row == at {
                    return Some(DownloadPanelRow::OpenFile(pos));
                }
                at += 1;
                if row == at {
                    return Some(DownloadPanelRow::OpenFolder(pos));
                }
                at += 1;
            } else if download_retryable(state) {
                if row == at {
                    return Some(DownloadPanelRow::Retry(pos));
                }
                at += 1;
            }
            if row == at {
                return Some(DownloadPanelRow::Delete(pos));
            }
            at += 1;
        }
    }
    None
}

/// Tunjuk entri unduhan asli dari kunci persisnya (nama,
/// path, state, url) dan syarat state-nya: indeks render
/// terakhir dipakai hanya bila kunci persisnya masih
/// entri itu dan state-nya memenuhi syarat; daftar
/// bergeser dicari kunci persisnya dan hanya diterima
/// bila tunggal dan memenuhi syarat. Duplikat persis
/// yang bergeser ditolak, bukan ditebak, jadi klik kedua
/// tidak pernah mengenai entri lain.
fn download_exact_target(
    entries: &[(&str, &str, &str, &str)],
    index: usize,
    key: (&str, &str, &str, &str),
    state_ok: fn(&str) -> bool,
) -> Option<usize> {
    if entries.get(index) == Some(&key) && state_ok(key.2) {
        return Some(index);
    }
    let mut found = None;
    for (i, e) in entries.iter().enumerate() {
        if *e == key && state_ok(e.2) {
            if found.is_some() {
                return None;
            }
            found = Some(i);
        }
    }
    found
}

/// Target hapus dari daftar: hanya entri terminal
/// (selesai/gagal/dibatalkan) berkunci persis.
pub fn download_delete_target(
    entries: &[(&str, &str, &str, &str)],
    index: usize,
    key: (&str, &str, &str, &str),
) -> Option<usize> {
    download_exact_target(entries, index, key, download_terminal)
}

/// Target batalkan dari panel: hanya entri aktif
/// (berjalan/jeda) berkunci persis. Entri yang sudah
/// selesai/gagal/dibatalkan sesudah konfirmasi
/// dipersenjatai, bergeser sebagai duplikat persis, atau
/// hilang tidak pernah dibatalkan dan tidak dialihkan ke
/// entri lain; pemanggil jujur bilang tidak ada yang
/// dibatalkan.
pub fn download_cancel_target(
    entries: &[(&str, &str, &str, &str)],
    index: usize,
    key: (&str, &str, &str, &str),
) -> Option<usize> {
    download_exact_target(entries, index, key, download_cancelable)
}

/// Target coba lagi dari panel: hanya entri gagal/
/// dibatalkan berkunci persis. Entri yang sudah berubah
/// state, bergeser sebagai duplikat persis, atau hilang
/// tidak pernah dicoba lagi dan tidak dialihkan ke
/// entri lain; pemanggil jujur bilang tidak ada yang
/// dimulai.
pub fn download_retry_target(
    entries: &[(&str, &str, &str, &str)],
    index: usize,
    key: (&str, &str, &str, &str),
) -> Option<usize> {
    download_exact_target(entries, index, key, download_retryable)
}

/// Target buka berkas/folder dari panel: hanya entri
/// selesai berkunci persis. Entri yang berubah state,
/// bergeser sebagai duplikat persis, atau hilang tidak
/// pernah dibuka dan tidak dialihkan ke entri lain;
/// pemanggil jujur bilang tidak ada yang dibuka.
pub fn download_open_target(
    entries: &[(&str, &str, &str, &str)],
    index: usize,
    key: (&str, &str, &str, &str),
) -> Option<usize> {
    download_exact_target(entries, index, key, download_openable)
}

/// Berkas unduhan yang membukanya bisa menjalankan
/// program, skrip, makro, atau penginstal, jadi baris
/// "Buka berkas" meminta konfirmasi klik kedua dulu
/// (labelnya "Buka berkas…" plus peringatan) dan tidak
/// pernah membuka sekali klik. Ekstensi terakhir yang
/// menentukan, huruf besar/kecil diabaikan, dan titik/
/// spasi di ujung nama dibuang dulu seperti Windows
/// memperlakukan nama berkas, jadi `jahat.exe.` dan
/// `jahat.exe ` tetap berisiko. Nama dengan `:` (jalur
/// alternate data stream) atau karakter kontrol juga
/// berisiko. Dokumen/media biasa tidak.
pub fn download_file_risky(name: &str) -> bool {
    if name.contains(':') || name.chars().any(|c| c.is_control()) {
        return true;
    }
    let trimmed = name.trim_end_matches(['.', ' ']);
    let Some((_, ext)) = trimmed.rsplit_once('.') else {
        return false;
    };
    if ext.is_empty() || ext.contains(['/', '\\']) {
        return false;
    }
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "exe"
            | "msi"
            | "msix"
            | "appx"
            | "bat"
            | "cmd"
            | "ps1"
            | "vbs"
            | "vbe"
            | "js"
            | "jse"
            | "wsf"
            | "wsh"
            | "scr"
            | "com"
            | "reg"
            | "lnk"
            | "url"
            | "iso"
            | "img"
            | "jar"
            | "msc"
            | "cpl"
            | "hta"
            | "html"
            | "htm"
            | "svg"
            | "docm"
            | "dotm"
            | "xlsm"
            | "xltm"
            | "xlam"
            | "pptm"
            | "potm"
            | "ppam"
            | "sldm"
    )
}

/// Keputusan klik "Buka berkas" dari state entri,
/// keberadaan berkas biasa di lokasi tercatat saat
/// diklik, keberisikoan jenisnya, dan apakah konfirmasi
/// berkas berisiko sudah dipersenjatai klik pertama.
/// Berkas hilang tidak pernah membuka apa pun dan entri
/// tidak dihapus otomatis; berkas berisiko tanpa
/// konfirmasi hanya mempersenjatai peringatan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadOpenFile {
    Open,
    ConfirmRisky,
    Missing,
    Nothing,
}

pub fn download_open_file_decision(
    state: &str,
    present: bool,
    risky: bool,
    armed: bool,
) -> DownloadOpenFile {
    if !download_openable(state) {
        return DownloadOpenFile::Nothing;
    }
    if !present {
        return DownloadOpenFile::Missing;
    }
    if risky && !armed {
        return DownloadOpenFile::ConfirmRisky;
    }
    DownloadOpenFile::Open
}

/// Keputusan klik "Buka folder" dari state entri dan
/// keberadaan berkas/folder di lokasi tercatat saat
/// diklik. Berkas ada: folder dibuka dengan berkas
/// terpilih. Berkas hilang tapi folder ada: folder
/// tetap dibuka dan pemanggil jujur bilang berkasnya
/// tidak ditemukan, entri ditandai hilang dan tidak
/// dihapus otomatis. Folder hilang: tidak ada yang
/// dibuka, gagal jujur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadOpenFolder {
    SelectFile,
    FolderOnly,
    FolderMissing,
    Nothing,
}

pub fn download_open_folder_decision(
    state: &str,
    file_present: bool,
    folder_present: bool,
) -> DownloadOpenFolder {
    if !download_openable(state) {
        return DownloadOpenFolder::Nothing;
    }
    if !folder_present {
        return DownloadOpenFolder::FolderMissing;
    }
    if file_present {
        DownloadOpenFolder::SelectFile
    } else {
        DownloadOpenFolder::FolderOnly
    }
}

/// Pesan berkas unduhan tidak ditemukan, dwibahasa,
/// tanpa mengarang penyebab: hanya menyatakan hasil
/// pencarian di lokasi tercatat, bukan mengklaim
/// berkasnya dihapus atau dipindah.
pub fn download_missing_file_label(en: bool) -> &'static str {
    if en {
        "Downloaded file not found at its recorded location."
    } else {
        "Berkas unduhan tidak ditemukan di lokasi tercatat."
    }
}

/// Pesan folder unduhan tidak ditemukan, dwibahasa,
/// tanpa mengarang penyebab, pasangan
/// download_missing_file_label.
pub fn download_missing_folder_label(en: bool) -> &'static str {
    if en {
        "Download folder not found at its recorded location."
    } else {
        "Folder unduhan tidak ditemukan di lokasi tercatat."
    }
}

/// Argumen Explorer buat membuka folder dengan berkas
/// terpilih: satu argumen terstruktur `/select,<path>`
/// yang diteruskan apa adanya sebagai satu argv, bukan
/// string shell, jadi spasi dan koma di path tidak
/// pernah jadi perintah lain.
pub fn download_explorer_select_arg(path: &str) -> String {
    format!("/select,{path}")
}

/// Kunci anti klik dobel buka berkas/folder: klik
/// beruntun pada entri dan aksi yang sama dalam jendela
/// ini diabaikan, jadi satu maksud membuka tidak
/// pernah membuka berkas/folder dua kali. Sesudah
/// jendelanya lewat klik berikutnya membuka lagi
/// seperti biasa.
pub const DOWNLOAD_OPEN_LOCK_MS: u64 = 2_000;

pub fn download_open_lock_active(elapsed_ms: u64) -> bool {
    elapsed_ms < DOWNLOAD_OPEN_LOCK_MS
}

/// Pisah nama berkas jadi (batang, ekstensi termasuk
/// titik): `.tar.gz`, `.tar.bz2`, dan `.tar.xz` satu
/// ekstensi, selain itu ekstensi titik terakhir. Nama
/// tanpa titik atau titik di awal (`.gitignore`) utuh
/// jadi batang tanpa ekstensi.
fn download_name_parts(name: &str) -> (&str, &str) {
    let lower = name.to_ascii_lowercase();
    for ext in [".tar.gz", ".tar.bz2", ".tar.xz"] {
        if lower.ends_with(ext) && name.len() > ext.len() {
            return name.split_at(name.len() - ext.len());
        }
    }
    match name.rfind('.') {
        Some(at) if at > 0 => name.split_at(at),
        _ => (name, ""),
    }
}

/// Nama berkas unduhan yang tidak menimpa apa pun:
/// nama dasar bebas dipakai apa adanya, nama yang
/// sudah dipakai (berkas selesai, parsial lama, atau
/// unduhan aktif lain menurut `taken`) diberi ` (1)`,
/// ` (2)`, dan seterusnya sebelum ekstensi. Nama
/// kosong, `.`, atau `..` jadi `unduhan`. Berkas lama
/// tidak pernah ditimpa, dipakai ulang, atau dihapus
/// oleh penamaan ini.
pub fn download_unique_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = if name.is_empty() || name == "." || name == ".." {
        "unduhan"
    } else {
        name
    };
    if !taken(base) {
        return base.to_string();
    }
    let (stem, ext) = download_name_parts(base);
    let mut n = 1u32;
    loop {
        let candidate = format!("{stem} ({n}){ext}");
        if !taken(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Batang nama tanpa akhiran ` (n)` hasil
/// download_unique_name, buat mencocokkan unduhan yang
/// baru mulai dengan entri coba lagi yang menunggu.
fn download_name_stem(name: &str) -> String {
    let (stem, ext) = download_name_parts(name);
    let stem = match stem.rsplit_once(" (") {
        Some((head, tail))
            if tail.ends_with(')')
                && tail[..tail.len() - 1]
                    .chars()
                    .all(|c| c.is_ascii_digit())
                && tail.len() > 1 =>
        {
            head
        }
        _ => stem,
    };
    format!("{stem}{ext}").to_lowercase()
}

/// Unduhan yang baru mulai ini milik entri coba lagi
/// yang mana: `pending` per entri (jenis tab sama,
/// URL tersimpan, nama berkas lama) urut masuk, hasil
/// indeks ke `pending`. URL persis sama menang yang
/// tertua; URL beda (redirect ke alamat bertanda
/// tangan baru) hanya diklaim bila tepat satu entri
/// sejenis yang menunggu dan batang namanya sama,
/// supaya unduhan lain yang kebetulan mulai tidak
/// pernah menggantikan entri yang salah.
pub fn download_retry_claim(
    pending: &[(bool, &str, &str)],
    url: &str,
    name: &str,
) -> Option<usize> {
    if let Some(at) = pending
        .iter()
        .position(|(same_kind, pending_url, _)| *same_kind && *pending_url == url)
    {
        return Some(at);
    }
    let mut candidates = pending
        .iter()
        .enumerate()
        .filter(|(_, (same_kind, _, _))| *same_kind);
    match (candidates.next(), candidates.next()) {
        (Some((at, (_, _, pending_name))), None)
            if download_name_stem(pending_name) == download_name_stem(name) =>
        {
            Some(at)
        }
        _ => None,
    }
}

/// Snapshot bersihkan semua: kunci persis (nama, path,
/// state, url) tiap entri terminal yang ada saat
/// konfirmasi dipersenjatai, duplikat persis dihitung
/// per salinan. Berjalan/jeda tidak pernah masuk
/// snapshot, jadi operation-nya tidak disentuh dan
/// berkas di disk (termasuk parsial gagal/dibatalkan)
/// tidak pernah dihapus oleh bersihkan daftar.
pub fn download_clear_snapshot<'a>(
    entries: &[(&'a str, &'a str, &'a str, &'a str)],
) -> Vec<(&'a str, &'a str, &'a str, &'a str)> {
    entries
        .iter()
        .filter(|e| download_terminal(e.2))
        .copied()
        .collect()
}

/// Indeks entri yang benar-benar dibersihkan saat klik
/// kedua: hanya entri snapshot, dicocokkan per kunci
/// persis dan per salinan (bukan indeks tampil), dan
/// state-nya dicek ulang terminal saat eksekusi.
/// Entri yang baru selesai/gagal/dibatalkan sesudah
/// snapshot tidak ada di snapshot jadi tetap tampil,
/// termasuk salinan duplikat persis yang baru muncul; entri
/// snapshot yang sudah hilang/berubah state dilewati.
/// Hasil urut naik; pemanggil menghapus dari belakang.
pub fn download_clear_targets(
    entries: &[(&str, &str, &str, &str)],
    snapshot: &[(&str, &str, &str, &str)],
) -> Vec<usize> {
    let mut claimed = vec![false; entries.len()];
    let mut targets = Vec::new();
    for key in snapshot {
        if !download_terminal(key.2) {
            continue;
        }
        for (i, e) in entries.iter().enumerate() {
            if !claimed[i] && e == key && download_terminal(e.2) {
                claimed[i] = true;
                targets.push(i);
                break;
            }
        }
    }
    targets.sort_unstable();
    targets
}

/// Berkas unduhan benar-benar anak langsung folder unduhan?
/// Dicek sebelum folder dibuka dari panel: path hasil yang
/// induknya bukan folder unduhan (subfolder, `..`, folder
/// lain) tidak pernah dibuka. Pemisah `/` dan `\` sama,
/// huruf besar/kecil diabaikan seperti path Windows.
pub fn download_parent_is(path: &str, dir: &str) -> bool {
    let norm = |s: &str| {
        s.replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    let path = norm(path);
    let dir = norm(dir);
    if dir.is_empty() {
        return false;
    }
    match path.rsplit_once('\\') {
        Some((parent, name)) => {
            parent == dir && !name.is_empty() && name != "." && name != ".."
        }
        None => false,
    }
}

/// Mode baca: batas isi hasil ekstraksi DOM tab aktif
/// (Fenrir). Ekstraksi hanya saat menu diklik, dari halaman
/// yang sudah termuat, nol renderer/proses baru dan tanpa
/// unduh ulang; hasilnya teks polos ke panel native, halaman
/// asal tidak diubah. Isi tidak pernah ditulis ke riwayat,
/// sesi, cache, log, atau disk, termasuk tab privat dan
/// Sekali Pakai yang boleh memakai mode ini.
pub const READER_MAX_BLOCKS: usize = 1_500;
pub const READER_MAX_TOTAL_CHARS: usize = 200_000;
pub const READER_MAX_BLOCK_CHARS: usize = 20_000;
pub const READER_MAX_TITLE_CHARS: usize = 300;
/// Pindai DOM script ekstraksi berhenti sesudah sekian
/// node elemen, jadi halaman raksasa tidak membuat menu
/// klik menggantung; host tetap memvalidasi hasil akhirnya.
pub const READER_MAX_SCANNED_NODES: usize = 25_000;
/// Kedalaman daftar bersarang yang masih diambil; lebih
/// dalam dari ini dilewati (menu pohon biasanya).
pub const READER_MAX_LIST_DEPTH: usize = 6;
/// Payload IPC mode baca ditolak sebelum parse kalau lebih
/// besar dari ini, jadi halaman jahat tidak bisa memaksa
/// host mengalokasi/mem-parse JSON raksasa. Cukup buat
/// 200.000 huruf hasil sah dalam UTF-8 plus overhead blok.
pub const READER_MAX_PAYLOAD_BYTES: usize = 1024 * 1024;
/// Ambang ketersediaan: artikel dianggap layak dibaca
/// kalau punya minimal 2 blok paragraf (p, li,
/// blockquote, atau dd definisi) dan total minimal 400
/// huruf blok teks utama (tautan dan alt gambar tidak
/// menghitung). Di
/// bawah itu panel jujur bilang mode baca tidak tersedia
/// untuk halaman ini, bukan overlay kosong atau potongan
/// menu/beranda.
pub const READER_MIN_PARAGRAPH_BLOCKS: usize = 2;
pub const READER_MIN_TOTAL_CHARS: usize = 400;
/// Tautan artikel yang dipertahankan sebagai baris bisa
/// diklik: jumlah, teks, dan alamatnya dibatasi terpisah
/// supaya halaman penuh tautan tidak membengkakkan panel.
pub const READER_MAX_LINKS: usize = 200;
pub const READER_MAX_LINK_TEXT_CHARS: usize = 300;
pub const READER_MAX_LINK_URL_CHARS: usize = 2_048;
/// Batas teks satu penanda gambar yang dihilangkan
/// (keterangan figcaption yang menyatu, atau alt bila
/// keterangan kosong): cukup buat keterangan + kredit
/// foto, tidak sampai menenggelamkan artikel. Di atas itu
/// dipotong di batas kata dengan elipsis; kredit foto di
/// ujung dipertahankan utuh bila muat (Sif/Forseti).
pub const READER_MAX_IMAGE_TEXT_CHARS: usize = 320;
/// Alt per gambar yang masih diperiksa buat penanda
/// figure banyak gambar; jumlah gambarnya sendiri tetap
/// disebut apa adanya di label, alt selebihnya tidak
/// ikut supaya payload dan panel tidak membengkak.
pub const READER_MAX_IMAGE_ALTS: usize = 20;
/// Batas jumlah gambar satu penanda figure yang dipercaya
/// dari payload; sejalan batas jumlah blok mode baca.
pub const READER_MAX_IMAGES_PER_FIGURE: usize = 1_500;
/// Catatan kaki/endnote mode baca: penanda di teks hanya
/// diakui bila tautan jangkar internalnya berpasangan
/// dengan isi catatan hasil ekstraksi yang sama; pasangan
/// dibangun dari fragment target, bukan teks label
/// penanda. Jumlah catatan dan penandanya dibatasi
/// terpisah supaya halaman penuh jangkar tidak
/// membengkakkan panel. Isi catatan hidup di memori saja
/// bersama dokumennya, tidak pernah ke disk/sesi/
/// riwayat/log, termasuk tab privat dan Sekali Pakai.
pub const READER_MAX_NOTES: usize = 200;
pub const READER_MAX_NOTE_REFS: usize = 400;
/// Batas panjang fragment/id catatan yang dipercaya dari
/// payload sesudah percent-decode; lebih panjang dari ini
/// bukan penanda yang diakui.
pub const READER_MAX_NOTE_ID_CHARS: usize = 200;
/// Batas teks atribusi kutipan (footer/cite anak langsung
/// blockquote) yang dipertahankan sebagai baris sumber
/// menempel kutipannya: cukup buat nama + karya/sumber,
/// tidak sampai menenggelamkan kutipannya. Di atas itu
/// dipotong di batas kata dengan elipsis di host.
pub const READER_MAX_QUOTE_CITE_CHARS: usize = 320;
/// Lipatan details/summary mode baca: summary anak
/// pertama details jadi baris judul lipatan berpenanda
/// chevron + garis aksen buatan UI, isinya tertutup
/// kecuali atribut open di halaman, dan klik judulnya
/// membuka/menutup di panel native yang sama. Teks
/// summary dibatasi seperti label lain, jumlah lipatan
/// dan kedalaman bersarangnya dibatasi terpisah supaya
/// halaman penuh details tidak membengkakkan panel.
/// Keadaan lipatan pilihan user hidup di memori saja
/// bersama dokumennya dan dibuang bersamanya, termasuk
/// tab privat dan Sekali Pakai; nol proses/renderer/
/// unduhan baru dan tanpa shortcut baru.
pub const READER_MAX_SUMMARY_CHARS: usize = 300;
pub const READER_MAX_FOLDS: usize = 300;
pub const READER_MAX_FOLD_DEPTH: usize = 6;
/// Blok kontak address artikel mode baca: address
/// sederhana (teks/tautan/jeda baris saja) jadi blok
/// kontak berlabel buatan UI di luar isinya, baris-baris
/// isinya dipertahankan apa adanya sesudah sanitasi.
/// Address di footer/nav/junk atau bersarang aneh turun
/// jadi paragraf biasa di script supaya isinya tidak
/// hilang. Panjang total, jumlah baris, dan panjang per
/// baris dibatasi terpisah di host supaya blok kontak
/// tidak menenggelamkan artikel. Tautan di dalamnya
/// mengikuti pola tautan mode baca yang sama: hanya
/// http/https berhost yang jadi baris bisa diklik dengan
/// host asli dan userinfo dibuang; mailto:/tel: tidak
/// pernah jadi baris bisa diklik dan tidak membuka
/// aplikasi luar, teks alamat/nomornya tetap tampil di
/// baris kontaknya. Hidup di memori saja bersama
/// dokumennya, termasuk tab privat dan Sekali Pakai;
/// nol proses/renderer/unduhan baru, tujuan tautan tidak
/// pernah dihubungi buat labelnya, dan tanpa shortcut
/// baru.
pub const READER_MAX_ADDRESS_CHARS: usize = 1_000;
pub const READER_MAX_ADDRESS_LINES: usize = 12;
pub const READER_MAX_ADDRESS_LINE_CHARS: usize = 300;
/// Tabel data sederhana artikel mode baca: satu tabel
/// terluar jadi satu blok table utuh (caption di atasnya
/// sebagai teks isi halaman yang lebih kecil dan redup di
/// panel, bukan label sistem; baris-barisnya sel per sel
/// dengan sel kosong tetap di posisi kolomnya dan baris
/// tidak rata dirapikan dengan sel kosong, tanpa
/// mengarang isi). Sel header th dibedakan visual dari td
/// dan scope aslinya hanya dipertahankan bila nilainya
/// sah (col/row/colgroup/rowgroup). Batas per tabel mana
/// yang tercapai dulu: maks READER_MAX_TABLE_ROWS baris,
/// READER_MAX_TABLE_COLS kolom, dan
/// READER_MAX_TABLE_CELLS sel; teks caption dan tiap sel
/// dibatasi terpisah di host. Tabel layout/kompleks/
/// bersarang aneh (role presentasi, sel membentang, isi
/// blok di sel, tabel di dalam sel) turun jadi paragraf
/// per baris di script supaya isinya tidak hilang dan
/// tidak dipanen dobel. Gambar di sel jadi penanda teks
/// ringkas dari alt-nya tanpa unduhan baru, tautan di sel
/// mengikuti pola tautan mode baca yang sama: hanya
/// http/https berhost yang jadi baris bisa diklik dengan
/// host asli dan userinfo dibuang, mailto:/tel: tetap
/// teks sel biasa dan tidak membuka aplikasi luar. Tabel
/// di dalam lipatan details tertutup membawa jalur
/// lipatannya seperti blok lain, jadi tidak bocor sebelum
/// lipatannya dibuka. Hidup di memori saja bersama
/// dokumennya, termasuk tab privat dan Sekali Pakai; nol
/// proses/renderer/unduhan baru dan tanpa shortcut baru.
pub const READER_MAX_TABLE_ROWS: usize = 100;
pub const READER_MAX_TABLE_COLS: usize = 12;
pub const READER_MAX_TABLE_CELLS: usize = 1_000;
pub const READER_MAX_TABLE_CAPTION_CHARS: usize = 320;
pub const READER_MAX_TABLE_CELL_CHARS: usize = 1_000;
/// Penanda gambar di satu sel tabel: jumlah alt dan
/// panjang tiap alt dibatasi terpisah supaya sel penuh
/// gambar tidak membengkakkan panel; gambarnya sendiri
/// tidak pernah dimuat.
pub const READER_MAX_TABLE_CELL_IMAGES: usize = 4;
pub const READER_MAX_TABLE_CELL_IMAGE_ALT_CHARS: usize = 120;
/// Pemisah tematik hr artikel mode baca: hr jadi blok
/// hr berteks selalu kosong di posisi dokumennya, panel
/// melukisnya sebagai garis pemisah visual buatan UI
/// selebar kolom teksnya (Pangu/Daikoku), bukan teks
/// tanda hubung atau label dari halaman. Atribut hr di
/// halaman (title, aria-label, class, id, style, dan
/// sejenisnya) tidak pernah dibaca script apalagi jadi
/// label sistem, dan teks titipan payload hr dibuang
/// host. Hr berurutan diringkas jadi satu pemisah, hr di
/// awal/akhir dokumen atau di awal/akhir isi satu
/// lipatan dibuang karena tidak memisahkan apa pun
/// (Fengbo), dan jumlah pemisah yang dipertahankan
/// dibatasi supaya halaman penuh hr tidak membengkakkan
/// panel. Hr di dalam lipatan details tertutup membawa
/// jalur lipatannya seperti blok lain, jadi tidak bocor
/// sebelum lipatannya dibuka dan tampil di posisinya
/// sesudah dibuka tanpa dobel (Bixia); hr tidak pernah
/// masuk daftar isi atau daftar catatan (Idun). Hr di
/// nav/footer/header/aside/form/dialog, junk, atau
/// ber-role presentation/none, dan hr di dalam
/// heading/summary/caption/figcaption/pre/address/
/// tabel yang rata sebagai teks wadahnya dilewati; hr di
/// sel tabel kompleks ikut posisi baris tabelnya yang
/// turun jadi paragraf, dan hr di sekitar tabel/layout
/// tetap di posisi dokumennya (Eir). Hidup di memori
/// saja bersama dokumennya, termasuk tab privat dan
/// Sekali Pakai; nol proses/renderer/unduhan baru dan
/// tanpa shortcut baru.
pub const READER_MAX_SEPARATORS: usize = 300;
/// Catatan samping aside artikel mode baca: aside
/// sederhana yang langsung di alur artikel utama dan
/// isinya dominan teks editorial singkat
/// (READER_MIN_ASIDE_CHARS..=READER_MAX_ASIDE_CHARS huruf)
/// jadi blok aside dengan label kecil buatan UI
/// "Catatan samping"/"Side note" di atas isinya, garis
/// tepi kiri, dan indentasi sebaris kolom teks (Fengbo/
/// Daikoku); judul tidak pernah dikarang dari isi
/// halaman. Aside navigasi/komplementer/sidebar/promosi,
/// aside di luar artikel utama, dan aside bersarang di
/// blockquote/li/dl/tabel/figure/heading/pre/summary/
/// caption/address/tautan tetap dibuang atau rata sebagai
/// teks wadahnya seperti sebelumnya, jadi isinya tidak
/// dipanen dobel (Pangu/Bixia). Aside di dalam details
/// tertutup tidak diekstrak sama sekali, jadi tidak
/// bocor ke panel/daftar isi/daftar catatan sebelum
/// lipatannya dibuka (Bixia). Aside yang isinya
/// mengulang paragraf artikel persis sesudah normalisasi
/// teks dibuang host (Idun), dan jumlah blok catatan
/// samping dibatasi READER_MAX_ASIDES. Tautan di dalamnya
/// mengikuti pola tautan mode baca yang sama: hanya
/// http/https berhost yang jadi baris bisa diklik dengan
/// host asli dan userinfo dibuang; mailto:/tel: tetap
/// teks biasa tidak bisa diklik (Eir). Hidup di memori
/// saja bersama dokumennya, termasuk tab privat dan
/// Sekali Pakai; nol proses/renderer/unduhan baru dan
/// tanpa shortcut baru.
pub const READER_MIN_ASIDE_CHARS: usize = 20;
pub const READER_MAX_ASIDE_CHARS: usize = 1_000;
pub const READER_MAX_ASIDES: usize = 50;
/// Rumus MathML artikel mode baca: math display=block
/// atau yang berdiri sendiri di alur artikel jadi blok
/// math dengan label kecil buatan UI "Rumus"/"Formula"
/// di atas isinya (Pangu/Fengbo/Daikoku); isinya
/// alttext bila ada, selain itu teks MathML tersanitasi
/// dengan struktur pangkat/akar/pecahan ditandai kurung
/// supaya tidak ambigu (Fengbo). Math inline di tengah
/// kalimat tetap teks sebaris di blok induknya tanpa
/// label dan tanpa memutus paragraf (Daikoku), dibatasi
/// READER_MAX_MATH_INLINE_CHARS di script; math di
/// blockquote/li/dl/tabel/aside dan wadah rata lain
/// turun jadi teks sebaris induknya sekali, tidak dobel
/// (Bixia). Tautan dan annotation-xml HTML di dalam
/// math tidak pernah jadi baris klik atau markup hidup,
/// teksnya saja sesudah sanitasi (Eir); annotation yang
/// mengulang rumus tidak ditampilkan dobel, annotation
/// hanya dipakai bila tidak ada isi rumus lain (Idun).
/// Math kosong dibuang tanpa blok kosong; math yang
/// hanya berisi gambar tidak memuat gambar/sumber luar,
/// tampil alttext-nya atau label UI rumus tidak terbaca
/// (Idun). Math di dalam lipatan details tertutup
/// membawa jalur lipatannya seperti blok lain, jadi
/// tidak bocor sebelum lipatannya dibuka. Pindai math
/// dibatasi node/kedalaman di script sebelum dirender
/// (Pangu) dan teks/jumlah bloknya dibatasi host di
/// sini. Hidup di memori saja bersama dokumennya,
/// termasuk tab privat dan Sekali Pakai; nol
/// proses/renderer/unduhan baru dan tanpa shortcut baru.
pub const READER_MAX_MATH_CHARS: usize = 1_000;
pub const READER_MAX_MATH_INLINE_CHARS: usize = 200;
pub const READER_MAX_MATHS: usize = 200;
pub const READER_MAX_MATH_NODES: usize = 200;
pub const READER_MAX_MATH_DEPTH: usize = 12;
/// Penanda media video/audio artikel mode baca: video/
/// audio yang berdiri sendiri di alur artikel jadi satu
/// blok video/audio dengan label buatan UI jujur
/// "Video — tidak dimuat di mode baca"/"Audio — tidak
/// dimuat di mode baca" di atas teks pendamping aman
/// bila ada (aria-label/title/figcaption, disanitasi
/// dan dibatasi READER_MAX_MEDIA_TEXT_CHARS di host;
/// Pangu/Fengbo/Daikoku), tanpa tombol putar, poster,
/// atau pemutar semu dan kliknya tidak pernah memuat
/// apa pun (Fengbo). Satu elemen media satu penanda
/// walau banyak source/track, dan media di figure
/// menyatu dengan caption-nya sekali, tidak dobel
/// (Pangu/Bixia). Media inline di tengah kalimat jadi
/// penanda teks sebaris di blok induknya (Pangu/Bixia);
/// media dekoratif (aria-hidden/role presentasi/
/// autoplay bisu tanpa kontrol), di nav/sidebar/
/// promosi/junk, dan di details tertutup dibuang total
/// di script jadi tidak bocor (Pangu/Bixia); media di
/// blockquote/li/dl/tabel/aside tidak dipanen dobel
/// (aside ber-media tetap dibuang seperti sebelumnya,
/// sel tabel jadi penanda teks di sel/ barisnya).
/// Isi fallback dan track di dalam media tidak pernah
/// tampil sebagai teks/tautan klik, dan src/srcset/
/// poster/track tidak pernah dibaca, ditampilkan, atau
/// dimuat (Bixia/Eir), jadi URL bertanda tangan atau
/// ber-userinfo tidak bocor ke panel/salinan/log.
/// Jumlah blok media dibatasi READER_MAX_MEDIA_BLOCKS
/// di host; kelebihannya diringkas satu blok
/// mediaextra per jalur lipatan berlabel UI jumlah
/// media lain yang tidak ditampilkan (Pangu/Daikoku).
/// Penanda media tidak masuk daftar isi/catatan dan
/// teks pendamping yang mengulang paragraf artikel
/// persis dibuang host (Idun). Hidup di memori saja
/// bersama dokumennya, termasuk tab privat dan Sekali
/// Pakai; nol proses/renderer/unduhan baru dan tanpa
/// shortcut baru.
pub const READER_MAX_MEDIA_BLOCKS: usize = 20;
pub const READER_MAX_MEDIA_TEXT_CHARS: usize = 240;
/// Batas jumlah media tambahan yang dipercaya dari
/// payload buat label ringkasan mediaextra.
pub const READER_MAX_MEDIA_EXTRA: usize = 10_000;
/// Penanda sematan iframe/embed/object artikel mode
/// baca: sematan yang berdiri sendiri di alur artikel
/// jadi satu blok embed dengan label buatan UI persis
/// "Sematan — tidak dimuat di mode baca" di atas host
/// tujuan aman bila http/https dan teks pendamping aman
/// bila ada (figcaption, lalu aria-label, lalu title;
/// disanitasi, pola kredensial alamat di dalamnya
/// dibuang, dan dibatasi READER_MAX_EMBED_TEXT_CHARS di
/// host), tanpa tombol putar/klik memuat, favicon,
/// thumbnail, atau tautan yang bisa diklik, jadi
/// kliknya tidak pernah memuat sumber luar (Fengbo).
/// Host saja yang tampil sebagai teks polos: userinfo,
/// path, query, dan fragment tidak pernah ikut, dan
/// host divalidasi ulang di host
/// (reader_embed_host) jadi payload titipan tidak bisa
/// menyelundupkan alamat penuh atau teks arah.
/// srcdoc/data:/javascript: dan skema non-http/https
/// lain tidak menampilkan host/tautan apa pun dan isi
/// srcdoc/fallback object tidak pernah dibaca atau
/// dirender (Bixia). Sematan inline di tengah kalimat
/// jadi penanda teks sebaris [sematan] berhost bila ada
/// di blok induknya, termasuk blockquote/daftar/sel
/// tabel/aside, jadi tidak dobel; sematan di figure
/// menyatu dengan caption-nya sekali. Sematan
/// dekoratif/tersembunyi/aria-hidden/presentasi/
/// pelacak 1x1, di nav/header/footer/sidebar/promosi/
/// junk, dan di details tertutup dibuang total di
/// script jadi tidak bocor (Pangu/Bixia); sematan di
/// dalam sematan lain hanya yang terluar yang dihitung.
/// Jumlah blok embed dibatasi READER_MAX_EMBED_BLOCKS
/// di host; kelebihannya diringkas satu blok
/// embedextra per jalur lipatan berlabel UI jumlah
/// sematan lain yang tidak ditampilkan. Penanda
/// sematan tidak masuk daftar isi/catatan dan teks
/// pendamping yang mengulang paragraf artikel persis
/// dibuang host. Hidup di memori saja bersama
/// dokumennya, termasuk tab privat dan Sekali Pakai;
/// nol proses/renderer/unduhan baru dan tanpa shortcut
/// baru.
pub const READER_MAX_EMBED_BLOCKS: usize = 20;
pub const READER_MAX_EMBED_TEXT_CHARS: usize = 240;
/// Batas jumlah sematan tambahan yang dipercaya dari
/// payload buat label ringkasan embedextra.
pub const READER_MAX_EMBED_EXTRA: usize = 10_000;

/// Alasan mode baca tidak tersedia, dari script ekstraksi
/// (allowlist, divalidasi host) atau keadaan tab. Labelnya
/// jujur per alasan; halaman tidak pernah diubah dan isi
/// di balik login/paywall/iframe tidak pernah diambil.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReaderUnavailable {
    /// Isi utama tidak ketemu atau di bawah ambang.
    #[default]
    NoArticle,
    /// Halaman masuk: ada formulir kata sandi terlihat dan
    /// isi artikelnya tidak cukup; nilai formulir tidak
    /// pernah disalin.
    Login,
    /// Isi hanya ada di iframe yang tidak dibaca script;
    /// URL iframe tidak pernah di-fetch sebagai jalan pintas.
    Iframe,
}

/// Satu sel tabel data sederhana mode baca, sudah
/// disanitasi dan dibatasi host. `header` hanya buat th,
/// `scope` hanya nilai scope sah th (col/row/colgroup/
/// rowgroup, huruf kecil), `images` alt gambar di sel itu
/// buat penanda teks ringkas (gambar tidak pernah
/// dimuat). Sel kosong teksnya kosong dan posisinya
/// dipertahankan; penanda kosongnya buatan UI di panel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReaderTableCell {
    pub text: String,
    pub header: bool,
    pub scope: String,
    pub images: Vec<String>,
}

/// Satu baris tabel data sederhana mode baca; jumlah
/// selnya sudah dirapikan host ke jumlah kolom tabelnya
/// (baris pendek ditambah sel kosong di ujung, tanpa
/// mengarang isi).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReaderTableRow {
    pub cells: Vec<ReaderTableCell>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReaderBlock {
    /// Jenis blok allowlist: h1-h6, p, li, blockquote,
    /// qcite (atribusi footer/cite anak langsung
    /// blockquote, baris sumber berlabel buatan UI yang
    /// menempel sesudah kutipannya; hanya diakui persis
    /// sesudah blockquote, lihat
    /// normalize_reader_quote_citations), pre,
    /// dt (istilah daftar definisi, tebal rata kiri) dan
    /// dd (definisinya, menjorok; pasangan dt/dd hanya
    /// diakui berkelompok dt diikuti dd, lihat
    /// normalize_reader_definition_lists),
    /// summary (judul lipatan details, hanya summary anak
    /// pertama details yang sah; summary tambahan/bukan
    /// anak pertama turun jadi p biasa di script dan
    /// summary tanpa isi lipatan turun jadi p di host,
    /// lihat normalize_reader_folds),
    /// address (blok kontak address artikel sederhana:
    /// teksnya baris-baris kontak yang dipertahankan,
    /// label Kontak/Contact-nya buatan UI di luar isi
    /// jadi isi halaman tidak bisa menyamar jadi label
    /// sistem; address di footer/nav/junk atau bersarang
    /// aneh turun jadi p biasa di script, tautan
    /// http/https di dalamnya baris a sesudahnya dengan
    /// host asli dan userinfo dibuang, mailto:/tel:
    /// tetap teks biasa tidak bisa diklik),
    /// table (tabel data sederhana terluar sebagai satu
    /// blok utuh: caption isi halaman di `table_caption`
    /// tampil di atas tabelnya lebih kecil dan redup,
    /// baris/selnya di `table_rows` dengan th dibedakan
    /// visual dari td dan scope sahnya dipertahankan,
    /// sel kosong tetap di posisi kolomnya, baris tidak
    /// rata dirapikan host; teks `text` bentuk ratanya
    /// buat hitungan batas/ketersediaan. Tabel layout/
    /// kompleks/bersarang aneh sudah turun jadi paragraf
    /// per baris di script, tautan http/https di sel jadi
    /// baris a sesudahnya dengan host asli dan userinfo
    /// dibuang, mailto:/tel: tetap teks sel biasa, gambar
    /// di sel penanda teks ringkas tanpa unduhan),
    /// hr (pemisah tematik: teksnya selalu kosong karena
    /// garis pemisahnya dilukis UI selebar kolom teks,
    /// atribut halaman tidak pernah jadi label; yang
    /// berurutan diringkas satu dan yang di awal/akhir
    /// dokumen atau isi lipatan dibuang host, lihat
    /// normalize_reader_separators),
    /// aside (catatan samping aside artikel sederhana
    /// yang langsung di alur artikel utama: teksnya isi
    /// editorial singkatnya, label kecil "Catatan
    /// samping"/"Side note"-nya buatan UI di luar isi
    /// jadi isi halaman tidak bisa menyamar jadi label
    /// sistem dan judul tidak dikarang dari isi halaman;
    /// aside navigasi/komplementer/sidebar/promosi atau
    /// bersarang aneh sudah dibuang/rata di script,
    /// aside yang mengulang paragraf artikel persis
    /// dibuang host, tautan http/https di dalamnya baris
    /// a sesudahnya dengan host asli dan userinfo
    /// dibuang, mailto:/tel: tetap teks biasa tidak bisa
    /// diklik),
    /// math (rumus MathML display=block atau berdiri
    /// sendiri di alur artikel: teksnya alttext atau
    /// teks MathML tersanitasi, label kecil
    /// "Rumus"/"Formula"-nya buatan UI di luar isi jadi
    /// isi halaman tidak bisa menyamar jadi label
    /// sistem; math inline dan math bersarang di wadah
    /// rata sudah jadi teks sebaris induknya di script,
    /// tautan/annotation-xml di dalamnya teks saja tidak
    /// pernah jadi baris klik, math kosong dibuang, dan
    /// math hanya-gambar berteks kosong dengan
    /// image_count 1 tampil berlabel UI rumus tidak
    /// terbaca tanpa memuat sumber luar),
    /// video/audio (penanda media berdiri sendiri di
    /// artikel: teksnya teks pendamping aman dari
    /// aria-label/title/figcaption yang sudah disanitasi
    /// dan dibatasi host, boleh kosong, label jujur
    /// "Video/Audio — tidak dimuat di mode baca"-nya
    /// buatan UI di luar isi jadi isi halaman tidak bisa
    /// menyamar jadi label sistem dan bloknya tidak
    /// tampak/berperilaku seperti bisa diputar; media
    /// inline/dekoratif/nav/sidebar/promosi/details
    /// tertutup sudah jadi penanda sebaris atau dibuang
    /// di script, fallback/track/src/poster tidak pernah
    /// tampil atau dimuat), mediaextra (ringkasan
    /// kelebihan blok media di atas batas host: teksnya
    /// selalu kosong karena label jumlahnya buatan UI,
    /// jumlah media tambahannya di `image_count`),
    /// embed (penanda sematan iframe/embed/object
    /// berdiri sendiri di artikel: teksnya teks
    /// pendamping aman dari figcaption/aria-label/title
    /// yang sudah disanitasi dan dibatasi host, boleh
    /// kosong, host tujuan http/https-nya di
    /// `embed_host` sebagai teks polos bukan tautan,
    /// label "Sematan — tidak dimuat di mode baca"-nya
    /// buatan UI di luar isi jadi isi halaman tidak bisa
    /// menyamar jadi label sistem dan bloknya tidak
    /// tampak/berperilaku seperti bisa dimuat; sematan
    /// inline/dekoratif/nav/sidebar/promosi/details
    /// tertutup sudah jadi penanda sebaris atau dibuang
    /// di script, isi srcdoc/fallback dan alamat penuh
    /// tidak pernah tampil atau dimuat), embedextra
    /// (ringkasan kelebihan blok embed di atas batas
    /// host: teksnya selalu kosong karena label
    /// jumlahnya buatan UI, jumlah sematan tambahannya
    /// di `image_count`),
    /// img (penanda gambar dihilangkan; teks = keterangan
    /// figcaption yang menyatu ke penanda, atau alt bila
    /// keterangan kosong, sudah disanitasi dan dibatasi,
    /// boleh kosong; gambarnya sendiri tidak pernah
    /// dimuat/di-fetch), a (tautan artikel yang bisa
    /// diklik, teks tautannya, alamat di `url`), fnref
    /// (penanda catatan kaki/endnote sesudah blok yang
    /// memuatnya; teks selalu kosong karena labelnya
    /// buatan UI, fragment targetnya di `note_id`), dan
    /// fn (isi catatan hasil ekstraksi, teksnya sudah
    /// disanitasi, id elemennya di `note_id`).
    pub kind: String,
    pub text: String,
    /// Jumlah gambar yang diwakili penanda img, atau
    /// jumlah media/sematan tambahan yang diringkas blok
    /// mediaextra/embedextra: 1 buat
    /// gambar tunggal, lebih buat satu figure berisi
    /// banyak gambar yang jadi satu penanda. Blok math
    /// hanya-gambar berteks kosong juga 1 (gambarnya
    /// tidak pernah dimuat, label tidak terbacanya
    /// buatan UI). Jenis blok lain selalu 0. Hidup di
    /// memori saja bersama
    /// dokumen mode baca, tidak pernah ke disk/sesi/
    /// riwayat/log (Skadi).
    pub image_count: usize,
    /// Alamat tujuan hanya buat blok a yang sudah lolos
    /// reader_link_url; jenis lain selalu kosong. Userinfo
    /// tidak pernah ikut, jadi kata sandi/nama pengguna di
    /// alamat halaman tidak terbawa ke panel atau navigasi.
    pub url: String,
    /// Host tujuan hanya buat blok embed yang alamatnya
    /// http/https, sudah divalidasi reader_embed_host:
    /// host saja tanpa userinfo/path/query/fragment,
    /// tampil sebagai teks polos dan tidak pernah jadi
    /// tautan atau dimuat. Jenis lain dan sematan
    /// srcdoc/data:/javascript:/non-http/https selalu
    /// kosong.
    pub embed_host: String,
    /// Fragment target buat blok fnref dan id elemen buat
    /// blok fn, sudah percent-decode dan disanitasi host
    /// (tanpa spasi/kontrol/bidi); jenis lain selalu
    /// kosong. Pasangan penanda-catatan dibangun dari
    /// nilai ini persis (peka huruf besar/kecil seperti id
    /// HTML), tidak pernah dari teks label penanda.
    pub note_id: String,
    /// Id lipatan hanya buat blok summary yang sah
    /// (1..=READER_MAX_FOLDS, unik di dokumen); jenis
    /// lain selalu 0. Isi lipatan menunjuk id ini lewat
    /// `fold_path`, bukan lewat teks summary-nya.
    pub fold_id: usize,
    /// Keadaan awal lipatan dari atribut open details di
    /// halaman, hanya buat blok summary. Pilihan user di
    /// panel menimpanya di memori saja.
    pub fold_open: bool,
    /// Lipatan leluhur yang memuat blok ini, luar ke
    /// dalam, maks READER_MAX_FOLD_DEPTH. Buat summary
    /// isinya leluhur di luar lipatannya sendiri, jadi
    /// judul tetap tampil saat lipatannya tertutup tapi
    /// ikut tersembunyi bila lipatan luarnya tertutup.
    /// Blok tampil hanya bila semua lipatan di jalur ini
    /// terbuka; itu berlaku sama buat tautan, gambar,
    /// heading, penanda/isi catatan, dl, dan blockquote
    /// di dalam lipatan tertutup, jadi tidak ada yang
    /// bocor ke daftar isi/daftar catatan/baris klik
    /// sebelum lipatannya dibuka, dan tidak ada isi yang
    /// dipanen dobel. Tautan di dalam summary jalurnya
    /// jalur summary itu sendiri (tanpa lipatannya), jadi
    /// tetap tampil dan kliknya mengikuti tautan, bukan
    /// membuka lipatan.
    pub fold_path: Vec<usize>,
    /// Caption tabel hanya buat blok table: teks caption
    /// isi halaman yang sudah disanitasi dan dibatasi
    /// host, tampil di atas tabelnya lebih kecil dan
    /// redup rata kiri; bukan label sistem, jadi isinya
    /// tetap terbaca sebagai isi halaman. Jenis lain
    /// selalu kosong.
    pub table_caption: String,
    /// Baris/sel tabel hanya buat blok table, sudah
    /// dibatasi baris/kolom/sel mana yang tercapai dulu
    /// dan dirapikan host; jenis lain selalu kosong.
    /// Hidup di memori saja bersama dokumen mode baca,
    /// tidak pernah ke disk/sesi/riwayat/log.
    pub table_rows: Vec<ReaderTableRow>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReaderDoc {
    pub title: String,
    pub blocks: Vec<ReaderBlock>,
    /// True kalau ada blok/judul yang dipotong batas atau
    /// blok dibuang karena batas jumlah/total tercapai;
    /// panel menampilkan penanda terpotong.
    pub truncated: bool,
    /// Alasan bila isi di bawah ambang; diabaikan kalau
    /// dokumennya layak tampil.
    pub unavailable: ReaderUnavailable,
    /// True kalau audio/video halaman sedang jalan di
    /// bawah panel; panel menyebutnya apa adanya karena
    /// halaman asal memang tidak dibekukan.
    pub media_active: bool,
}

/// Bersihkan teks tak tepercaya dari halaman buat panel
/// native: karakter kontrol dan override arah teks
/// (bidi-override, penanda arah, zero-width, soft hyphen,
/// BOM) dibuang, spasi diringkas. keep_lines buat blok pre:
/// baris baru dipertahankan (maks dua berurutan), tab jadi
/// spasi. Hasil dipotong ke max_chars huruf; nilai kedua
/// true kalau pemotongan terjadi.
pub fn sanitize_reader_text(raw: &str, max_chars: usize, keep_lines: bool) -> (String, bool) {
    let mut cleaned = String::with_capacity(raw.len().min(max_chars * 4 + 16));
    for c in raw.chars() {
        match c {
            '\u{061c}' | '\u{00ad}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
            | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}' => {}
            '\t' => cleaned.push(' '),
            '\n' if keep_lines => cleaned.push('\n'),
            c if c.is_control() => {}
            c => cleaned.push(c),
        }
    }
    let collapsed = if keep_lines {
        let mut lines: Vec<&str> = Vec::new();
        for line in cleaned.lines() {
            // Indentasi pre dipertahankan, ujung kanan saja
            // yang dipangkas.
            let line = line.trim_end();
            if line.trim().is_empty() {
                // Baris kosong berurutan jadi satu, dan
                // tidak pernah di awal.
                if !lines.is_empty() && lines.last() != Some(&"") {
                    lines.push("");
                }
            } else {
                lines.push(line);
            }
        }
        while lines.last() == Some(&"") {
            lines.pop();
        }
        lines.join("\n")
    } else {
        cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    if collapsed.chars().count() > max_chars {
        (collapsed.chars().take(max_chars).collect(), true)
    } else {
        (collapsed, false)
    }
}

/// Penanda kredit foto di ujung keterangan/alt, buat
/// perbandingan kesamaan dan pemotongan yang menjaga
/// atribusi. Dicari tidak peka huruf besar/kecil.
const READER_CREDIT_MARKERS: &[&str] = &[
    " foto:", " photo:", " kredit:", " credit:", " sumber:", " source:",
    " fotografer:", " photographer:",
];

/// Pisahkan kredit foto di ujung teks: (isi utama,
/// kredit termasuk penandanya) atau (teks utuh, kosong)
/// bila tidak ada penanda kredit yang masuk akal (kredit
/// tidak boleh jadi seluruh teks).
fn split_reader_credit(text: &str) -> (&str, &str) {
    // Cari penanda di teks asli per batas huruf, tidak
    // peka huruf besar/kecil, supaya posisi byte selalu
    // sah buat dipotong walau ada huruf yang huruf
    // kecilnya beda panjang byte.
    let mut best: Option<usize> = None;
    for (pos, _) in text.char_indices() {
        if pos == 0 {
            continue;
        }
        let rest = &text[pos..];
        for marker in READER_CREDIT_MARKERS {
            let marker = marker.trim_start();
            if rest.len() > marker.len()
                && rest.chars().count() <= 160
                && rest.is_char_boundary(marker.len())
                && rest[..marker.len()].eq_ignore_ascii_case(marker)
                && text[..pos].ends_with(' ')
            {
                best = Some(pos);
            }
        }
    }
    match best {
        Some(pos) => (text[..pos].trim_end(), &text[pos..]),
        None => (text, ""),
    }
}

/// Bentuk perbandingan keterangan vs alt: huruf kecil,
/// hanya huruf/angka dan spasi tunggal, tanda baca tepi
/// dan kredit foto di ujung tidak menghitung (Eir).
fn normalize_reader_image_text(text: &str) -> String {
    let (main, _) = split_reader_credit(text);
    let mut out = String::new();
    for c in main.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.trim_end().to_string()
}

/// Dua teks gambar dianggap sama/mirip bila sesudah
/// normalisasi persis sama, atau yang satu termuat utuh
/// di yang lain (alt pendek yang sudah disebut
/// keterangan tidak diulang di penanda banyak gambar).
fn reader_image_text_similar(a: &str, b: &str) -> bool {
    let (na, nb) = (
        normalize_reader_image_text(a),
        normalize_reader_image_text(b),
    );
    if na.is_empty() || nb.is_empty() {
        return na == nb;
    }
    na == nb
        || format!(" {na} ").contains(&format!(" {nb} "))
        || format!(" {nb} ").contains(&format!(" {na} "))
}

/// Potong teks penanda gambar ke batas huruf di batas
/// kata dengan elipsis; kredit foto di ujung (maks 80
/// huruf) dipertahankan utuh dan isi utamanya yang
/// dikorbankan (Sif). Nilai kedua true bila terpotong.
fn truncate_reader_image_text(text: &str) -> (String, bool) {
    if text.chars().count() <= READER_MAX_IMAGE_TEXT_CHARS {
        return (text.to_string(), false);
    }
    let (main, credit) = split_reader_credit(text);
    let credit_chars = credit.chars().count();
    let (keep_main, suffix) = if !credit.is_empty() && credit_chars <= 80 {
        // " … " + kredit ikut dihitung dalam batas.
        (
            READER_MAX_IMAGE_TEXT_CHARS.saturating_sub(credit_chars + 3),
            format!(" … {credit}"),
        )
    } else {
        (READER_MAX_IMAGE_TEXT_CHARS - 1, "…".to_string())
    };
    let mut cut: String = main.chars().take(keep_main).collect();
    // Mundur ke batas kata terakhir bila ada, supaya kata
    // tidak terpotong di tengah; satu kata raksasa tanpa
    // spasi tetap dipotong keras di batas.
    if let Some(pos) = cut.rfind(' ') {
        if pos > keep_main / 2 {
            cut.truncate(pos);
        }
    }
    let cut = cut.trim_end().to_string();
    (format!("{cut}{suffix}"), true)
}

/// Satukan keterangan figcaption dan alt jadi teks satu
/// penanda gambar di host (payload script tidak
/// dipercaya): keterangan menang bila ada karena ditulis
/// buat pembaca, alt hanya tampil bila keterangan kosong
/// (Freya); yang sama/mirip sesudah normalisasi tampil
/// sekali (Eir). Figure banyak gambar jadi satu penanda:
/// keterangan figure di depan, lalu alt tiap gambar yang
/// berbeda dan bermakna bernomor sesuai urutan DOM-nya
/// (Pangu). Semua teks disanitasi (kontrol/bidi dibuang,
/// spasi diringkas) dan dibatasi
/// READER_MAX_IMAGE_TEXT_CHARS; gambar tidak pernah
/// diunduh buat penanda ini. Mengembalikan (teks,
/// terpotong).
pub fn merge_reader_image_text(
    caption_raw: &str,
    alt_raws: &[&str],
    image_count: usize,
) -> (String, bool) {
    let (caption, _) = sanitize_reader_text(caption_raw, 2_000, false);
    let mut cut = alt_raws.len() > READER_MAX_IMAGE_ALTS;
    let alts: Vec<String> = alt_raws
        .iter()
        .take(READER_MAX_IMAGE_ALTS)
        .map(|raw| sanitize_reader_text(raw, 2_000, false).0)
        .collect();
    if image_count <= 1 {
        // Gambar tunggal: keterangan menang, alt hanya
        // bila keterangan kosong; keduanya kosong teksnya
        // kosong dan labelnya penanda polos.
        let chosen = if !caption.is_empty() {
            caption
        } else {
            alts.into_iter().next().unwrap_or_default()
        };
        let (text, truncated) = truncate_reader_image_text(&chosen);
        return (text, cut || truncated);
    }
    // Banyak gambar satu figure: keterangan di depan,
    // alt berbeda bernomor posisi gambarnya; alt kosong,
    // sama/mirip keterangan, atau sama/mirip alt
    // sebelumnya tidak diulang.
    let mut numbered: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (i, alt) in alts.iter().enumerate() {
        if alt.is_empty() {
            continue;
        }
        if !caption.is_empty() && reader_image_text_similar(alt, &caption) {
            continue;
        }
        if seen.iter().any(|s| reader_image_text_similar(alt, s)) {
            continue;
        }
        seen.push(alt.clone());
        numbered.push(format!("{}. {alt}", i + 1));
    }
    let joined = if caption.is_empty() {
        numbered.join("; ")
    } else if numbered.is_empty() {
        caption
    } else {
        format!("{caption} — {}", numbered.join("; "))
    };
    let (text, truncated) = truncate_reader_image_text(&joined);
    cut = cut || truncated;
    (text, cut)
}

/// Bersihkan fragment target penanda / id elemen catatan
/// dari payload tak tepercaya: percent-decode dulu (jadi
/// href `#fn%3A1` berpasangan dengan id `fn:1`), lalu
/// tolak yang kosong, kepanjangan, atau mengandung spasi,
/// karakter kontrol, override arah teks, zero-width, atau
/// BOM. Huruf besar/kecil dipertahankan persis karena id
/// HTML peka huruf; pasangan tidak pernah dibangun dari
/// teks label penanda. `+` bukan spasi di fragment.
pub fn sanitize_reader_note_id(raw: &str) -> Option<String> {
    let raw = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if raw.is_empty() || raw.len() > READER_MAX_NOTE_ID_CHARS * 4 {
        return None;
    }
    let bytes = raw.as_bytes();
    let mut decoded: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = |b: u8| -> Option<u8> {
                match b {
                    b'0'..=b'9' => Some(b - b'0'),
                    b'a'..=b'f' => Some(b - b'a' + 10),
                    b'A'..=b'F' => Some(b - b'A' + 10),
                    _ => None,
                }
            };
            let hi = hex(*bytes.get(i + 1)?)?;
            let lo = hex(*bytes.get(i + 2)?)?;
            decoded.push(hi * 16 + lo);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    let id = String::from_utf8(decoded).ok()?;
    if id.is_empty()
        || id.chars().count() > READER_MAX_NOTE_ID_CHARS
        || id.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(
                    c,
                    '\u{061c}' | '\u{00ad}' | '\u{200b}'..='\u{200f}'
                        | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                        | '\u{feff}'
                )
        })
    {
        return None;
    }
    Some(id)
}

/// Satu catatan kaki/endnote yang berpasangan di dokumen
/// mode baca. `number` urutan penanda pertama muncul di
/// teks (bukan urutan definisi di halaman, bukan teks
/// label penanda), `note_block_index` blok fn isinya,
/// `ref_block_indices` semua blok fnref yang menunjuknya
/// urutan dokumen. Hidup di memori saja bersama
/// dokumennya.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderNote {
    pub number: usize,
    pub note_block_index: usize,
    pub ref_block_indices: Vec<usize>,
}

/// Pasangan penanda-catatan dari dokumen mode baca, urut
/// penanda pertama muncul. Penanda tanpa isi catatan
/// hasil ekstraksi tidak diakui (tidak masuk daftar dan
/// tidak jadi baris bisa diklik; teks penandanya tetap
/// ada di blok asalnya), catatan tanpa penanda tidak
/// masuk daftar (isinya tetap tampil sebagai teks biasa
/// di posisinya), dan id catatan kembar hanya yang
/// pertama yang berpasangan. Pasangan dari `note_id`
/// persis, label penanda tidak pernah dibaca.
pub fn reader_notes(doc: &ReaderDoc) -> Vec<ReaderNote> {
    let all_open: Vec<usize> = doc
        .blocks
        .iter()
        .filter(|b| b.kind == "summary")
        .map(|b| b.fold_id)
        .collect();
    reader_notes_visible(doc, &all_open)
}

/// Pasangan penanda-catatan yang keduanya sedang tampil:
/// penanda di dalam lipatan tertutup dan isi catatan di
/// dalam lipatan tertutup tidak berpasangan dan tidak
/// bocor ke daftar catatan akhir panel sebelum
/// lipatannya dibuka; begitu dibuka pasangannya tampil
/// seperti biasa tanpa dobel.
pub fn reader_notes_visible(
    doc: &ReaderDoc,
    open_folds: &[usize],
) -> Vec<ReaderNote> {
    let mut notes: Vec<ReaderNote> = Vec::new();
    for (i, b) in doc.blocks.iter().enumerate() {
        if b.kind != "fnref"
            || b.note_id.is_empty()
            || !reader_block_visible(b, open_folds)
        {
            continue;
        }
        if let Some(note) = notes
            .iter_mut()
            .find(|n| doc.blocks[n.note_block_index].note_id == b.note_id)
        {
            note.ref_block_indices.push(i);
            continue;
        }
        let Some(note_block_index) = doc.blocks.iter().position(|n| {
            n.kind == "fn"
                && n.note_id == b.note_id
                && reader_block_visible(n, open_folds)
        }) else {
            continue;
        };
        notes.push(ReaderNote {
            number: notes.len() + 1,
            note_block_index,
            ref_block_indices: vec![i],
        });
    }
    notes
}

/// Kepala daftar catatan di akhir panel, bahasa UI saja,
/// dengan jumlah catatan berpasangannya.
pub fn reader_notes_label(n: usize, en: bool) -> String {
    if en {
        format!("Notes ({n})")
    } else {
        format!("Catatan ({n})")
    }
}

/// Label baris penanda catatan: nomor dan kata buatan UI
/// saja, teks label dari halaman tidak pernah tampil di
/// sini jadi isi halaman tidak bisa meniru label sistem.
/// Kliknya menggulir panel yang sama ke isi catatannya.
pub fn reader_note_ref_label(number: usize, en: bool) -> String {
    if en {
        format!("↓ Note {number}")
    } else {
        format!("↓ Catatan {number}")
    }
}

/// Label baris sumber kutipan: label buatan UI di depan
/// teks atribusi tersanitasi, jadi isi halaman tidak bisa
/// menyamar jadi label sistem. Panel melukisnya menjorok
/// lebih dalam dari kutipannya dengan jarak rapat dan
/// garis kiri yang sama, menempel ke kutipan yang
/// diatribusikannya.
pub fn reader_quote_cite_label(text: &str, en: bool) -> String {
    if en {
        format!("— Source: {text}")
    } else {
        format!("— Sumber: {text}")
    }
}

/// Potong teks atribusi kutipan ke
/// READER_MAX_QUOTE_CITE_CHARS di batas kata dengan
/// elipsis. Nilai kedua true bila terpotong.
fn truncate_reader_quote_cite(text: &str) -> (String, bool) {
    if text.chars().count() <= READER_MAX_QUOTE_CITE_CHARS {
        return (text.to_string(), false);
    }
    let mut cut: String = text
        .chars()
        .take(READER_MAX_QUOTE_CITE_CHARS - 1)
        .collect();
    if let Some(pos) = cut.rfind(' ') {
        if pos > READER_MAX_QUOTE_CITE_CHARS / 2 {
            cut.truncate(pos);
        }
    }
    (format!("{}…", cut.trim_end()), true)
}

/// Atribusi kutipan yang diakui panel: blok qcite hanya
/// sah persis sesudah blockquote-nya (payload script
/// tidak dipercaya), jadi atribusi tanpa isi kutipan
/// tidak pernah jadi kutipan karangan. qcite berurutan
/// sesudah satu kutipan disatukan jadi satu baris sumber
/// (footer + cite anak langsung yang datang terpisah),
/// tidak dobel; qcite yatim (tanpa blockquote tepat
/// sebelumnya, termasuk sesudah blok lain) diturunkan
/// jadi paragraf biasa, teksnya tetap tampil polos
/// tersanitasi tapi tidak pernah tampil sebagai sumber
/// kutipan. Pemisah hr titipan di antara kutipan dan
/// atribusi-nya tidak memutus pasangan itu: atribusi
/// digeser ke persis sesudah kutipannya dan pemisahnya
/// tetap sesudah baris sumbernya. Mengembalikan true
/// bila penggabungan memotong teks melewati batas
/// atribusi.
pub fn normalize_reader_quote_citations(
    blocks: &mut Vec<ReaderBlock>,
) -> bool {
    let mut truncated = false;
    let mut i = 0;
    while i < blocks.len() {
        if blocks[i].kind != "qcite" {
            i += 1;
            continue;
        }
        if i > 0 && blocks[i - 1].kind == "hr" {
            // Atribusi persis sesudah kutipannya, pemisah
            // tematiknya sesudah baris sumber.
            let mut k = i;
            while k > 0 && blocks[k - 1].kind == "hr" {
                k -= 1;
            }
            if k > 0
                && matches!(blocks[k - 1].kind.as_str(), "blockquote" | "qcite")
            {
                let qcite = blocks.remove(i);
                blocks.insert(k, qcite);
                i = k;
                continue;
            }
        }
        if i > 0 && blocks[i - 1].kind == "qcite" {
            // Baris sumber kedua sesudah kutipan yang sama:
            // satukan ke baris pertama, jangan dobel.
            let extra = blocks.remove(i).text;
            let merged = format!("{} — {}", blocks[i - 1].text, extra);
            let (text, cut) = truncate_reader_quote_cite(&merged);
            blocks[i - 1].text = text;
            truncated = truncated || cut;
            continue;
        }
        if i == 0 || blocks[i - 1].kind != "blockquote" {
            blocks[i].kind = "p".to_string();
        }
        i += 1;
    }
    truncated
}

/// Label baris isi catatan: awalan nomor + tanda kembali
/// buatan UI di depan teks catatan tersanitasi, jadi isi
/// catatan tidak bisa menyamar jadi label sistem. Kliknya
/// kembali ke penanda asal yang diklik.
pub fn reader_note_label(number: usize, text: &str, en: bool) -> String {
    if en {
        format!("↩ Note {number}: {text}")
    } else {
        format!("↩ Catatan {number}: {text}")
    }
}

/// Kelompok daftar definisi yang diakui panel: satu atau
/// lebih dt berurutan diikuti satu atau lebih dd, urutan
/// dokumen dipertahankan apa adanya (Pangu), baris
/// lampiran sesudah istilah/definisi (tautan a, penanda
/// gambar img, penanda catatan fnref, kutipan blockquote
/// beserta baris sumber qcite-nya, blok kontak address,
/// blok table, pemisah tematik hr, blok catatan samping
/// aside, blok rumus math, blok penanda media
    /// video/audio/mediaextra, blok penanda sematan
/// embed/embedextra)
/// tidak memutus
/// kelompoknya. dt baru sesudah dd memulai kelompok
/// berikutnya. dt tanpa dd sesudahnya dan dd tanpa dt
/// sebelumnya bukan pasangan istilah-definisi: jenisnya
/// diturunkan jadi paragraf biasa di host (payload script
/// tidak dipercaya), teksnya tetap tampil sebagai teks
/// polos tersanitasi dan tautan lampirannya tetap bisa
/// diklik, tapi tidak pernah tampil sebagai daftar
/// definisi. Istilah tebal rata kiri dan definisi
/// menjorok adalah penanda buatan UI di panel, jadi isi
/// halaman tidak bisa meniru label/penandanya
/// (Sif/Forseti). Hidup di memori saja bersama
/// dokumennya, termasuk tab privat dan Sekali Pakai.
pub fn normalize_reader_definition_lists(blocks: &mut [ReaderBlock]) {
    fn lampiran(kind: &str) -> bool {
        matches!(kind, "a" | "img" | "fnref" | "blockquote" | "qcite" | "address" | "table" | "hr" | "aside" | "math" | "video" | "audio" | "mediaextra" | "embed" | "embedextra")
    }
    let mut i = 0;
    while i < blocks.len() {
        if !matches!(blocks[i].kind.as_str(), "dt" | "dd") {
            i += 1;
            continue;
        }
        // Satu rentang dt/dd plus lampirannya; blok lain
        // (termasuk isi catatan fn) memutus rentangnya.
        let mut j = i;
        while j < blocks.len()
            && (matches!(blocks[j].kind.as_str(), "dt" | "dd")
                || lampiran(&blocks[j].kind))
        {
            j += 1;
        }
        // Di dalam rentang, kelompok sah = dt+ lalu dd+;
        // dt sesudah dd membuka kelompok baru. Kelompok
        // yang tidak lengkap diturunkan jadi p.
        let mut kelompok: Vec<usize> = Vec::new();
        let mut ada_dt = false;
        let mut ada_dd = false;
        fn tutup(
            blocks: &mut [ReaderBlock],
            kelompok: &mut Vec<usize>,
            ada_dt: bool,
            ada_dd: bool,
        ) {
            if !(ada_dt && ada_dd) {
                for &idx in kelompok.iter() {
                    blocks[idx].kind = "p".to_string();
                }
            }
            kelompok.clear();
        }
        for idx in i..j {
            match blocks[idx].kind.as_str() {
                "dt" => {
                    if ada_dd {
                        tutup(blocks, &mut kelompok, ada_dt, ada_dd);
                        ada_dd = false;
                    }
                    ada_dt = true;
                    kelompok.push(idx);
                }
                "dd" => {
                    ada_dd = true;
                    kelompok.push(idx);
                }
                _ => {}
            }
        }
        tutup(blocks, &mut kelompok, ada_dt, ada_dd);
        i = j;
    }
}

/// Label baris judul lipatan details: chevron buatan UI
/// di depan teks summary tersanitasi (panel juga melukis
/// garis aksen + tebal + indentasi kedalaman buatan UI),
/// jadi isi halaman tidak bisa menyamar jadi penanda
/// lipatan sistem. Summary kosong berlabel kata buatan UI
/// saja. Kliknya membuka/menutup isi lipatan di panel
/// yang sama, tanpa navigasi/unduhan/proses baru.
pub fn reader_summary_label(text: &str, open: bool, en: bool) -> String {
    let chevron = if open { "▾" } else { "▸" };
    if text.is_empty() {
        if en {
            format!("{chevron} Details")
        } else {
            format!("{chevron} Rincian")
        }
    } else {
        format!("{chevron} {text}")
    }
}

/// Potong teks summary ke READER_MAX_SUMMARY_CHARS di
/// batas kata dengan elipsis. Nilai kedua true bila
/// terpotong.
fn truncate_reader_summary(text: &str) -> (String, bool) {
    if text.chars().count() <= READER_MAX_SUMMARY_CHARS {
        return (text.to_string(), false);
    }
    let mut cut: String = text
        .chars()
        .take(READER_MAX_SUMMARY_CHARS - 1)
        .collect();
    if let Some(pos) = cut.rfind(' ') {
        if pos > READER_MAX_SUMMARY_CHARS / 2 {
            cut.truncate(pos);
        }
    }
    (format!("{}…", cut.trim_end()), true)
}

/// Label kepala blok kontak address: kata buatan UI saja
/// di barisnya sendiri di luar isi kontak, jadi isi
/// halaman tidak bisa menyamar jadi label sistem dan
/// labelnya tidak pernah terbaca sebagai isi kontak.
pub fn reader_address_label(en: bool) -> &'static str {
    if en {
        "Contact"
    } else {
        "Kontak"
    }
}

/// Label kepala blok catatan samping aside: kata buatan
/// UI saja di barisnya sendiri yang kecil di atas isi,
/// jadi isi halaman tidak bisa menyamar jadi label
/// sistem, labelnya tidak pernah terbaca sebagai isi
/// catatan, dan judul tidak dikarang dari isi halaman
/// (Fengbo).
pub fn reader_aside_label(en: bool) -> &'static str {
    if en {
        "Side note"
    } else {
        "Catatan samping"
    }
}

/// Potong teks catatan samping aside ke
/// READER_MAX_ASIDE_CHARS di batas kata dengan elipsis.
/// Nilai kedua true bila terpotong.
fn truncate_reader_aside_text(text: &str) -> (String, bool) {
    if text.chars().count() <= READER_MAX_ASIDE_CHARS {
        return (text.to_string(), false);
    }
    let mut cut: String = text
        .chars()
        .take(READER_MAX_ASIDE_CHARS - 1)
        .collect();
    if let Some(pos) = cut.rfind(' ') {
        if pos > READER_MAX_ASIDE_CHARS / 2 {
            cut.truncate(pos);
        }
    }
    (format!("{}…", cut.trim_end()), true)
}

/// Bentuk perbandingan isi catatan samping lawan
/// paragraf artikel: huruf kecil, hanya huruf/angka dan
/// spasi tunggal, jadi beda tanda baca tepi, huruf
/// besar/kecil, dan spasi tidak menyembunyikan pengulangan
/// persis (Idun).
fn normalize_reader_aside_compare(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.trim_end().to_string()
}

/// Catatan samping aside yang diakui panel sesudah semua
/// batas (payload script tidak dipercaya): aside di bawah
/// READER_MIN_ASIDE_CHARS huruf dibuang, aside yang
/// isinya mengulang paragraf artikel persis sesudah
/// normalisasi teks dibuang di posisi mana pun paragraf
/// aslinya berada (Idun), dan jumlah blok catatan
/// samping dibatasi READER_MAX_ASIDES. Mengembalikan
/// true bila batas jumlah tercapai.
pub fn normalize_reader_asides(blocks: &mut Vec<ReaderBlock>) -> bool {
    let paragraf: Vec<String> = blocks
        .iter()
        .filter(|b| b.kind == "p")
        .map(|b| normalize_reader_aside_compare(&b.text))
        .filter(|t| !t.is_empty())
        .collect();
    let mut truncated = false;
    let mut count = 0usize;
    let mut idx = 0;
    while idx < blocks.len() {
        if blocks[idx].kind != "aside" {
            idx += 1;
            continue;
        }
        let banding = normalize_reader_aside_compare(&blocks[idx].text);
        if blocks[idx].text.chars().count() < READER_MIN_ASIDE_CHARS
            || banding.is_empty()
            || paragraf.iter().any(|p| p == &banding)
        {
            blocks.remove(idx);
            continue;
        }
        count += 1;
        if count > READER_MAX_ASIDES {
            blocks.remove(idx);
            truncated = true;
            continue;
        }
        idx += 1;
    }
    truncated
}

/// Label kepala blok rumus MathML: kata buatan UI saja
/// di barisnya sendiri yang kecil di atas isi, jadi isi
/// halaman tidak bisa menyamar jadi label sistem dan
/// labelnya tidak pernah terbaca sebagai isi rumus
/// (Fengbo).
pub fn reader_math_label(en: bool) -> &'static str {
    if en {
        "Formula"
    } else {
        "Rumus"
    }
}

/// Label isi blok rumus yang hanya berisi gambar tanpa
/// alttext/teks terbaca: kata buatan UI saja, gambarnya
/// tidak pernah dimuat dan sumber luarnya tidak pernah
/// dihubungi (Idun).
pub fn reader_math_unreadable_label(en: bool) -> &'static str {
    if en {
        "Formula could not be read."
    } else {
        "Rumus tidak terbaca."
    }
}

/// Potong teks rumus ke READER_MAX_MATH_CHARS dengan
/// elipsis. Rumus tidak dipotong di batas kata seperti
/// teks biasa karena satu token rumus panjang tetap
/// harus terpotong jujur di batasnya (Pangu). Nilai
/// kedua true bila terpotong.
fn truncate_reader_math_text(text: &str) -> (String, bool) {
    if text.chars().count() <= READER_MAX_MATH_CHARS {
        return (text.to_string(), false);
    }
    let cut: String = text
        .chars()
        .take(READER_MAX_MATH_CHARS - 1)
        .collect();
    (format!("{}…", cut.trim_end()), true)
}

/// Blok rumus MathML yang diakui panel sesudah semua
/// batas (payload script tidak dipercaya): math kosong
/// tanpa penanda hanya-gambar dibuang tanpa blok
/// kosong, dan jumlah blok rumus dibatasi
/// READER_MAX_MATHS. Mengembalikan true bila batas
/// jumlah tercapai.
pub fn normalize_reader_maths(blocks: &mut Vec<ReaderBlock>) -> bool {
    let mut truncated = false;
    let mut count = 0usize;
    let mut idx = 0;
    while idx < blocks.len() {
        if blocks[idx].kind != "math" {
            idx += 1;
            continue;
        }
        if blocks[idx].text.is_empty() && blocks[idx].image_count == 0 {
            blocks.remove(idx);
            continue;
        }
        count += 1;
        if count > READER_MAX_MATHS {
            blocks.remove(idx);
            truncated = true;
            continue;
        }
        idx += 1;
    }
    truncated
}

/// Label kepala blok penanda media: kata buatan UI saja
/// di barisnya sendiri yang kecil di atas teks
/// pendamping, jujur menyebut medianya tidak dimuat di
/// mode baca, jadi isi halaman tidak bisa menyamar
/// jadi label sistem dan bloknya tidak menjanjikan
/// pemutaran yang tidak terjadi (Fengbo). Jenis selain
/// audio dianggap video.
pub fn reader_media_placeholder_label(kind: &str, en: bool) -> &'static str {
    match (kind == "audio", en) {
        (true, true) => "Audio — not loaded in reader mode",
        (true, false) => "Audio — tidak dimuat di mode baca",
        (false, true) => "Video — not loaded in reader mode",
        (false, false) => "Video — tidak dimuat di mode baca",
    }
}

/// Label ringkasan kelebihan blok media di atas batas
/// host: kata buatan UI saja dengan jumlah media lain
/// yang tidak ditampilkan, tanpa memuat sumbernya
/// (Pangu/Daikoku).
pub fn reader_media_extra_label(count: usize, en: bool) -> String {
    if en {
        format!("{count} more media items are not shown in reader mode")
    } else {
        format!("{count} media lain tidak ditampilkan di mode baca")
    }
}

/// Potong teks pendamping media ke
/// READER_MAX_MEDIA_TEXT_CHARS di batas kata dengan
/// elipsis (Daikoku). Nilai kedua true bila terpotong.
fn truncate_reader_media_text(text: &str) -> (String, bool) {
    truncate_reader_table_text(text, READER_MAX_MEDIA_TEXT_CHARS)
}

/// Blok penanda media yang diakui panel sesudah semua
/// batas (payload script tidak dipercaya): teks
/// pendamping yang mengulang paragraf artikel persis
/// sesudah normalisasi teks dibuang supaya tidak dobel
/// (Idun), jumlah blok video/audio dibatasi
/// READER_MAX_MEDIA_BLOCKS, dan kelebihannya diringkas
/// jadi satu blok mediaextra per jalur lipatan di
/// posisi kelebihan pertamanya dengan jumlah kelebihan
/// di jalur itu (Pangu/Daikoku), jadi hitungan media di
/// lipatan tertutup tidak bocor ke ringkasan di luar
/// lipatannya. Blok mediaextra titipan script
/// divalidasi ulang: teksnya dibuang, jumlahnya
/// dibatasi READER_MAX_MEDIA_EXTRA, yang berjumlah nol
/// dibuang, dan yang sejalur lipatan disatukan.
/// Mengembalikan true bila batas jumlah tercapai.
pub fn normalize_reader_media(blocks: &mut Vec<ReaderBlock>) -> bool {
    let paragraf: Vec<String> = blocks
        .iter()
        .filter(|b| {
            matches!(b.kind.as_str(), "p" | "li" | "blockquote" | "dd")
        })
        .map(|b| normalize_reader_aside_compare(&b.text))
        .collect();
    let mut truncated = false;
    let mut count = 0usize;
    // Jumlah kelebihan per jalur lipatan, dihitung dulu
    // supaya blok ringkasannya menyebut jumlah utuh.
    let mut kelebihan: Vec<(Vec<usize>, usize)> = Vec::new();
    for b in blocks.iter() {
        if b.kind != "video" && b.kind != "audio" {
            continue;
        }
        count += 1;
        if count > READER_MAX_MEDIA_BLOCKS {
            match kelebihan
                .iter_mut()
                .find(|(path, _)| *path == b.fold_path)
            {
                Some((_, n)) => *n += 1,
                None => kelebihan.push((b.fold_path.clone(), 1)),
            }
        }
    }
    if !kelebihan.is_empty() {
        truncated = true;
    }
    let mut count = 0usize;
    let mut ringkas_dibuat: Vec<Vec<usize>> = Vec::new();
    let mut idx = 0;
    while idx < blocks.len() {
        match blocks[idx].kind.as_str() {
            "video" | "audio" => {
                let banding =
                    normalize_reader_aside_compare(&blocks[idx].text);
                if !banding.is_empty() && paragraf.contains(&banding) {
                    blocks[idx].text.clear();
                }
                count += 1;
                if count > READER_MAX_MEDIA_BLOCKS {
                    let path = blocks[idx].fold_path.clone();
                    if ringkas_dibuat.contains(&path) {
                        blocks.remove(idx);
                        continue;
                    }
                    ringkas_dibuat.push(path.clone());
                    let n = kelebihan
                        .iter()
                        .find(|(p, _)| *p == path)
                        .map(|(_, n)| *n)
                        .unwrap_or(1);
                    // Ringkasan titipan sejalur yang sudah
                    // lewat menyerap jumlah kelebihannya,
                    // tidak jadi dua ringkasan.
                    if let Some(prev) = blocks[..idx]
                        .iter_mut()
                        .find(|b| {
                            b.kind == "mediaextra"
                                && b.fold_path == path
                        })
                    {
                        prev.image_count = prev
                            .image_count
                            .saturating_add(n)
                            .min(READER_MAX_MEDIA_EXTRA);
                        blocks.remove(idx);
                        continue;
                    }
                    blocks[idx].kind = "mediaextra".to_string();
                    blocks[idx].text.clear();
                    blocks[idx].image_count =
                        n.min(READER_MAX_MEDIA_EXTRA);
                    blocks[idx].url.clear();
                    blocks[idx].note_id.clear();
                }
                idx += 1;
            }
            "mediaextra" => {
                let path = blocks[idx].fold_path.clone();
                let n = blocks[idx]
                    .image_count
                    .min(READER_MAX_MEDIA_EXTRA);
                if n == 0 {
                    blocks.remove(idx);
                    continue;
                }
                // Ringkasan sejalur yang sudah ada (dari
                // kelebihan host atau titipan sebelumnya)
                // menyerap jumlahnya, tidak dobel.
                if let Some(prev) = blocks[..idx]
                    .iter_mut()
                    .find(|b| {
                        b.kind == "mediaextra" && b.fold_path == path
                    })
                {
                    prev.image_count = prev
                        .image_count
                        .saturating_add(n)
                        .min(READER_MAX_MEDIA_EXTRA);
                    blocks.remove(idx);
                    continue;
                }
                blocks[idx].text.clear();
                blocks[idx].image_count = n;
                blocks[idx].url.clear();
                blocks[idx].note_id.clear();
                idx += 1;
            }
            _ => idx += 1,
        }
    }
    truncated
}

/// Label kepala blok penanda sematan: kata buatan UI
/// saja di barisnya sendiri yang kecil di atas host
/// dan teks pendampingnya, jujur menyebut sematannya
/// tidak dimuat di mode baca, jadi isi halaman tidak
/// bisa menyamar jadi label sistem dan bloknya tidak
/// menjanjikan pemuatan yang tidak terjadi (Fengbo).
pub fn reader_embed_placeholder_label(en: bool) -> &'static str {
    if en {
        "Embed — not loaded in reader mode"
    } else {
        "Sematan — tidak dimuat di mode baca"
    }
}

/// Label ringkasan kelebihan blok sematan di atas batas
/// host: kata buatan UI saja dengan jumlah sematan lain
/// yang tidak ditampilkan, tanpa memuat sumbernya.
pub fn reader_embed_extra_label(count: usize, en: bool) -> String {
    if en {
        format!("{count} more embeds are not shown in reader mode")
    } else {
        format!("{count} sematan lain tidak ditampilkan di mode baca")
    }
}

/// Host tujuan sematan yang aman ditampilkan sebagai
/// teks polos (payload script tidak dipercaya): hanya
/// host ASCII sah (label alfanumerik/tanda hubung
/// dipisah titik, atau literal IPv6 berkurung) yang
/// lolos, huruf kecil, titik ekor dibuang. Alamat
/// penuh, userinfo, path/query/fragment, persen,
/// garis bawah, spasi/kontrol, dan karakter arah teks
/// semuanya gugur jadi kosong, jadi host titipan tidak
/// bisa membocorkan kredensial/token atau menyamar
/// jadi host lain. Host IDN tampil bentuk punycode-nya
/// dari script, bukan unicode yang bisa menipu.
pub fn reader_embed_host(raw: &str) -> String {
    let host = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || host.len() > 253 {
        return String::new();
    }
    if let Some(inner) = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
    {
        let sah = !inner.is_empty()
            && inner.contains(':')
            && inner
                .chars()
                .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.'));
        return if sah { host } else { String::new() };
    }
    let sah = host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
    });
    if sah {
        host
    } else {
        String::new()
    }
}

/// Potong teks pendamping sematan ke
/// READER_MAX_EMBED_TEXT_CHARS di batas kata dengan
/// elipsis. Nilai kedua true bila terpotong.
fn truncate_reader_embed_text(text: &str) -> (String, bool) {
    truncate_reader_table_text(text, READER_MAX_EMBED_TEXT_CHARS)
}

/// Blok penanda sematan yang diakui panel sesudah semua
/// batas (payload script tidak dipercaya): teks
/// pendamping yang mengulang paragraf artikel persis
/// sesudah normalisasi teks dibuang supaya tidak dobel,
/// jumlah blok embed dibatasi READER_MAX_EMBED_BLOCKS,
/// dan kelebihannya diringkas jadi satu blok
/// embedextra per jalur lipatan di posisi kelebihan
/// pertamanya dengan jumlah kelebihan di jalur itu,
/// jadi hitungan sematan di lipatan tertutup tidak
/// bocor ke ringkasan di luar lipatannya. Blok
/// embedextra titipan script divalidasi ulang: teks dan
/// hostnya dibuang, jumlahnya dibatasi
/// READER_MAX_EMBED_EXTRA, yang berjumlah nol dibuang,
/// dan yang sejalur lipatan disatukan. Mengembalikan
/// true bila batas jumlah tercapai.
pub fn normalize_reader_embeds(blocks: &mut Vec<ReaderBlock>) -> bool {
    let paragraf: Vec<String> = blocks
        .iter()
        .filter(|b| {
            matches!(b.kind.as_str(), "p" | "li" | "blockquote" | "dd")
        })
        .map(|b| normalize_reader_aside_compare(&b.text))
        .collect();
    let mut truncated = false;
    let mut count = 0usize;
    let mut kelebihan: Vec<(Vec<usize>, usize)> = Vec::new();
    for b in blocks.iter() {
        if b.kind != "embed" {
            continue;
        }
        count += 1;
        if count > READER_MAX_EMBED_BLOCKS {
            match kelebihan
                .iter_mut()
                .find(|(path, _)| *path == b.fold_path)
            {
                Some((_, n)) => *n += 1,
                None => kelebihan.push((b.fold_path.clone(), 1)),
            }
        }
    }
    if !kelebihan.is_empty() {
        truncated = true;
    }
    let mut count = 0usize;
    let mut ringkas_dibuat: Vec<Vec<usize>> = Vec::new();
    let mut idx = 0;
    while idx < blocks.len() {
        match blocks[idx].kind.as_str() {
            "embed" => {
                let banding =
                    normalize_reader_aside_compare(&blocks[idx].text);
                if !banding.is_empty() && paragraf.contains(&banding) {
                    blocks[idx].text.clear();
                }
                count += 1;
                if count > READER_MAX_EMBED_BLOCKS {
                    let path = blocks[idx].fold_path.clone();
                    if ringkas_dibuat.contains(&path) {
                        blocks.remove(idx);
                        continue;
                    }
                    ringkas_dibuat.push(path.clone());
                    let n = kelebihan
                        .iter()
                        .find(|(p, _)| *p == path)
                        .map(|(_, n)| *n)
                        .unwrap_or(1);
                    if let Some(prev) = blocks[..idx]
                        .iter_mut()
                        .find(|b| {
                            b.kind == "embedextra"
                                && b.fold_path == path
                        })
                    {
                        prev.image_count = prev
                            .image_count
                            .saturating_add(n)
                            .min(READER_MAX_EMBED_EXTRA);
                        blocks.remove(idx);
                        continue;
                    }
                    blocks[idx].kind = "embedextra".to_string();
                    blocks[idx].text.clear();
                    blocks[idx].embed_host.clear();
                    blocks[idx].image_count =
                        n.min(READER_MAX_EMBED_EXTRA);
                    blocks[idx].url.clear();
                    blocks[idx].note_id.clear();
                }
                idx += 1;
            }
            "embedextra" => {
                let path = blocks[idx].fold_path.clone();
                let n = blocks[idx]
                    .image_count
                    .min(READER_MAX_EMBED_EXTRA);
                if n == 0 {
                    blocks.remove(idx);
                    continue;
                }
                if let Some(prev) = blocks[..idx]
                    .iter_mut()
                    .find(|b| {
                        b.kind == "embedextra" && b.fold_path == path
                    })
                {
                    prev.image_count = prev
                        .image_count
                        .saturating_add(n)
                        .min(READER_MAX_EMBED_EXTRA);
                    blocks.remove(idx);
                    continue;
                }
                blocks[idx].text.clear();
                blocks[idx].embed_host.clear();
                blocks[idx].image_count = n;
                blocks[idx].url.clear();
                blocks[idx].note_id.clear();
                idx += 1;
            }
            _ => idx += 1,
        }
    }
    truncated
}

/// Normalisasi isi blok kontak address di host (payload
/// script tidak dipercaya): kontrol/bidi/zero-width
/// dibuang seperti teks mode baca lain, baris-barisnya
/// dipertahankan (spasi di dalam baris diringkas, baris
/// kosong dibuang, indentasi halaman tidak ikut), lalu
/// dibatasi READER_MAX_ADDRESS_LINES baris,
/// READER_MAX_ADDRESS_LINE_CHARS huruf per baris, dan
/// READER_MAX_ADDRESS_CHARS huruf total dengan elipsis
/// bila terpotong. Nilai kedua true bila ada yang
/// dipotong.
pub fn normalize_reader_address_text(raw: &str) -> (String, bool) {
    let (clean, mut cut) = sanitize_reader_text(raw, 4_000, true);
    let mut lines: Vec<String> = Vec::new();
    for line in clean.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            continue;
        }
        if lines.len() >= READER_MAX_ADDRESS_LINES {
            cut = true;
            break;
        }
        if line.chars().count() > READER_MAX_ADDRESS_LINE_CHARS {
            cut = true;
            let kept: String = line
                .chars()
                .take(READER_MAX_ADDRESS_LINE_CHARS - 1)
                .collect();
            lines.push(format!("{}…", kept.trim_end()));
        } else {
            lines.push(line);
        }
    }
    let mut text = lines.join("\n");
    if text.chars().count() > READER_MAX_ADDRESS_CHARS {
        cut = true;
        let kept: String = text
            .chars()
            .take(READER_MAX_ADDRESS_CHARS - 1)
            .collect();
        text = format!("{}…", kept.trim_end());
    }
    (text, cut)
}

/// Potong teks caption/sel tabel ke batas hurufnya di
/// batas kata dengan elipsis. Nilai kedua true bila
/// terpotong.
fn truncate_reader_table_text(text: &str, max_chars: usize) -> (String, bool) {
    if text.chars().count() <= max_chars {
        return (text.to_string(), false);
    }
    if max_chars == 0 {
        return (String::new(), true);
    }
    let mut cut: String = text.chars().take(max_chars - 1).collect();
    if let Some(pos) = cut.rfind(' ') {
        if pos > max_chars / 2 {
            cut.truncate(pos);
        }
    }
    (format!("{}…", cut.trim_end()), true)
}

/// Bentuk rata satu blok table buat hitungan batas dan
/// ketersediaan: caption lalu tiap baris sel-selnya
/// dipisah " | ", sel kosong tetap menyumbang pemisahnya
/// jadi posisi kolomnya tidak hilang dari bentuk rata.
pub fn reader_table_text(caption: &str, rows: &[ReaderTableRow]) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !caption.is_empty() {
        parts.push(caption.to_string());
    }
    for row in rows {
        parts.push(
            row.cells
                .iter()
                .map(|c| c.text.as_str())
                .collect::<Vec<_>>()
                .join(" | "),
        );
    }
    parts.join("\n")
}

/// Normalisasi tabel data sederhana di host (payload
/// script tidak dipercaya): caption (`c`) dan teks tiap
/// sel disanitasi seperti teks mode baca lain
/// (kontrol/bidi/zero-width dibuang) dan dibatasi,
/// header hanya dari penanda `h` sel, scope hanya nilai
/// sah th (col/row/colgroup/rowgroup), alt gambar sel
/// (`alts`) dibatasi jumlah dan panjangnya buat penanda
/// teks ringkas. Batas per tabel mana yang tercapai
/// dulu: maks READER_MAX_TABLE_ROWS baris,
/// READER_MAX_TABLE_COLS kolom per baris, dan
/// READER_MAX_TABLE_CELLS sel total; selebihnya dibuang
/// dengan penanda terpotong. Baris tidak rata dirapikan
/// ke jumlah kolom terlebar dengan sel kosong di ujung
/// tanpa mengarang isi, sel kosong di tengah tetap di
/// posisi kolomnya. Total huruf caption+sel+alt juga
/// tidak melewati `budget` (batas blok dan sisa total
/// dokumen): sel terakhir yang tidak muat dipotong
/// elipsis, baris sesudahnya dibuang. Mengembalikan
/// (caption, baris, bentuk rata, terpotong); baris kosong
/// berarti bukan tabel yang layak (tanpa baris, atau
/// semua sel kosong tanpa gambar) dan pemanggil
/// menurunkan caption-nya jadi paragraf biasa.
pub fn normalize_reader_table(
    raw: &serde_json::Value,
    budget: usize,
) -> (String, Vec<ReaderTableRow>, String, bool) {
    let mut cut = false;
    let mut sisa = budget;
    let caption_raw = raw.get("c").and_then(|c| c.as_str()).unwrap_or("");
    let (caption_clean, _) = sanitize_reader_text(caption_raw, 2_000, false);
    let (caption, caption_cut) = truncate_reader_table_text(
        &caption_clean,
        READER_MAX_TABLE_CAPTION_CHARS.min(sisa),
    );
    cut = cut || caption_cut;
    sisa = sisa.saturating_sub(caption.chars().count());
    if !caption.is_empty() {
        // Cadangan pemisah baris bentuk ratanya.
        sisa = sisa.saturating_sub(1);
    }
    let mut rows: Vec<ReaderTableRow> = Vec::new();
    let mut cell_total = 0usize;
    let mut cols = 0usize;
    let mut ada_isi = false;
    if let Some(raw_rows) = raw.get("rows").and_then(|r| r.as_array()) {
        for raw_row in raw_rows {
            if rows.len() >= READER_MAX_TABLE_ROWS {
                cut = true;
                break;
            }
            let Some(raw_cells) =
                raw_row.get("cells").and_then(|c| c.as_array())
            else {
                continue;
            };
            if raw_cells.is_empty() {
                continue;
            }
            // Cadangan pemisah baris bentuk ratanya.
            sisa = sisa.saturating_sub(1);
            let mut cells: Vec<ReaderTableCell> = Vec::new();
            for raw_cell in raw_cells {
                if cells.len() >= READER_MAX_TABLE_COLS
                    || cell_total >= READER_MAX_TABLE_CELLS
                {
                    cut = true;
                    break;
                }
                let header = raw_cell
                    .get("h")
                    .and_then(|h| h.as_bool())
                    .unwrap_or(false);
                let scope = if header {
                    match raw_cell
                        .get("s")
                        .and_then(|s| s.as_str())
                        .map(|s| s.trim().to_ascii_lowercase())
                        .as_deref()
                    {
                        Some(
                            s @ ("col" | "row" | "colgroup" | "rowgroup"),
                        ) => s.to_string(),
                        _ => String::new(),
                    }
                } else {
                    String::new()
                };
                // Cadangan pemisah " | " bentuk ratanya,
                // jadi bentuk rata tidak melewati budget.
                sisa = sisa.saturating_sub(3);
                let text_raw =
                    raw_cell.get("t").and_then(|t| t.as_str()).unwrap_or("");
                let (clean, _) = sanitize_reader_text(text_raw, 4_000, false);
                let (text, text_cut) = truncate_reader_table_text(
                    &clean,
                    READER_MAX_TABLE_CELL_CHARS.min(sisa),
                );
                cut = cut || text_cut;
                sisa = sisa.saturating_sub(text.chars().count());
                let mut images: Vec<String> = Vec::new();
                if let Some(alts) =
                    raw_cell.get("alts").and_then(|a| a.as_array())
                {
                    if alts.len() > READER_MAX_TABLE_CELL_IMAGES {
                        cut = true;
                    }
                    for alt in alts.iter().take(READER_MAX_TABLE_CELL_IMAGES) {
                        let Some(alt) = alt.as_str() else { continue };
                        let (clean, _) =
                            sanitize_reader_text(alt, 1_000, false);
                        let (alt, alt_cut) = truncate_reader_table_text(
                            &clean,
                            READER_MAX_TABLE_CELL_IMAGE_ALT_CHARS.min(sisa),
                        );
                        cut = cut || alt_cut;
                        sisa = sisa.saturating_sub(alt.chars().count());
                        images.push(alt);
                    }
                }
                if !text.is_empty() || !images.is_empty() {
                    ada_isi = true;
                }
                cells.push(ReaderTableCell {
                    text,
                    header,
                    scope,
                    images,
                });
                cell_total += 1;
            }
            if cells.is_empty() {
                continue;
            }
            cols = cols.max(cells.len());
            rows.push(ReaderTableRow { cells });
            if cell_total >= READER_MAX_TABLE_CELLS {
                // Batas sel tercapai lebih dulu daripada
                // batas baris: baris berikutnya tidak
                // diambil walau masih ada.
                if raw_rows.len() > rows.len() {
                    cut = true;
                }
                break;
            }
            if sisa == 0 {
                if raw_rows.len() > rows.len() {
                    cut = true;
                }
                break;
            }
        }
    }
    if rows.is_empty() || !ada_isi {
        let flat = caption.clone();
        return (caption, Vec::new(), flat, cut);
    }
    // Baris tidak rata dirapikan ke lebar tabel dengan
    // sel kosong, tanpa mengarang isi.
    for row in &mut rows {
        while row.cells.len() < cols {
            row.cells.push(ReaderTableCell::default());
        }
    }
    let text = reader_table_text(&caption, &rows);
    (caption, rows, text, cut)
}

/// Label satu baris tabel buat panel: sel-selnya dipisah
/// " | " urutan kolom aslinya, sel kosong jadi penanda
/// kosong buatan UI di posisi kolomnya, gambar di sel
/// jadi penanda teks ringkas buatan UI dari alt-nya
/// (gambar tidak pernah dimuat). Nilai kedua true bila
/// barisnya baris header (semua sel berisinya th), yang
/// dilukis tebal oleh native; th di baris campuran
/// dibedakan dengan kurung sudut buatan UI di sekeliling
/// teksnya supaya tetap beda dari td walau satu baris
/// satu huruf lukisan. Scope sah th tidak mengubah teks
/// labelnya, hanya menentukan header itu kepala kolom
/// atau baris di struktur bloknya.
pub fn reader_table_row_label(row: &ReaderTableRow, en: bool) -> (String, bool) {
    let ber_isi: Vec<&ReaderTableCell> = row
        .cells
        .iter()
        .filter(|c| !c.text.is_empty() || !c.images.is_empty())
        .collect();
    let header_row =
        !ber_isi.is_empty() && ber_isi.iter().all(|c| c.header);
    let label = row
        .cells
        .iter()
        .map(|cell| {
            let mut parts: Vec<String> = Vec::new();
            if !cell.text.is_empty() {
                if cell.header && !header_row {
                    parts.push(format!("«{}»", cell.text));
                } else {
                    parts.push(cell.text.clone());
                }
            }
            for alt in &cell.images {
                parts.push(reader_image_label(alt, en));
            }
            if parts.is_empty() {
                if en {
                    "(empty)".to_string()
                } else {
                    "(kosong)".to_string()
                }
            } else {
                parts.join(" ")
            }
        })
        .collect::<Vec<_>>()
        .join(" | ");
    (label, header_row)
}

/// Lipatan details yang diakui panel, divalidasi ulang di
/// host (payload script tidak dipercaya): summary hanya
/// sah dengan id lipatan unik dalam batas dan judulnya
/// muncul sebelum isinya. Jalur lipatan tiap blok hanya
/// mempertahankan id summary sah yang sudah muncul
/// sebelumnya (maks READER_MAX_FOLD_DEPTH, tanpa kembar),
/// jadi isi tidak pernah tersembunyi di balik judul yang
/// belum/tidak ada dan tidak terjebak tertutup tanpa
/// baris judul yang bisa diklik. Summary berid kembar/
/// di luar batas dan summary yang isinya tidak ada sama
/// sekali (details kosong, atau isinya terpotong batas)
/// diturunkan jadi paragraf biasa, teksnya tetap tampil
/// polos tapi tidak pernah tampil sebagai lipatan
/// karangan; yang teksnya kosong sekalian dibuang.
/// Summary tambahan/bukan anak pertama sudah turun jadi
/// paragraf di script, details tanpa summary isinya
/// tampil biasa tanpa jalur lipatan. Field lipatan di
/// blok bukan summary dibersihkan.
pub fn normalize_reader_folds(blocks: &mut Vec<ReaderBlock>) {
    let mut seen: Vec<usize> = Vec::new();
    let mut drop_empty: Vec<usize> = Vec::new();
    for (i, b) in blocks.iter_mut().enumerate() {
        let mut path: Vec<usize> = Vec::new();
        for id in b.fold_path.iter().copied() {
            if seen.contains(&id) && !path.contains(&id) {
                path.push(id);
            }
            if path.len() >= READER_MAX_FOLD_DEPTH {
                break;
            }
        }
        b.fold_path = path;
        if b.kind == "summary" {
            if b.fold_id == 0
                || b.fold_id > READER_MAX_FOLDS
                || seen.contains(&b.fold_id)
            {
                b.kind = "p".to_string();
                b.fold_id = 0;
                b.fold_open = false;
                if b.text.is_empty() {
                    drop_empty.push(i);
                }
            } else {
                seen.push(b.fold_id);
            }
        } else {
            b.fold_id = 0;
            b.fold_open = false;
        }
    }
    // Summary tanpa isi yang menunjuk lipatannya bukan
    // lipatan: turun jadi paragraf biasa.
    let referenced: Vec<usize> = blocks
        .iter()
        .flat_map(|b| b.fold_path.iter().copied())
        .collect();
    for (i, b) in blocks.iter_mut().enumerate() {
        if b.kind == "summary" && !referenced.contains(&b.fold_id) {
            b.kind = "p".to_string();
            b.fold_id = 0;
            b.fold_open = false;
            if b.text.is_empty() {
                drop_empty.push(i);
            }
        }
    }
    if !drop_empty.is_empty() {
        let mut i = 0;
        blocks.retain(|_| {
            let keep = !drop_empty.contains(&i);
            i += 1;
            keep
        });
    }
}

/// Id lipatan yang sedang terbuka di panel: keadaan awal
/// atribut open tiap summary sah, ditimpa pilihan user
/// (`overrides`, memori saja bersama dokumennya).
pub fn reader_open_folds(
    doc: &ReaderDoc,
    overrides: &[(usize, bool)],
) -> Vec<usize> {
    doc.blocks
        .iter()
        .filter(|b| b.kind == "summary" && b.fold_id != 0)
        .filter(|b| {
            overrides
                .iter()
                .rev()
                .find(|(id, _)| *id == b.fold_id)
                .map(|(_, open)| *open)
                .unwrap_or(b.fold_open)
        })
        .map(|b| b.fold_id)
        .collect()
}

/// Blok tampil di panel hanya bila semua lipatan
/// leluhurnya terbuka. Berlaku sama buat semua jenis
/// blok, jadi heading/tautan/gambar/penanda dan isi
/// catatan/dl/blockquote di dalam lipatan tertutup tidak
/// tampil dan tidak bocor ke daftar isi, daftar catatan,
/// atau baris klik sebelum lipatannya dibuka; begitu
/// dibuka semuanya tampil di posisinya tanpa dobel.
pub fn reader_block_visible(block: &ReaderBlock, open_folds: &[usize]) -> bool {
    block
        .fold_path
        .iter()
        .all(|id| open_folds.contains(id))
}

/// Pemisah tematik hr yang diakui panel, divalidasi
/// ulang di host (payload script tidak dipercaya):
/// teks dan field lain blok hr selalu dikosongkan jadi
/// atribut/teks titipan halaman tidak pernah jadi label
/// sistem, garisnya dilukis UI selebar kolom teks
/// (Pangu/Daikoku). Hr berurutan diringkas jadi satu
/// pemisah, yang dipertahankan yang jalur lipatannya
/// paling dangkal supaya pemisah sesudah details tetap
/// tampil saat lipatannya tertutup dan tetap satu saat
/// dibuka (Fengbo). Hr yang tidak memisahkan dua blok
/// isi pada jalur lipatan yang sama dibuang: hr di
/// awal/akhir dokumen, hr pertama/terakhir di dalam isi
/// satu lipatan (judul lipatannya sendiri sudah jadi
/// pemisah visualnya), dan hr yatim tanpa isi di salah
/// satu sisinya pada jalur itu. Jumlah pemisah yang
/// dipertahankan dibatasi READER_MAX_SEPARATORS,
/// selebihnya dibuang dengan penanda terpotong. Hr
/// tidak pernah masuk daftar isi atau daftar catatan
/// karena kedua daftar itu hanya dibangun dari heading
/// dan penanda/isi catatan (Idun). Mengembalikan true
/// bila batas jumlah pemisah tercapai.
pub fn normalize_reader_separators(blocks: &mut Vec<ReaderBlock>) -> bool {
    for b in blocks.iter_mut() {
        if b.kind == "hr" {
            b.text.clear();
            b.image_count = 0;
            b.url.clear();
            b.note_id.clear();
            b.fold_id = 0;
            b.fold_open = false;
            b.table_caption.clear();
            b.table_rows.clear();
        }
    }
    // Berurutan jadi satu, jalur lipatan terdangkal yang
    // dipertahankan di posisi rentangnya.
    let mut i = 0;
    while i < blocks.len() {
        if blocks[i].kind != "hr" {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        let mut keep = i;
        while j < blocks.len() && blocks[j].kind == "hr" {
            if blocks[j].fold_path.len() < blocks[keep].fold_path.len() {
                keep = j;
            }
            j += 1;
        }
        if j > i + 1 {
            let kept = blocks[keep].clone();
            blocks.splice(i..j, [kept]);
        }
        i += 1;
    }
    // Awal/akhir dokumen dan awal/akhir isi lipatan:
    // wajib ada blok isi sebelum dan sesudahnya pada
    // jalur lipatan yang sama persis.
    let mut idx = 0;
    while idx < blocks.len() {
        if blocks[idx].kind != "hr" {
            idx += 1;
            continue;
        }
        let path = blocks[idx].fold_path.clone();
        let before = blocks[..idx]
            .iter()
            .any(|b| b.kind != "hr" && b.fold_path == path);
        let after = blocks[idx + 1..]
            .iter()
            .any(|b| b.kind != "hr" && b.fold_path == path);
        if before && after {
            idx += 1;
        } else {
            blocks.remove(idx);
        }
    }
    // Batas jumlah pemisah yang dipertahankan.
    let mut truncated = false;
    let mut count = 0usize;
    let mut idx = 0;
    while idx < blocks.len() {
        if blocks[idx].kind == "hr" {
            count += 1;
            if count > READER_MAX_SEPARATORS {
                blocks.remove(idx);
                truncated = true;
                continue;
            }
        }
        idx += 1;
    }
    truncated
}

/// Parse + validasi payload IPC mode baca dari halaman.
/// Ukuran diperiksa sebelum parse. Semua teks disanitasi
/// dan dibatasi di host (batas script tidak dipercaya):
/// jenis blok di luar allowlist dibuang, blok kosong
/// dibuang, blok berurutan yang teksnya sama didedupe,
/// judul/blok/total/jumlah dipotong sesuai batas dengan
/// penanda truncated. Gambar hanya jadi penanda:
/// keterangan figcaption (`c`) menyatu ke penanda dan
/// menang atas alt (`t`/`alts`), alt hanya tampil bila
/// keterangan kosong, figure banyak gambar (`n` > 1) jadi
/// satu penanda dengan alt berbeda bernomor; semuanya
/// disatukan ulang di host lewat merge_reader_image_text
/// dan gambarnya tidak pernah dimuat. Tautan
/// artikel jadi baris a tersendiri hanya kalau alamatnya
/// lolos reader_link_url (http/https berhost, tanpa
/// userinfo); skema lain dibuang jadi bukan tautan.
/// Penanda catatan (fnref) dan isi catatan (fn) wajib
/// membawa `id` yang lolos sanitize_reader_note_id dan
/// jumlahnya dibatasi; teks label penanda dibuang di host
/// (label panel buatan UI), pasangan penanda-catatan
/// dibangun reader_notes dari id itu saja. Istilah dt dan
/// definisi dd hanya diakui berkelompok dt diikuti dd
/// (normalize_reader_definition_lists); yang tidak
/// berpasangan diturunkan jadi paragraf biasa, teksnya
/// disanitasi seperti blok teks lain. Atribusi kutipan
/// qcite disanitasi dan dibatasi
/// READER_MAX_QUOTE_CITE_CHARS di host dan hanya diakui
/// persis sesudah blockquote-nya
/// (normalize_reader_quote_citations); yang yatim jadi
/// paragraf biasa, yang berurutan disatukan satu baris
/// sumber, dan atribut cite URL blockquote tidak pernah
/// diterima payload apalagi diunduh/ditampilkan mentah.
/// Judul lipatan summary disanitasi dan dibatasi
/// READER_MAX_SUMMARY_CHARS di host (boleh kosong,
/// labelnya buatan UI), id lipatan (`fid`), keadaan awal
/// (`open`), dan jalur lipatan leluhur tiap blok (`f`)
/// divalidasi ulang di normalize_reader_folds: summary
/// kembar/tanpa isi turun jadi paragraf biasa dan jalur
/// ke lipatan yang belum ada dibuang, jadi isi tidak
/// pernah terjebak tertutup tanpa judul yang bisa
/// diklik. Keadaan lipatan hidup di memori saja bersama
/// dokumennya. Blok kontak address disanitasi per baris
/// dan dibatasi jumlah baris/panjangnya di host
/// (normalize_reader_address_text), label kepalanya
/// buatan UI di luar isi; address di footer/nav/junk
/// atau bersarang aneh sudah turun jadi paragraf biasa
/// di script jadi isinya tidak hilang, dan tautan di
/// dalam address mengikuti pola tautan mode baca yang
/// sama (http/https berhost saja yang bisa diklik, host
/// asli tampil, userinfo dibuang; mailto:/tel: tetap
/// teks kontak biasa, tidak membuka aplikasi luar dan
/// tujuannya tidak pernah dihubungi). Tabel data
/// sederhana jadi satu blok table utuh yang dinormalisasi
/// ulang di host (normalize_reader_table): caption (`c`)
/// isi halaman dan baris/sel (`rows`) disanitasi dan
/// dibatasi baris/kolom/sel mana yang tercapai dulu, th
/// dan scope sahnya dipertahankan, sel kosong tetap di
/// posisi kolomnya dan baris tidak rata dirapikan tanpa
/// mengarang isi; tabel tanpa baris ber-isi turun jadi
/// paragraf caption-nya saja. Tabel layout/kompleks/
/// bersarang aneh sudah turun jadi paragraf per baris di
/// script jadi isinya tidak hilang/dobel, gambar di sel
/// penanda teks ringkas dari alt-nya tanpa unduhan, dan
/// tautan di dalam tabel mengikuti pola tautan mode baca
/// yang sama (http/https berhost saja yang bisa diklik,
/// host asli tampil, userinfo dibuang; mailto:/tel:
/// tetap teks sel biasa, tidak membuka aplikasi luar).
/// Pemisah tematik hr jadi blok hr berteks selalu kosong
/// di posisi dokumennya: teks/atribut titipan payload
/// dibuang host dan garisnya dilukis UI selebar kolom
/// teks, bukan label halaman; yang berurutan diringkas
/// satu, yang di awal/akhir dokumen atau isi lipatan
/// dibuang, dan jumlahnya dibatasi di
/// normalize_reader_separators. Hr di dalam lipatan
/// tertutup membawa jalur lipatannya jadi tidak bocor
/// sebelum dibuka, dan hr tidak masuk daftar isi atau
/// daftar catatan. Catatan samping aside artikel
/// sederhana yang langsung di alur artikel utama jadi
/// blok aside yang disanitasi dan dibatasi
/// READER_MAX_ASIDE_CHARS di host, label kecilnya buatan
/// UI di luar isi dan judul tidak dikarang dari isi
/// halaman; aside navigasi/komplementer/sidebar/promosi
/// atau bersarang aneh sudah dibuang/rata di script,
/// aside di details tertutup tidak diekstrak, aside di
/// bawah READER_MIN_ASIDE_CHARS atau yang mengulang
/// paragraf artikel persis dibuang host, dan jumlahnya
/// dibatasi READER_MAX_ASIDES di normalize_reader_asides.
/// Tautan di dalam aside mengikuti pola tautan mode baca
/// yang sama (http/https berhost saja yang bisa diklik,
/// host asli tampil, userinfo dibuang; mailto:/tel:
/// tetap teks biasa, tidak membuka aplikasi luar).
/// Rumus MathML display=block/berdiri sendiri jadi blok
/// math yang disanitasi dan dibatasi READER_MAX_MATH_CHARS
/// di host, label kecilnya buatan UI di luar isi; math
/// inline/bersarang sudah jadi teks sebaris induknya di
/// script, tautan/annotation-xml di dalamnya teks saja
/// tidak pernah jadi baris klik, math kosong dibuang,
/// math hanya-gambar (`n` >= 1, teks kosong) tampil
/// berlabel UI rumus tidak terbaca tanpa memuat sumber
/// luar, dan jumlahnya dibatasi READER_MAX_MATHS di
/// normalize_reader_maths. Penanda media video/audio
/// berdiri sendiri jadi blok video/audio yang teks
/// pendampingnya (aria-label/title/figcaption dari
/// script) disanitasi dan dibatasi
/// READER_MAX_MEDIA_TEXT_CHARS di host, label jujur
/// tidak dimuatnya buatan UI di luar isi, dan
/// jumlahnya dibatasi READER_MAX_MEDIA_BLOCKS di
/// normalize_reader_media dengan kelebihan diringkas
/// blok mediaextra (`n` jumlah media lain, teks
/// titipannya dibuang host); src/poster/track/fallback
/// tidak pernah diterima payload apalagi dimuat atau
/// jadi baris klik. Penanda sematan iframe/embed/
/// object berdiri sendiri jadi blok embed yang teks
/// pendampingnya (figcaption/aria-label/title dari
/// script) disanitasi, pola kredensial alamat di
/// dalamnya dibuang, dan dibatasi
/// READER_MAX_EMBED_TEXT_CHARS di host, host tujuannya
/// (`h`, host saja dari script) divalidasi ulang
/// reader_embed_host jadi alamat penuh/userinfo/path/
/// query/fragment titipan gugur, label tidak dimuatnya
/// buatan UI di luar isi, dan jumlahnya dibatasi
/// READER_MAX_EMBED_BLOCKS di normalize_reader_embeds
/// dengan kelebihan diringkas blok embedextra (`n`
/// jumlah sematan lain, teks/host titipannya dibuang
/// host); isi srcdoc/fallback dan alamat penuh tidak
/// pernah diterima payload apalagi dimuat atau jadi
/// baris klik, dan mailto:/tel: tidak pernah jadi
/// host/tautan sematan.
/// Alasan tidak
/// tersedia dan penanda media aktif allowlist boolean/
/// enum pendek dari script, bukan teks bebas halaman.
/// Mengembalikan (id tab, token permintaan, dokumen).
pub fn parse_reader_payload(body: &str) -> Option<(u64, u64, ReaderDoc)> {
    if body.len() > READER_MAX_PAYLOAD_BYTES {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    if v.get("cmd").and_then(|c| c.as_str()) != Some("reader") {
        return None;
    }
    let id = v.get("id").and_then(|x| x.as_u64())?;
    let token = v.get("token").and_then(|x| x.as_u64())?;
    if token == 0 {
        return None;
    }
    let (title, title_cut) = sanitize_reader_text(
        v.get("title").and_then(|t| t.as_str()).unwrap_or(""),
        READER_MAX_TITLE_CHARS,
        false,
    );
    let mut doc = ReaderDoc {
        title,
        blocks: Vec::new(),
        truncated: title_cut
            || v.get("trunc").and_then(|t| t.as_bool()).unwrap_or(false),
        unavailable: match v.get("reason").and_then(|r| r.as_str()) {
            Some("login") => ReaderUnavailable::Login,
            Some("iframe") => ReaderUnavailable::Iframe,
            _ => ReaderUnavailable::NoArticle,
        },
        media_active: v
            .get("media")
            .and_then(|m| m.as_bool())
            .unwrap_or(false),
    };
    let mut total = 0usize;
    let mut title_deduped = false;
    let raw_blocks = v.get("blocks").and_then(|b| b.as_array());
    if let Some(raw_blocks) = raw_blocks {
        for raw in raw_blocks {
            let mut kind =
                raw.get("k").and_then(|k| k.as_str()).unwrap_or("");
            if !matches!(
                kind,
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "li"
                    | "blockquote" | "qcite" | "pre" | "dt" | "dd" | "img" | "a"
                    | "fnref" | "fn" | "summary" | "address" | "table" | "hr" | "aside" | "math" | "video" | "audio" | "mediaextra" | "embed" | "embedextra"
            ) {
                continue;
            }
            // Blok img boleh tanpa `t` bila keterangan/
            // daftar alt-nya ada, fnref memang tanpa teks
            // (labelnya buatan UI), summary boleh kosong
            // (label lipatannya buatan UI), table isinya
            // terstruktur di `c`/`rows` dan bentuk ratanya
            // dibangun host, hr memang tanpa teks (garis
            // pemisahnya dilukis UI), math hanya-gambar
            // boleh tanpa teks bila `n` >= 1 (label tidak
            // terbacanya buatan UI), video/audio boleh
            // tanpa teks pendamping (label tidak dimuatnya
            // buatan UI), mediaextra memang tanpa teks
            // (label jumlahnya buatan UI), embed boleh
            // tanpa teks pendamping (label tidak dimuatnya
            // buatan UI, hostnya di `h`), embedextra
            // memang tanpa teks (label jumlahnya buatan
            // UI); jenis lain wajib teks.
            let text_raw = raw.get("t").and_then(|t| t.as_str());
            if text_raw.is_none()
                && kind != "img"
                && kind != "fnref"
                && kind != "summary"
                && kind != "table"
                && kind != "hr"
                && kind != "math"
                && kind != "video"
                && kind != "audio"
                && kind != "mediaextra"
                && kind != "embed"
                && kind != "embedextra"
            {
                continue;
            }
            let text_raw = text_raw.unwrap_or("");
            let mut image_count = 0usize;
            let mut embed_host = String::new();
            let mut table_caption = String::new();
            let mut table_rows: Vec<ReaderTableRow> = Vec::new();
            let (mut text, cut) = if kind == "table" {
                // Tabel data sederhana dinormalisasi ulang
                // di host dengan budget batas blok dan sisa
                // total dokumen, jadi bentuk ratanya tidak
                // pernah melewati keduanya. Tabel tanpa
                // baris ber-isi turun jadi paragraf
                // caption-nya saja, bukan tabel karangan.
                let budget = READER_MAX_BLOCK_CHARS
                    .min(READER_MAX_TOTAL_CHARS.saturating_sub(total));
                let (caption, rows, flat, cut) =
                    normalize_reader_table(raw, budget);
                if rows.is_empty() {
                    kind = "p";
                } else {
                    table_caption = caption;
                    table_rows = rows;
                }
                (flat, cut)
            } else if kind == "img" {
                // Penanda gambar disatukan di host:
                // keterangan `c` menang, alt `alts` (atau
                // `t` tunggal) hanya bila keterangan
                // kosong, jumlah gambar `n` dibatasi.
                let caption_raw =
                    raw.get("c").and_then(|c| c.as_str()).unwrap_or("");
                let alt_list: Vec<&str> = match raw
                    .get("alts")
                    .and_then(|a| a.as_array())
                {
                    Some(items) => items
                        .iter()
                        .filter_map(|a| a.as_str())
                        .collect(),
                    None => vec![text_raw],
                };
                let claimed = raw
                    .get("n")
                    .and_then(|n| n.as_u64())
                    .map(|n| n as usize)
                    .unwrap_or(0);
                image_count = claimed
                    .max(alt_list.len())
                    .clamp(1, READER_MAX_IMAGES_PER_FIGURE);
                merge_reader_image_text(caption_raw, &alt_list, image_count)
            } else if kind == "qcite" {
                // Atribusi kutipan: sanitasi seperti teks
                // lain lalu batasi panjangnya di host,
                // label baris sumbernya buatan UI.
                let (clean, _) =
                    sanitize_reader_text(text_raw, 2_000, false);
                // Tanda pisah pembuka atribusi halaman
                // ("— Ani") dibuang supaya tidak dobel
                // dengan label buatan UI.
                let clean = clean
                    .trim_start_matches(|c| {
                        matches!(c, '—' | '–' | '-' | ' ')
                    })
                    .to_string();
                truncate_reader_quote_cite(&clean)
            } else if kind == "address" {
                // Blok kontak: baris-barisnya dipertahankan
                // sesudah sanitasi dan batas host, label
                // kepalanya buatan UI di luar isi.
                normalize_reader_address_text(text_raw)
            } else if kind == "aside" {
                // Catatan samping: sanitasi seperti teks
                // lain lalu batasi panjangnya di host,
                // label kecilnya buatan UI di luar isi.
                let (clean, _) =
                    sanitize_reader_text(text_raw, 2_000, false);
                truncate_reader_aside_text(&clean)
            } else if kind == "math" {
                // Rumus MathML: sanitasi seperti teks lain
                // lalu batasi panjangnya di host, label
                // kecilnya buatan UI di luar isi. Penanda
                // hanya-gambar `n` dibatasi 1 dan hanya
                // berarti bila teksnya kosong; gambarnya
                // tidak pernah dimuat.
                let claimed = raw
                    .get("n")
                    .and_then(|n| n.as_u64())
                    .map(|n| n as usize)
                    .unwrap_or(0);
                image_count = claimed.min(1);
                let (clean, _) =
                    sanitize_reader_text(text_raw, 2_000, false);
                truncate_reader_math_text(&clean)
            } else if kind == "video" || kind == "audio" {
                // Penanda media: teks pendamping disanitasi
                // seperti teks lain lalu dibatasi di host,
                // label tidak dimuatnya buatan UI di luar
                // isi. Jumlah titipan `n` diabaikan: satu
                // elemen media satu penanda, dan
                // src/poster/track tidak pernah diterima.
                let (clean, _) =
                    sanitize_reader_text(text_raw, 2_000, false);
                truncate_reader_media_text(&clean)
            } else if kind == "mediaextra" {
                // Ringkasan kelebihan media: teks titipan
                // dibuang, jumlahnya (`n`) dibatasi host
                // dan labelnya buatan UI.
                image_count = raw
                    .get("n")
                    .and_then(|n| n.as_u64())
                    .map(|n| n as usize)
                    .unwrap_or(0)
                    .min(READER_MAX_MEDIA_EXTRA);
                (String::new(), false)
            } else if kind == "embed" {
                // Penanda sematan: teks pendamping
                // disanitasi seperti teks lain, pola
                // kredensial alamat di dalamnya dibuang
                // seluruh userinfo-nya, lalu dibatasi di
                // host; label tidak dimuatnya buatan UI di
                // luar isi. Host titipan (`h`) divalidasi
                // ulang: hanya host ASCII sah yang lolos,
                // alamat penuh/userinfo/path/query/
                // fragment gugur jadi kosong. Jumlah
                // titipan `n` diabaikan: satu elemen
                // sematan satu penanda, dan isi
                // srcdoc/fallback tidak pernah diterima.
                embed_host = reader_embed_host(
                    raw.get("h").and_then(|h| h.as_str()).unwrap_or(""),
                );
                let (clean, _) =
                    sanitize_reader_text(text_raw, 2_000, false);
                let (clean, _) = clean_credential_text(&clean, false);
                truncate_reader_embed_text(&clean)
            } else if kind == "embedextra" {
                // Ringkasan kelebihan sematan: teks/host
                // titipan dibuang, jumlahnya (`n`)
                // dibatasi host dan labelnya buatan UI.
                image_count = raw
                    .get("n")
                    .and_then(|n| n.as_u64())
                    .map(|n| n as usize)
                    .unwrap_or(0)
                    .min(READER_MAX_EMBED_EXTRA);
                (String::new(), false)
            } else if kind == "summary" {
                // Judul lipatan: sanitasi seperti teks lain
                // lalu batasi panjangnya di host, chevron
                // dan garis aksennya buatan UI.
                let (clean, _) =
                    sanitize_reader_text(text_raw, 2_000, false);
                truncate_reader_summary(&clean)
            } else if kind == "fnref" || kind == "hr" {
                // Teks label penanda dan teks/atribut
                // titipan pemisah dari halaman dibuang:
                // penanda tampil berlabel buatan UI dengan
                // pasangan dari fragment targetnya saja,
                // pemisah tampil sebagai garis buatan UI
                // tanpa label apa pun.
                (String::new(), false)
            } else {
                let max_chars = if kind == "a" {
                    READER_MAX_LINK_TEXT_CHARS
                } else {
                    READER_MAX_BLOCK_CHARS
                };
                sanitize_reader_text(text_raw, max_chars, kind == "pre")
            };
            // Tautan: alamat wajib lolos validasi host,
            // teks kosong diganti host tujuannya yang
            // sebenarnya, jumlahnya dibatasi. Tautan yang
            // gagal validasi dibuang, tidak jadi baris
            // yang bisa diklik.
            let mut url = String::new();
            if kind == "a" {
                let Some(valid) = raw
                    .get("u")
                    .and_then(|u| u.as_str())
                    .and_then(reader_link_url)
                else {
                    continue;
                };
                if doc.blocks.iter().filter(|b| b.kind == "a").count()
                    >= READER_MAX_LINKS
                {
                    doc.truncated = true;
                    continue;
                }
                if text.is_empty() {
                    text = host_of(&valid).unwrap_or_default();
                }
                url = valid;
            }
            // Catatan: id wajib lolos sanitasi host dan
            // jumlah penanda/isi dibatasi terpisah. Yang
            // gagal dibuang, tidak jadi baris bisa diklik.
            let mut note_id = String::new();
            if kind == "fnref" || kind == "fn" {
                let Some(valid) = raw
                    .get("id")
                    .and_then(|i| i.as_str())
                    .and_then(sanitize_reader_note_id)
                else {
                    continue;
                };
                let (cap, count) = if kind == "fnref" {
                    (
                        READER_MAX_NOTE_REFS,
                        doc.blocks.iter().filter(|b| b.kind == "fnref").count(),
                    )
                } else {
                    (
                        READER_MAX_NOTES,
                        doc.blocks.iter().filter(|b| b.kind == "fn").count(),
                    )
                };
                if count >= cap {
                    doc.truncated = true;
                    continue;
                }
                note_id = valid;
            }
            // Lipatan: id judul, keadaan awal, dan jalur
            // leluhur dari payload dibatasi bentuknya di
            // sini dan divalidasi urutan/keunikannya di
            // normalize_reader_folds sesudah semua batas.
            let fold_id = if kind == "summary" {
                raw.get("fid")
                    .and_then(|f| f.as_u64())
                    .map(|f| f as usize)
                    .unwrap_or(0)
            } else {
                0
            };
            let fold_open = kind == "summary"
                && raw.get("open").and_then(|o| o.as_bool()).unwrap_or(false);
            let fold_path: Vec<usize> = raw
                .get("f")
                .and_then(|f| f.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|i| i.as_u64())
                        .map(|i| i as usize)
                        .take(READER_MAX_FOLD_DEPTH)
                        .collect()
                })
                .unwrap_or_default();
            if text.is_empty()
                && kind != "img"
                && kind != "fnref"
                && kind != "summary"
                && kind != "hr"
                && kind != "video"
                && kind != "audio"
                && kind != "mediaextra"
                && kind != "embed"
                && kind != "embedextra"
                && !(kind == "math" && image_count > 0)
            {
                if cut {
                    doc.truncated = true;
                }
                continue;
            }
            // Judul dari h1 pertama (atau judul dokumen yang
            // sama persis) tidak ditampilkan dobel sebagai
            // blok, di posisi mana pun ia muncul pertama.
            if kind == "h1" && !title_deduped && text == doc.title {
                title_deduped = true;
                continue;
            }
            // Penanda/isi catatan tidak didedupe dari teks
            // berurutan: penanda kembar dan catatan berteks
            // sama tapi id beda tetap pasangan sendiri.
            // Istilah/definisi juga tidak: dt dan dd yang
            // teksnya sama persis, atau beberapa dt/dd
            // berurutan berteks sama, tetap kelompoknya
            // sendiri urutan dokumen. Atribusi qcite juga
            // tidak: atribusi yang teksnya sama persis
            // dengan kutipannya, atau sama dengan atribusi
            // kutipan lain, tetap baris sumbernya sendiri.
            // Judul lipatan summary juga tidak, blok kontak
            // address juga tidak (dua kontak berurutan yang
            // isinya sama tetap dua blok kontak), blok
            // table juga tidak (dua tabel berurutan yang
            // isinya sama tetap dua tabel), pemisah hr
            // juga tidak (teksnya selalu kosong, ringkasnya
            // di normalize_reader_separators), catatan
            // samping aside juga tidak di sini (pengulangan
            // paragraf artikelnya dibuang
            // normalize_reader_asides sesudah semua blok
            // terkumpul, di posisi mana pun aslinya), rumus
            // math juga tidak (dua rumus berurutan yang
            // isinya sama tetap dua rumus), penanda media
            // video/audio/mediaextra juga tidak (dua media
            // berurutan berteks pendamping sama tetap dua
            // penanda), penanda sematan embed/embedextra
            // juga tidak (dua sematan berurutan berhost/
            // berteks pendamping sama tetap dua penanda),
            // dan blok
            // berteks sama di jalur lipatan berbeda tidak
            // didedupe: isi lipatan tertutup yang teksnya
            // sama dengan blok tampil di luarnya tetap isi
            // lipatannya sendiri.
            if kind != "img"
                && kind != "fnref"
                && kind != "fn"
                && kind != "dt"
                && kind != "dd"
                && kind != "qcite"
                && kind != "summary"
                && kind != "address"
                && kind != "table"
                && kind != "hr"
                && kind != "aside"
                && kind != "math"
                && kind != "video"
                && kind != "audio"
                && kind != "mediaextra"
                && kind != "embed"
                && kind != "embedextra"
                && doc.blocks.last().is_some_and(|b| {
                    b.text == text
                        && b.fold_path == fold_path
                        && (kind != "a" || b.url == url)
                })
            {
                continue;
            }
            if doc.blocks.len() >= READER_MAX_BLOCKS {
                doc.truncated = true;
                break;
            }
            let chars = text.chars().count();
            if total + chars > READER_MAX_TOTAL_CHARS {
                let sisa = READER_MAX_TOTAL_CHARS - total;
                if sisa > 0 {
                    let potong: String = text.chars().take(sisa).collect();
                    doc.blocks.push(ReaderBlock {
                        kind: kind.to_string(),
                        text: potong,
                        image_count,
                        url: url.clone(),
                        embed_host: embed_host.clone(),
                        note_id: note_id.clone(),
                        fold_id,
                        fold_open,
                        fold_path: fold_path.clone(),
                        table_caption: table_caption.clone(),
                        table_rows: table_rows.clone(),
                    });
                }
                doc.truncated = true;
                break;
            }
            total += chars;
            if cut {
                doc.truncated = true;
            }
            doc.blocks.push(ReaderBlock {
                kind: kind.to_string(),
                text,
                image_count,
                url,
                embed_host,
                note_id,
                fold_id,
                fold_open,
                fold_path,
                table_caption,
                table_rows,
            });
        }
    }
    // Atribusi kutipan divalidasi ulang di host sesudah
    // semua batas: hanya persis sesudah blockquote yang
    // jadi baris sumber, yang yatim jadi paragraf biasa
    // dan yang berurutan disatukan.
    if normalize_reader_quote_citations(&mut doc.blocks) {
        doc.truncated = true;
    }
    // Kelompok dt/dd divalidasi ulang di host sesudah
    // semua batas: yang tidak berpasangan jadi paragraf
    // biasa, bukan daftar definisi.
    normalize_reader_definition_lists(&mut doc.blocks);
    // Lipatan divalidasi ulang di host sesudah semua
    // batas: summary kembar/tanpa isi jadi paragraf
    // biasa, jalur ke lipatan yang belum ada dibuang.
    normalize_reader_folds(&mut doc.blocks);
    // Pemisah hr diringkas/dibuang di host sesudah jalur
    // lipatannya sah: berurutan jadi satu terdangkal,
    // awal/akhir dokumen dan isi lipatan dibuang,
    // jumlahnya dibatasi.
    if normalize_reader_separators(&mut doc.blocks) {
        doc.truncated = true;
    }
    // Catatan samping aside divalidasi ulang di host
    // sesudah semua batas: yang di bawah ambang editorial
    // atau mengulang paragraf artikel persis dibuang,
    // jumlahnya dibatasi.
    if normalize_reader_asides(&mut doc.blocks) {
        doc.truncated = true;
    }
    // Blok rumus math divalidasi ulang di host sesudah
    // semua batas: yang kosong tanpa penanda
    // hanya-gambar dibuang, jumlahnya dibatasi.
    if normalize_reader_maths(&mut doc.blocks) {
        doc.truncated = true;
    }
    // Penanda media divalidasi ulang di host sesudah
    // semua batas: teks pendamping yang mengulang
    // paragraf artikel dibuang, jumlah blok media
    // dibatasi dan kelebihannya diringkas mediaextra
    // per jalur lipatan.
    if normalize_reader_media(&mut doc.blocks) {
        doc.truncated = true;
    }
    // Penanda sematan divalidasi ulang di host sesudah
    // semua batas: teks pendamping yang mengulang
    // paragraf artikel dibuang, jumlah blok sematan
    // dibatasi dan kelebihannya diringkas embedextra
    // per jalur lipatan.
    if normalize_reader_embeds(&mut doc.blocks) {
        doc.truncated = true;
    }
    // Lipatan yang isinya tinggal pemisah/catatan samping/
    // rumus/penanda media/sematan yang baru saja dibuang bukan
    // lipatan lagi:
    // summary-nya turun jadi paragraf biasa, bukan judul
    // yang membuka kosong.
    normalize_reader_folds(&mut doc.blocks);
    Some((id, token, doc))
}

/// Validasi alamat tautan artikel dari halaman: hanya
/// http/https absolut berhost yang boleh jadi baris bisa
/// diklik. javascript:/data:/file:/blob: dan skema lain
/// ditolak (tautannya jadi teks biasa di bloknya), spasi
/// dan karakter kontrol ditolak, panjang dibatasi, dan
/// seluruh userinfo dibuang supaya nama pengguna/kata
/// sandi tidak terbawa dan host tujuan sebenarnya yang
/// tampil. Mengembalikan alamat bersih siap navigasi di
/// tab yang sama.
pub fn reader_link_url(raw: &str) -> Option<String> {
    let url = raw.trim();
    if url.is_empty()
        || url.chars().count() > READER_MAX_LINK_URL_CHARS
        || url.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return None;
    }
    host_of(url)?;
    let (clean, _) = strip_url_userinfo(url);
    let clean = clean.into_owned();
    // Sesudah userinfo dibuang host wajib tetap ada;
    // alamat yang hostnya cuma userinfo samaran gugur.
    host_of(&clean)?;
    Some(clean)
}

/// Label baris tautan mode baca: teks tautan plus host
/// tujuan sebenarnya dalam kurung, jadi teks yang
/// menyamar jadi nama bank/situs lain tidak menipu
/// sebelum diklik. Teks yang sudah persis hostnya tidak
/// diulang.
pub fn reader_link_label(text: &str, url: &str) -> String {
    match host_of(url) {
        Some(host) if !text.eq_ignore_ascii_case(&host) => {
            format!("↗ {text} ({host})")
        }
        _ => format!("↗ {text}"),
    }
}

/// Artikel layak ditampilkan di mode baca menurut ambang:
/// minimal READER_MIN_PARAGRAPH_BLOCKS blok paragraf
/// (p/li/blockquote/dd definisi) dan total blok minimal
/// READER_MIN_TOTAL_CHARS huruf. Isi lipatan details
/// menghitung seperti isi biasa karena memang terekstrak
/// dan bisa dibuka di panel; bentuk rata blok table
/// menghitung total hurufnya tapi tabelnya sendiri bukan
/// blok paragraf, jadi halaman tabel saja tetap tidak
/// tersedia. Alt penanda gambar,
/// teks tautan, atribusi kutipan, judul lipatan
/// summary, blok kontak address, pemisah hr, catatan
/// samping aside, blok rumus math, penanda media
/// video/audio/mediaextra, dan penanda sematan
/// embed/embedextra tidak menghitung,
/// jadi halaman galeri/menu pendek jujur
/// tidak tersedia.
pub fn reader_available(doc: &ReaderDoc) -> bool {
    let paragraphs = doc
        .blocks
        .iter()
        .filter(|b| {
            matches!(b.kind.as_str(), "p" | "li" | "blockquote" | "dd")
        })
        .count();
    let total: usize = doc
        .blocks
        .iter()
        .filter(|b| {
            !matches!(
                b.kind.as_str(),
                "img" | "a" | "fn" | "fnref" | "qcite" | "summary" | "address" | "hr" | "aside" | "math" | "video" | "audio" | "mediaextra" | "embed" | "embedextra"
            )
        })
        .map(|b| b.text.chars().count())
        .sum();
    paragraphs >= READER_MIN_PARAGRAPH_BLOCKS && total >= READER_MIN_TOTAL_CHARS
}

/// Keadaan menu mode baca buat tab aktif: "ok" hanya
/// halaman http/https/file yang webview-nya hidup (tab
/// privat/sekali pakai termasuk, memori saja). Beranda
/// native "home" tidak pernah membuat WebView2, tab tanpa
/// webview "sleeping" tidak dibangunkan diam-diam, skema
/// lain "invalid". Selain ok item menu nonaktif berlabel
/// alasannya.
pub fn reader_menu_state(url: &str, has_view: bool) -> &'static str {
    if url == HOME_URL {
        return "home";
    }
    if !has_view {
        return "sleeping";
    }
    let scheme = url.split(':').next().unwrap_or("");
    if matches!(scheme, "http" | "https" | "file") {
        "ok"
    } else {
        "invalid"
    }
}

/// Label jujur panel mode baca saat isi tidak layak tampil,
/// per alasan ekstraksi. Dua bahasa ikut pola label lain.
pub fn reader_unavailable_label(reason: ReaderUnavailable, en: bool) -> &'static str {
    match (reason, en) {
        (ReaderUnavailable::Login, true) => {
            "Reader mode is not available for sign-in pages."
        }
        (ReaderUnavailable::Login, false) => {
            "Mode baca tidak tersedia untuk halaman masuk."
        }
        (ReaderUnavailable::Iframe, true) => {
            "Reader mode is not available on this page."
        }
        (ReaderUnavailable::Iframe, false) => {
            "Mode baca tidak tersedia untuk halaman ini."
        }
        (ReaderUnavailable::NoArticle, true) => {
            "Reader mode is not available for this page."
        }
        (ReaderUnavailable::NoArticle, false) => {
            "Mode baca tidak tersedia untuk halaman ini."
        }
    }
}

/// Penanda isi terpotong batas mode baca.
pub fn reader_truncated_label(en: bool) -> &'static str {
    if en {
        "Content was cut off because it is too long."
    } else {
        "Isi dipotong karena terlalu panjang."
    }
}

/// Label jujur tampilan lokal di kepala panel: yang
/// disederhanakan hanya tampilan di perangkat ini, isi di
/// situs asal tidak berubah dan tidak ada isi di balik
/// paywall/login/iframe yang diambil.
pub fn reader_snapshot_label(en: bool) -> &'static str {
    if en {
        "Local reader mode — a simplified view on this device"
    } else {
        "Mode baca lokal — tampilan disederhanakan di perangkat ini"
    }
}

/// Catatan media halaman yang masih jalan di bawah panel.
pub fn reader_media_label(en: bool) -> &'static str {
    if en {
        "Audio or video on this page is still playing."
    } else {
        "Audio atau video halaman ini masih berjalan."
    }
}

/// Penanda gambar yang dihilangkan, dengan keterangan/
/// alt tersanitasi yang sudah menyatu bila ada. Label
/// kurungnya buatan Hampa sendiri, jadi isi keterangan
/// tidak bisa menyamar jadi label sistem (Forseti).
/// Gambarnya tidak pernah dimuat.
pub fn reader_image_label(text: &str, en: bool) -> String {
    reader_image_label_count(text, 1, en)
}

/// Penanda satu figure berisi banyak gambar: jumlahnya
/// disebut di label yang sama, teksnya keterangan figure
/// plus alt berbeda bernomor (Pangu). Jumlah 0/1 sama
/// seperti penanda gambar tunggal.
pub fn reader_image_label_count(text: &str, count: usize, en: bool) -> String {
    if count > 1 {
        match (text.is_empty(), en) {
            (true, true) => format!("[{count} images omitted]"),
            (true, false) => format!("[{count} gambar dihilangkan]"),
            (false, true) => format!("[{count} images omitted: {text}]"),
            (false, false) => {
                format!("[{count} gambar dihilangkan: {text}]")
            }
        }
    } else {
        match (text.is_empty(), en) {
            (true, true) => "[image omitted]".into(),
            (true, false) => "[gambar dihilangkan]".into(),
            (false, true) => format!("[image omitted: {text}]"),
            (false, false) => format!("[gambar dihilangkan: {text}]"),
        }
    }
}

/// Daftar isi mode baca tampil hanya bila artikel punya
/// minimal sekian heading h2-h6 tidak kosong (Frigg): di
/// bawah itu artikel cukup digulir langsung dan daftar isi
/// hanya mendorong isi ke bawah. h1 tidak pernah masuk,
/// itu judul dokumen yang sudah jadi kepala panel (Bragi).
pub const READER_TOC_MIN_HEADINGS: usize = 4;
/// Batas tampil teks satu entri daftar isi (Khonsu): teks
/// heading tak tepercaya dibatasi, selebihnya elipsis.
pub const READER_TOC_MAX_TEXT_CHARS: usize = 120;
/// Di atas sekian entri daftar isi awalnya tertutup supaya
/// pembaca tidak disambut dinding tautan (Frigg); kepala
/// daftar isi tetap bisa diklik buat membuka/melipatnya.
pub const READER_TOC_OPEN_MAX: usize = 10;

/// Satu entri daftar isi mode baca. `block_index` indeks
/// blok heading di dokumen hasil ekstraksi: klik melompat
/// ke kemunculan persis itu lewat indeksnya, bukan lewat
/// pencocokan teks, jadi heading berjudul sama persis
/// tetap tampil semua dan masing-masing melompat ke
/// posisinya sendiri (Bragi/Hodr). `indent` langkah
/// indentasi relatif terhadap heading terdangkal yang ada,
/// dibatasi 3 (14px per langkah, maks 42px di panel).
/// Hidup di memori tab saja bersama dokumennya, tidak
/// pernah ke disk/sesi/riwayat/log (Eir).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderTocEntry {
    pub block_index: usize,
    pub level: u8,
    pub indent: usize,
    pub text: String,
}

/// Bersihkan teks heading buat baris daftar isi. Teks blok
/// sudah tersanitasi host (kontrol, override bidi,
/// zero-width, spasi diringkas); di sini ditambah buang
/// variation selector, karakter tag, ZWJ/ZWNJ, dan tumpukan
/// combining mark dibatasi dua berurutan (anti-zalgo),
/// lalu dibatasi READER_TOC_MAX_TEXT_CHARS huruf dengan
/// elipsis. Teks halaman tidak pernah dipercaya jadi label
/// sistem: nomor urut dan kepala daftar isi buatan UI.
fn clean_reader_toc_text(raw: &str) -> String {
    let mut cleaned = String::new();
    let mut combining_run = 0usize;
    for c in raw.chars() {
        match c {
            '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{e0000}'..='\u{e007f}' | '\u{e0100}'..='\u{e01ef}' => {}
            // Combining mark umum: tumpukan di atas dua
            // berurutan dibuang, huruf dasarnya tetap.
            '\u{0300}'..='\u{036f}' | '\u{1ab0}'..='\u{1aff}'
            | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}'
            | '\u{fe20}'..='\u{fe2f}' => {
                combining_run += 1;
                if combining_run <= 2 {
                    cleaned.push(c);
                }
            }
            c => {
                combining_run = 0;
                cleaned.push(c);
            }
        }
    }
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.chars().count() > READER_TOC_MAX_TEXT_CHARS {
        let mut potong: String = cleaned
            .chars()
            .take(READER_TOC_MAX_TEXT_CHARS - 1)
            .collect();
        potong.push('…');
        potong
    } else {
        cleaned
    }
}

/// Entri daftar isi dari dokumen mode baca, urutan dokumen,
/// heading duplikat dipertahankan semua. Kosong bila
/// heading h2-h6 tidak kosongnya di bawah
/// READER_TOC_MIN_HEADINGS (heading yang sesudah dibersihkan
/// kosong tidak menghitung).
pub fn reader_toc_entries(doc: &ReaderDoc) -> Vec<ReaderTocEntry> {
    let all_open: Vec<usize> = doc
        .blocks
        .iter()
        .filter(|b| b.kind == "summary")
        .map(|b| b.fold_id)
        .collect();
    reader_toc_entries_visible(doc, &all_open)
}

/// Entri daftar isi dari heading yang sedang tampil:
/// heading di dalam lipatan tertutup tidak masuk daftar
/// isi (dan tidak menghitung ambang tampilnya) sebelum
/// lipatannya dibuka; begitu dibuka ia masuk urutan
/// dokumennya seperti heading lain tanpa dobel.
pub fn reader_toc_entries_visible(
    doc: &ReaderDoc,
    open_folds: &[usize],
) -> Vec<ReaderTocEntry> {
    let mut mentah: Vec<(usize, u8, String)> = Vec::new();
    for (i, b) in doc.blocks.iter().enumerate() {
        if !reader_block_visible(b, open_folds) {
            continue;
        }
        let level = match b.kind.as_str() {
            "h2" => 2,
            "h3" => 3,
            "h4" => 4,
            "h5" => 5,
            "h6" => 6,
            _ => continue,
        };
        let text = clean_reader_toc_text(&b.text);
        if text.is_empty() {
            continue;
        }
        mentah.push((i, level, text));
    }
    if mentah.len() < READER_TOC_MIN_HEADINGS {
        return Vec::new();
    }
    let terdangkal = mentah.iter().map(|(_, level, _)| *level).min().unwrap_or(2);
    mentah
        .into_iter()
        .map(|(block_index, level, text)| ReaderTocEntry {
            block_index,
            level,
            indent: ((level - terdangkal) as usize).min(3),
            text,
        })
        .collect()
}

/// Kepala daftar isi, mengikuti bahasa UI saja (bukan
/// dwibahasa sekaligus), dengan jumlah headingnya.
pub fn reader_toc_label(n: usize, en: bool) -> String {
    if en {
        format!("Contents ({n})")
    } else {
        format!("Daftar isi ({n})")
    }
}

/// Label satu entri daftar isi: nomor urut buatan UI di
/// depan teks heading tersanitasi, jadi entri tidak bisa
/// menyamar jadi label sistem dan heading kembar tetap
/// bisa dibedakan urutannya (Khonsu).
pub fn reader_toc_entry_label(number: usize, text: &str) -> String {
    format!("{number}. {text}")
}

/// Hasil ekstraksi hanya diterima kalau token, id tab, dan
/// URL saat meminta masih sama persis dengan keadaan
/// sekarang; hasil basi (tab ganti, navigasi, panel sudah
/// ditutup) dibuang.
pub fn reader_result_current(
    pending: Option<(u64, u64, &str)>,
    got_id: u64,
    got_token: u64,
    active_id: u64,
    active_url: &str,
) -> bool {
    match pending {
        Some((token, tab_id, url)) => {
            token != 0
                && token == got_token
                && tab_id == got_id
                && tab_id == active_id
                && url == active_url
        }
        None => false,
    }
}

/// Script ekstraksi mode baca, di-evaluate ke tab aktif
/// hanya saat menu diklik. Membaca DOM yang sudah termuat
/// saja, tanpa mengubah/meminjam node halaman: kandidat
/// article/main/[role=main] dan section/div dinilai dari
/// teks paragraf + heading dengan penalti kepadatan
/// tautan, elemen semantik menang bila skornya minimal
/// 70% kandidat generik terbaik; blok allowlist h1-h6, p,
/// li (kedalaman daftar maks 6), blockquote, pre, baris
/// tabel (sel digabung, jadi pre), keterangan tabel
/// (jadi p), dan penanda img: satu figure jadi satu
/// penanda di posisi DOM figure itu dengan keterangan
/// figcaption-nya menyatu (`c`, menang atas alt), alt
/// tiap gambar (`alts`, maks 20) dan jumlah gambarnya
/// (`n`); figure berisi keterangan tanpa gambar jadi
/// blok teks keterangan biasa tanpa label gambar;
/// gambar tanpa figure jadi penanda di posisinya sendiri
/// dengan alt-nya; satu `picture` dihitung satu gambar.
/// Gambar tidak pernah dimuat/diunduh buat penanda ini.
/// Tautan http/https di dalam blok teks dan keterangan
/// sebagai baris a sesudah bloknya (maks 8 per blok, 200
/// total; skema lain tidak pernah jadi tautan). Penanda
/// catatan kaki/endnote hanya diakui dari tautan jangkar
/// internal yang targetnya ada dan tampak seperti catatan
/// (penanda di sup atau berclass/rel/aria catatan, atau
/// target berclass/id catatan atau di wadah catatan;
/// tautan kembali di dalam isi catatan dan jangkar ke
/// heading/wadah daftar tidak pernah jadi penanda):
/// baris fnref sesudah blok yang memuat penandanya
/// (maks 400) dan isi catatan fn di posisi elemen
/// catatannya (maks 200, tautan internal di dalamnya
/// dibuang dari teks, tautan http/https-nya tetap jadi
/// baris a), pasangan dibangun host dari fragment
/// target, bukan teks label penanda. Daftar definisi dl
/// diekstrak sebagai subtree utuh di posisi DOM-nya:
/// dt/dd langsung atau terbungkus div, urutan dokumen
/// dipertahankan, beberapa dt berurutan + beberapa dd
/// satu kelompok; hanya kelompok dt diikuti dd yang jadi
/// blok dt/dd, istilah/definisi yatim jadi paragraf
/// biasa. dl bersarang di dalam dt/dd diekstrak sesudah
/// induknya dan dl di dalam li/blockquote sesudah blok
/// induknya (teks induk tidak memuat isi dl), jadi tidak
/// ada isi yang dipanen dobel; dl di dalam
/// figure/pre/baris tabel tetap rata sebagai teks wadahnya.
/// Tautan http/https di dt/dd jadi baris a sesudahnya
/// (skema lain tidak pernah jadi tautan, userinfo
/// dibuang host), gambar/figure di dt/dd jadi penanda
/// gambar yang sama tanpa unduhan baru, penanda catatan
/// di dt/dd ikut sesudahnya. Kutipan blockquote
/// mempertahankan atribusinya: hanya footer/cite anak
/// langsung blockquote (cite di dalam footer itu ikut
/// teks footernya) yang jadi blok qcite persis sesudah
/// kutipannya, footer halaman biasa dan footer bukan
/// anak langsung tetap dibuang, cite sebaris di dalam
/// paragraf kutipan tetap teks kutipan, dan atribut
/// cite URL blockquote tidak pernah dibaca/diunduh/
/// ditampilkan mentah. Blockquote tanpa atribusi tampil
/// apa adanya tanpa baris kosong, atribusi tanpa isi
/// kutipan tidak jadi kutipan karangan. Blockquote
/// bersarang, di dalam li, dan di dalam dt/dd diekstrak
/// sebagai kutipannya sendiri sesudah induknya (teks
/// induk tidak memuat isi kutipan bersarang itu), jadi
/// atribusi milik induk langsungnya dan tidak dobel;
/// blockquote di dalam figure/pre/baris tabel/keterangan
/// tetap rata sebagai teks wadahnya. Tautan http/https
/// di dalam atribusi jadi baris a sesudah baris sumber
/// dengan host asli (userinfo dibuang host), penanda
/// catatan di atribusi ikut sesudahnya, tanpa unduhan
/// baru. Lipatan details/summary: hanya summary anak
/// pertama details yang jadi blok summary (id lipatan
/// `fid`, keadaan awal `open` dari atribut halaman),
/// tiap blok isi membawa jalur lipatan leluhurnya (`f`)
/// jadi panel menyembunyikan isi lipatan tertutup apa
/// pun jenisnya (tautan, gambar, heading, catatan,
/// figure, dl, blockquote) tanpa bocor ke daftar isi/
/// daftar catatan dan tanpa dobel, dan menampilkannya
/// di posisinya begitu dibuka. Summary tambahan/bukan
/// anak pertama turun jadi teks biasa, details tanpa
/// summary isinya tampil biasa, lipatan bersarang maks
/// 6 tingkat (lebih dalam rata sebagai teks biasa di
/// dalam lipatan luarnya), teks langsung dan tautan/
/// penanda langsung di details ikut sebagai isi lipatan,
/// tautan di dalam summary jadi baris tautan sesudah
/// judulnya dengan jalur summary itu sendiri (kliknya
/// mengikuti tautan host asli, userinfo dibuang host,
/// bukan membuka lipatan), dan blok di dalam summary
/// tidak jadi blok lepas lagi. Details di dalam li/
/// blockquote diekstrak sesudah induknya dan di dalam
/// dt/dd sesudah daftar definisinya (teks induk tidak
/// memuat isi lipatannya); details di dalam figure/pre/
/// baris tabel/keterangan/heading/summary tetap rata
/// sebagai teks wadahnya termasuk isi tertutupnya, jadi
/// tidak ada isi yang hilang atau dipanen dobel. Isi
/// details tertutup dibaca dari DOM yang sudah termuat
/// sama seperti isi terbuka, elemen tersembunyi/junk/
/// skip di dalamnya tetap dilewati. Blok kontak address:
/// address artikel sederhana (teks, tautan, dan jeda
/// baris saja, termasuk penanda inline biasa) jadi blok
/// address dengan baris-barisnya dipertahankan dan
/// label kepala buatan UI di panel di luar isinya;
/// address di footer/nav/header/aside/form/dialog atau
/// junk, address beranak blok/daftar/tabel/gambar/
/// details/address bersarang, dan address di dalam li/
/// blockquote/figure turun jadi paragraf biasa supaya
/// isinya tidak hilang (teks induk li/blockquote/dt/dd
/// tidak memuat isi address itu, jadi tidak dobel;
/// address di dt/dd jadi paragraf sesudah daftar
/// definisinya supaya kelompok dt/dd tidak putus).
/// Address di dalam heading/pre/summary/figcaption/
/// caption/baris tabel tetap rata sebagai teks wadahnya.
/// Address di dalam details tertutup membawa jalur
/// lipatannya seperti blok lain, jadi tidak bocor dan
/// tidak dobel sebelum lipatannya dibuka. Tautan di
/// dalam address mengikuti pola tautan mode baca yang
/// sama: http/https jadi baris a sesudahnya dengan host
/// asli (userinfo dibuang host, tujuan tidak pernah
/// dihubungi), mailto:/tel: tidak pernah jadi baris
/// bisa diklik dan tidak membuka aplikasi luar, teks
/// alamat/nomornya tetap di baris kontaknya; penanda
/// catatan di address ikut sesudahnya. Tabel data
/// sederhana terluar jadi satu blok table utuh di posisi
/// DOM-nya: caption-nya teks isi halaman di atas tabel,
/// baris/selnya apa adanya dengan th dan scope sahnya,
/// sel kosong tetap di posisi kolomnya, dan isi tabel
/// itu (caption/baris/sel/gambar/tautan/penanda di
/// dalamnya) tidak jadi blok lepas lagi jadi tidak
/// dobel. Tabel layout/kompleks/bersarang aneh (role
/// presentasi, tabel di dalam sel, sel membentang, isi
/// blok seperti daftar/figure/kutipan/details di sel,
/// satu baris/kolom, atau mayoritas tautan tanpa
/// header/caption) turun jadi paragraf caption lalu
/// paragraf per baris sel-selnya sendiri, jadi isinya
/// tidak hilang dan tabel bersarangnya rata sekali di
/// sel induknya. Tabel di dalam li/blockquote/dt/dd/
/// figcaption/pre/heading/summary/caption/address/tautan
/// tetap rata sebagai teks wadahnya; tabel di dalam
/// figure jadi blok tabelnya sendiri sesudah penanda
/// figure-nya; tabel langsung di dl jadi blok table
/// sesudahnya tanpa memutus kelompok dt/dd. Batas per
/// tabel mana yang tercapai dulu di script sebagai
/// penghemat payload (100 baris/12 kolom/1.000 sel, host
/// memvalidasi ulang), gambar di sel jadi penanda teks
/// ringkas dari alt-nya tanpa unduhan, tautan http/https
/// di caption/sel jadi baris a sesudah tabelnya dengan
/// host asli (userinfo dibuang host), mailto:/tel: tetap
/// teks sel biasa tidak bisa diklik, penanda catatan di
/// sel ikut sesudahnya dan isi catatan di dalam tabel
/// tetap isi tabelnya sekali, tidak dobel ke daftar
/// catatan. Tabel di dalam details tertutup membawa
/// jalur lipatannya seperti blok lain, jadi tidak bocor
/// dan tidak dobel sebelum lipatannya dibuka; details
/// tertutup di dalam sel hanya summary-nya yang rata.
/// Pemisah tematik hr artikel jadi blok hr berteks
/// kosong di posisi dokumennya (termasuk di dalam li,
/// blockquote, dan dt/dd atau anak langsung dl tanpa
/// memutus kelompok definisinya, dan di sekitar tabel/
/// layout tetap posisinya); atribut hr halaman tidak
/// pernah dibaca, garisnya dilukis UI selebar kolom
/// teks, bukan teks tanda hubung dari halaman. Hr
/// berurutan pada jalur lipatan yang sama dan hr di
/// awal hasil diringkas di script sebagai penghemat
/// payload, host memvalidasi ulang ringkas awal/akhir
/// dokumen dan isi lipatan serta batas jumlahnya. Hr di
/// nav/footer/header/aside/form/dialog/junk, hr
/// ber-role presentation/none atau tersembunyi, dan hr
/// di dalam heading/summary/caption/figcaption/pre/
/// address/figure/tautan dilewati; hr di sel/caption
/// tabel kompleks ikut posisi baris/caption tabelnya
/// yang turun jadi paragraf, bukan blok lepas dobel.
/// Hr di dalam details tertutup membawa jalur
/// lipatannya seperti blok lain, jadi tidak bocor ke
/// panel/daftar isi/daftar catatan sebelum lipatannya
/// dibuka dan tampil di posisinya sesudah dibuka.
/// Catatan samping aside: hanya aside sederhana yang
/// langsung di alur artikel utama (di dalam article/
/// main hasil pilihan atau wadah isi terpilih, bukan
/// bersarang di blockquote/li/dl/dt/dd/tabel/figure/
/// heading/pre/summary/caption/address/tautan/aside
/// lain) dan isinya dominan teks editorial singkat
/// 20..1.000 huruf yang jadi blok aside di posisi
/// dokumennya dengan label kecil buatan UI di panel di
/// luar isinya; aside navigasi/komplementer eksplisit/
/// sidebar/promosi/junk, aside mayoritas tautan, aside
/// beranak daftar/tabel/gambar/details/heading/form/
/// media, dan aside terlalu pendek/panjang tetap dibuang
/// seperti sebelumnya, dan isi aside yang jadi blok
/// tidak jadi blok lepas lagi jadi tidak dobel. Aside
/// di dalam li/dt/dd/sel tabel tetap rata sebagai teks
/// wadahnya sekali, aside di blockquote dilewati seperti
/// isi kutipan bersarang lain. Aside di dalam details
/// tertutup tidak diekstrak sama sekali, jadi tidak
/// bocor ke panel/daftar isi/daftar catatan; aside di
/// details terbuka membawa jalur lipatannya. Tautan
/// http/https di dalam aside jadi baris a sesudahnya
/// dengan host asli (userinfo dibuang host), mailto:/
/// tel: tetap teks biasa tidak bisa diklik, penanda
/// catatan di aside ikut sesudahnya, dan jumlah blok
/// catatan samping dibatasi 50 di script sebagai
/// penghemat payload (host memvalidasi ulang, termasuk
/// membuang aside yang mengulang paragraf artikel).
/// Rumus MathML: math display=block atau yang berdiri
/// sendiri di alur artikel jadi blok math di posisi
/// dokumennya dengan label kecil buatan UI di panel di
/// luar isinya, isinya alttext bila ada selain itu teks
/// MathML tersanitasi dengan tanda kurung struktur
/// pangkat/akar/pecahan; paragraf yang memuat math blok
/// dipecah di posisi rumusnya jadi teks sebelum, blok
/// rumus, teks sesudah tanpa dobel. Math inline di
/// tengah kalimat tetap teks sebaris di blok induknya
/// tanpa label dan tanpa memutus paragraf, dan math di
/// blockquote/li/dl/tabel/aside/heading/summary/caption/
/// figcaption/pre/address/tautan turun jadi teks sebaris
/// induknya sekali. Tautan di dalam math tidak pernah
/// jadi baris klik dan annotation-xml HTML di dalamnya
/// tidak pernah dirender, teksnya saja; annotation yang
/// mengulang rumus dilewati dan hanya dipakai bila
/// tidak ada isi lain. Math kosong dibuang, math
/// hanya-gambar tidak memuat sumber luar (alttext atau
/// penanda hanya-gambar buat label UI tidak terbaca),
/// math bersarang dikonsumsi math terluarnya sekali,
/// dan pindai satu math dibatasi 200 node/kedalaman 12
/// sebelum dirender dengan penanda terpotong bila
/// melewatinya. Math di dalam details tertutup membawa
/// jalur lipatannya seperti blok lain, jadi tidak bocor
/// sebelum lipatannya dibuka. Jumlah blok rumus dibatasi
/// 200 di script sebagai penghemat payload (host
/// memvalidasi ulang).
/// Penanda media: video/audio yang berdiri sendiri di
/// alur artikel (termasuk di figure, li, blockquote,
/// dd, dan details terbuka) jadi satu blok video/audio
/// di posisi dokumennya dengan label jujur tidak dimuat
/// buatan UI di panel di luar isinya, teks pendampingnya
/// figcaption figure-nya bila ada selain itu aria-label
/// lalu title, tanpa tombol putar/poster/pemutar semu;
/// satu elemen media satu penanda walau banyak
/// source/track dan caption figure menyatu sekali
/// tidak dobel. Media inline di tengah kalimat jadi
/// penanda teks sebaris [video]/[audio] berteks
/// pendamping ringkas di blok induknya, termasuk di
/// sel tabel, summary, pre, dan catatan; media di
/// blockquote/li/dl tidak dipanen dobel karena teks
/// induknya menyingkirkan fallback-nya. Media
/// dekoratif (aria-hidden, role presentasi/none,
/// autoplay bisu tanpa kontrol, 1x1), tersembunyi, di
/// nav/header/footer/aside/form/dialog/junk
/// sidebar/promosi, dan di details tertutup dibuang
/// total jadi tidak bocor; aside ber-media tetap
/// dibuang seperti sebelumnya. Isi fallback, track,
/// src, srcset, dan poster tidak pernah dibaca,
/// ditampilkan, dimuat, atau jadi baris klik, dan
/// tautan fallback/di dalam media serta tautan yang
/// membungkus media tidak pernah jadi baris klik.
/// Jumlah blok media dibatasi 20 di script sebagai
/// penghemat payload, kelebihannya dihitung dan
/// diringkas satu blok mediaextra di posisi kelebihan
/// pertama (host memvalidasi ulang, termasuk membuang
/// teks pendamping yang mengulang paragraf artikel).
/// Penanda sematan: iframe/embed/object yang berdiri
/// sendiri di alur artikel (termasuk di figure, li,
/// blockquote, dd, dan details terbuka) jadi satu blok
/// embed di posisi dokumennya dengan label persis
/// "Sematan — tidak dimuat di mode baca" buatan UI di
/// panel di luar isinya, host tujuan http/https saja
/// sebagai teks polos (userinfo/path/query/fragment
/// dibuang script dan host divalidasi ulang host),
/// dan teks pendampingnya figcaption figure-nya bila
/// ada selain itu aria-label lalu title, tanpa tombol
/// putar/klik memuat atau tautan; satu elemen sematan
/// satu penanda dan caption figure menyatu sekali
/// tidak dobel. Sematan inline di tengah kalimat jadi
/// penanda teks sebaris [sematan] berhost bila ada di
/// blok induknya, termasuk blockquote/daftar/sel
/// tabel/aside/summary/pre/catatan; sematan di
/// blockquote/li/dl/tabel/aside tidak dipanen dobel.
/// Sematan dekoratif (aria-hidden, role presentasi/
/// none, pelacak 1x1), tersembunyi, di nav/header/
/// footer/sidebar/promosi/junk, dan di details
/// tertutup dibuang total jadi tidak bocor; sematan
/// di dalam sematan lain hanya yang terluar dihitung.
/// Isi srcdoc dan fallback object tidak pernah dibaca
/// atau dirender, srcdoc/data:/javascript:/mailto:/
/// tel: dan skema non-http/https lain tidak
/// menampilkan host/tautan apa pun, dan tautan
/// fallback/di dalam sematan serta tautan yang
/// membungkus sematan tidak pernah jadi baris klik.
/// Jumlah blok embed dibatasi 20 di script sebagai
/// penghemat payload, kelebihannya dihitung dan
/// diringkas satu blok embedextra di posisi kelebihan
/// pertama (host memvalidasi ulang, termasuk membuang
/// teks pendamping yang mengulang paragraf artikel).
/// Nol proses/renderer/
/// unduhan baru dan tanpa shortcut baru; hasilnya memori
/// saja semua tab termasuk privat/Sekali Pakai.
/// nav/header/footer/form/dialog/iframe dan aside yang
/// tidak lolos syarat catatan samping di atas, elemen
/// tersembunyi, dan blok iklan/berbagi/rekomendasi menurut
/// class/id dilewati; blok yang mayoritas tautan dibuang;
/// blok bersarang di li/blockquote/pre/baris tabel/
/// keterangan tidak dobel.
/// Pindai maks 25.000 node, hasil maks 1.500 blok/
/// 200.000 huruf/20.000 per blok dengan penanda terpotong.
/// Halaman masuk dan isi iframe dilaporkan sebagai alasan
/// enum pendek, media yang masih jalan sebagai boolean;
/// nilai formulir tidak pernah dibaca. Tidak ada unduhan
/// apa pun; hasil teks polos dikirim balik lewat
/// window.ipc.postMessage dengan id tab + token. Batas di
/// script hanya penghemat payload, host tetap memvalidasi.
pub fn reader_extract_script(id: u64, token: u64) -> String {
    const TEMPLATE: &str = r#"(function(){var ID=__ID__,TOKEN=__TOKEN__;
function send(title,blocks,reason,media,trunc){try{window.ipc.postMessage(JSON.stringify({src:'tab',id:ID,cmd:'reader',token:TOKEN,title:title,blocks:blocks,reason:reason,media:!!media,trunc:!!trunc}));}catch(e){}}
try{
var scanned=0;
var skip='nav,header,footer,aside,form,dialog,script,style,iframe,embed,object,noscript,svg,button,select,textarea,input,[role="navigation"],[role="banner"],[role="contentinfo"],[role="complementary"],[role="dialog"]';
var junk=/(^|[-_\s])(ad|ads|advert\w*|promo\w*|share|sharing|social|related|recommend\w*|newsletter|cookie|popup|modal|sidebar|comments?|paywall|subscribe|signup|breadcrumb|pagination|toolbar)([-_\s]|$)/i;
function textOf(el,keepLines){var t='';if(keepLines){t=el.textContent||'';}else{try{t=el.innerText||'';}catch(e){}if(!t)t=el.textContent||'';t=t.replace(/\s+/g,' ');}return t.trim();}
function visible(el){var n=el;while(n&&n!==document.body){if(n.hidden||n.getAttribute&&n.getAttribute('aria-hidden')==='true')return false;n=n.parentElement;}
try{var cs=window.getComputedStyle(el);if(cs.display==='none'||cs.visibility==='hidden')return false;if(el.offsetParent===null&&cs.position!=='fixed')return false;}catch(e){}return true;}
function inDetails(el){return !!(el.closest&&el.closest('details'));}
function closedDetailsAncestor(el){var n=el.parentElement;
while(n){if(n.tagName&&n.tagName.toLowerCase()==='details'&&!n.open)return true;n=n.parentElement;}return false;}
function visibleReader(el){if(!inDetails(el))return visible(el);
var n=el;while(n&&n!==document.body){
if(n.hidden||(n.getAttribute&&n.getAttribute('aria-hidden')==='true'))return false;
try{var cs=window.getComputedStyle(n);
if(cs.display==='none'||cs.visibility==='hidden')return false;}catch(e){}
n=n.parentElement;}return true;}
function inJunk(el,root){var n=el;while(n&&n!==root){var c='';try{c=(n.className&&n.className.baseVal!==undefined?n.className.baseVal:n.className||'')+' '+(n.id||'');}catch(e){}
if(junk.test(c))return true;n=n.parentElement;}return false;}
function score(el){var s=0;var ps=el.querySelectorAll('p,li,blockquote,dd');
for(var i=0;i<ps.length;i++){if(++scanned>25000)break;var len=textOf(ps[i],false).length;if(len>=40)s+=Math.min(len,2000);}
var hs=el.querySelectorAll('h1,h2,h3');s+=hs.length*100;
var links=el.querySelectorAll('a');var linkText=0;
for(var j=0;j<links.length;j++){if(++scanned>25000)break;linkText+=textOf(links[j],false).length;}
if(linkText>s*0.5)s-=linkText;return s;}
var sem=document.querySelectorAll('article,main,[role="main"]');
var bestSem=null,bestSemScore=0;
for(var i=0;i<sem.length;i++){if(++scanned>25000)break;var c=sem[i];
if(c.closest(skip)||inJunk(c,document.body)||!visible(c))continue;
var sc=score(c);if(sc>bestSemScore){bestSemScore=sc;bestSem=c;}}
var bestGen=null,bestGenScore=0;
var gens=document.querySelectorAll('section,div');
for(var g=0;g<gens.length&&g<600;g++){if(++scanned>25000)break;var d=gens[g];
if(d.closest(skip)||inJunk(d,document.body))continue;
if(d.querySelectorAll('p').length<2)continue;
var gs=score(d);if(gs>bestGenScore){bestGenScore=gs;bestGen=d;}}
var root=document.body;
if(bestSem&&bestSemScore>=bestGenScore*0.7)root=bestSem;
else if(bestGen)root=bestGen;
else if(bestSem)root=bestSem;
if(!root){send(document.title||'',[],'none',false,false);return;}
var media=false;var medias=document.querySelectorAll('video,audio');
for(var m=0;m<medias.length;m++){if(!medias[m].paused&&!medias[m].ended){media=true;break;}}
var foldEls=[];var foldIds=[];
function foldIdOf(d){var i=foldEls.indexOf(d);return i<0?0:foldIds[i];}
function foldPathOf(el){var path=[];var skipDet=null;
function headerDet(sum){var d=sum.parentElement;
return d&&d.tagName.toLowerCase()==='details'&&foldIdOf(d)&&
d.firstElementChild===sum?d:null;}
if(el.tagName&&el.tagName.toLowerCase()==='summary')skipDet=headerDet(el);
var n=el.parentElement;
while(n){var nt=n.tagName?n.tagName.toLowerCase():'';
if(nt==='summary'&&headerDet(n))skipDet=headerDet(n);
if(nt==='details'&&n!==skipDet){var fid=foldIdOf(n);if(fid)path.unshift(fid);}
n=n.parentElement;}
return path;}
function summaryEmits(sum){var d=sum.parentElement;
if(!d||d.tagName.toLowerCase()!=='details')return false;
if(foldIdOf(d))return true;
if(d.closest(skip)||inJunk(d,root))return false;
if(d.closest('figure,figcaption,pre,table,tr,td,th,caption,h1,h2,h3,h4,h5,h6,summary,li,blockquote,dt,dd'))return false;
return true;}
var allDetails=root.querySelectorAll('details');
for(var di=0;di<allDetails.length;di++){if(++scanned>25000)break;
var det=allDetails[di];
if(foldEls.length>=300)continue;
var firstSum=det.firstElementChild;
if(!firstSum||firstSum.tagName.toLowerCase()!=='summary')continue;
if(det.closest(skip)||inJunk(det,root))continue;
if(det.closest('figure,figcaption,pre,table,tr,td,th,caption,h1,h2,h3,h4,h5,h6,summary,a,button,select,textarea,input'))continue;
if(!visibleReader(det)||!visibleReader(firstSum))continue;
if(foldPathOf(det).length>=6)continue;
foldEls.push(det);foldIds.push(foldEls.length);}
var els=root.querySelectorAll('h1,h2,h3,h4,h5,h6,p,li,blockquote,pre,figure,img,figcaption,caption,tr,table,dl,details,summary,address,hr,aside,math,video,audio,iframe,embed,object');
var linkCount=0;var currentFoldPath=[];
function foldKey(path){return path.join(',');}
function pushLinks(el,dlScope,direct){
currentFoldPath=foldPathOf(el);
if(direct&&el.tagName.toLowerCase()==='details'&&foldIdOf(el))
currentFoldPath=currentFoldPath.concat(foldIdOf(el));
if(linkCount>=200)return;var as=el.querySelectorAll('a[href]');var added=0;
for(var i=0;i<as.length&&added<8&&linkCount<200&&blocks.length<1500;i++){var a=as[i];
var href='';try{href=a.href||'';}catch(e){}
if(!/^https?:\/\//i.test(href))continue;
if(a.closest('math'))continue;
if(a.closest('video,audio')||a.querySelector('video,audio'))continue;
if(a.closest('iframe,embed,object')||a.querySelector('iframe,embed,object'))continue;
var aDl=a.closest('dl');
if(dlScope){if(aDl!==dlScope)continue;
if(a.closest('figure')&&!el.closest('figure'))continue;}
else if(aDl&&aDl!==el&&el.contains(aDl))continue;
var aBq=a.closest('blockquote');
if(aBq&&aBq!==el&&el.contains(aBq))continue;
var aAddr=a.closest('address');
if(aAddr&&aAddr!==el&&el.contains(aAddr)&&
!/^(summary|figcaption|caption|h[1-6])$/.test(el.tagName.toLowerCase()))continue;
var aSkip=a.closest(skip);
if(aSkip&&!(aSkip.tagName.toLowerCase()==='footer'&&aSkip.parentElement===el&&el.tagName.toLowerCase()==='blockquote')&&
!(el.tagName.toLowerCase()==='address'&&aAddr===el)&&
!(el.tagName.toLowerCase()==='aside'&&aSkip===el))continue;
var aDet=a.closest('details');
if(aDet&&foldIdOf(aDet)&&aDet!==el&&el.contains(aDet))continue;
var aSum=a.closest('summary');
if(aSum&&aSum!==el&&el.contains(aSum)&&summaryEmits(aSum))continue;
if(direct){var dn=a.parentElement;var directOk=true;
while(dn&&dn!==el){var dnt=dn.tagName.toLowerCase();
if(/^(p|li|ul|ol|div|section|article|blockquote|dl|dt|dd|figure|figcaption|h[1-6]|pre|tr|td|th|caption|table|details|summary|address|aside)$/.test(dnt)){directOk=false;break;}
dn=dn.parentElement;}
if(!directOk)continue;}
if((inJunk(a,root)&&!(el.tagName.toLowerCase()==='address'&&aAddr===el))||!visibleReader(a))continue;
blocks.push({k:'a',t:textOf(a,false).slice(0,300),u:href.slice(0,2048)});linkCount++;added++;}}
var blocks=[];var total=0;var paras=0;var prev='';var prevFoldKey='';var trunc=false;var title='';
var rawBlockPush=blocks.push.bind(blocks);
blocks.push=function(b){if(currentFoldPath.length)b.f=currentFoldPath.slice();
return rawBlockPush(b);};
var seenPictures=[];
var noteEls=[];var noteFrags=[];var refAnchors=[];var refFrags=[];
function classId(el){var c='';try{c=(el.className&&el.className.baseVal!==undefined?el.className.baseVal:el.className||'')+' '+(el.id||'');}catch(e){}return c.toLowerCase();}
function noteLike(el){if(/(footnote|endnote|cite_note|cite-note)/.test(classId(el)))return true;
var p=el.parentElement;var d=0;while(p&&p!==root&&d<4){if(/(footnotes|endnotes|references)/.test(classId(p)))return true;p=p.parentElement;d++;}return false;}
function refLike(a){if(a.closest('sup'))return true;
var s=classId(a)+' '+(a.getAttribute('rel')||'')+' '+(a.getAttribute('aria-label')||'');
return /(footnote|endnote|cite_ref|cite-ref|noteref|note-ref)/.test(s.toLowerCase());}
function noteElOf(t){var n=t;while(n&&n!==root){var tn=n.tagName.toLowerCase();
if(tn==='li'||tn==='p'||tn==='div'||tn==='dd'||tn==='td'||tn==='blockquote')return n;n=n.parentElement;}return null;}
var qualifiedAsides=[];var asideEls=root.querySelectorAll('aside');
for(var asi=0;asi<asideEls.length;asi++){if(++scanned>25000){trunc=true;break;}
if(!asideQualifies(asideEls[asi]))continue;
if(qualifiedAsides.length>=50){trunc=true;break;}
qualifiedAsides.push(asideEls[asi]);}
var allAnchors=root.querySelectorAll('a[href]');
for(var ai=0;ai<allAnchors.length;ai++){if(++scanned>25000)break;var aa=allAnchors[ai];
var hrefRaw=aa.getAttribute('href')||'';
if(hrefRaw.charAt(0)!=='#'||hrefRaw.length<2)continue;
if(aa.closest('math'))continue;
if(aa.closest('video,audio')||aa.querySelector('video,audio'))continue;
if(aa.closest('iframe,embed,object')||aa.querySelector('iframe,embed,object'))continue;
if(/(backref|backlink)/.test(classId(aa)))continue;
var aaSkip=aa.closest(skip);
var aaAside=aa.closest('aside');
if(aaSkip&&!(aaSkip.tagName.toLowerCase()==='footer'&&aaSkip.parentElement&&aaSkip.parentElement.tagName.toLowerCase()==='blockquote')&&
!(aaAside&&qualifiedAsides.indexOf(aaAside)>=0))continue;
if(inJunk(aa,root)||!visibleReader(aa))continue;
var frag=hrefRaw.slice(1);var decoded=frag;try{decoded=decodeURIComponent(frag);}catch(e){}
var target=document.getElementById(decoded)||document.getElementById(frag);
if(!target||target===aa)continue;
if(!root.contains(target)&&!noteLike(target))continue;
var ttag=target.tagName.toLowerCase();
if(/^h[1-6]$/.test(ttag)||ttag==='section'||ttag==='ol'||ttag==='ul'||ttag==='article'||ttag==='main'||ttag==='table'||ttag==='details'||ttag==='summary')continue;
if(target.closest(skip)||inJunk(target,root)||!visibleReader(target))continue;
if(!refLike(aa)&&!noteLike(target))continue;
var nel=noteElOf(target);if(!nel||nel===aa||nel.contains(aa))continue;
if(refAnchors.length>=400)continue;
refAnchors.push(aa);refFrags.push(frag);
if(noteFrags.indexOf(frag)<0&&noteEls.length<200){noteEls.push(nel);noteFrags.push(frag);}}
for(var ri=refAnchors.length-1;ri>=0;ri--){for(var ni=0;ni<noteEls.length;ni++){
if(noteEls[ni].contains(refAnchors[ri])){refAnchors.splice(ri,1);refFrags.splice(ri,1);break;}}}
function pushFnRefs(el,direct){
currentFoldPath=foldPathOf(el);
if(direct&&el.tagName.toLowerCase()==='details'&&foldIdOf(el))
currentFoldPath=currentFoldPath.concat(foldIdOf(el));
for(var i=0;i<refAnchors.length;i++){
if(blocks.length>=1500){trunc=true;return;}
var a=refAnchors[i];if(!el.contains(a))continue;
var aDet=a.closest('details');
if(aDet&&foldIdOf(aDet)&&aDet!==el&&el.contains(aDet))continue;
if(direct){var dn=a.parentElement;var directOk=true;
while(dn&&dn!==el){var dnt=dn.tagName.toLowerCase();
if(/^(p|li|ul|ol|div|section|article|blockquote|dl|dt|dd|figure|figcaption|h[1-6]|pre|tr|td|th|caption|table|details|summary|address|aside)$/.test(dnt)){directOk=false;break;}
dn=dn.parentElement;}
if(!directOk)continue;}
var holder=a.closest('p,li,blockquote,h1,h2,h3,h4,h5,h6,figcaption,caption,dt,dd,summary,address,aside,td,th');
if(holder&&holder!==el&&!(holder.tagName.toLowerCase()==='summary'&&
!summaryEmits(holder)&&el.contains(holder))&&
!(holder.tagName.toLowerCase()==='address'&&el.contains(holder)&&
/^(summary|figcaption|caption|h[1-6])$/.test(el.tagName.toLowerCase()))&&
!(el.tagName.toLowerCase()==='table'&&el.contains(holder)))continue;
blocks.push({k:'fnref',t:'',id:refFrags[i].slice(0,800)});}}
var emittedNotes=[];
function emitNote(el,frag){if(emittedNotes.indexOf(el)>=0)return true;emittedNotes.push(el);
currentFoldPath=foldPathOf(el);
if(blocks.length>=1500){trunc=true;return false;}
var cl=el.cloneNode(true);replaceMathInClone(cl);
replaceMediaInClone(cl,el,true);
replaceEmbedInClone(cl,el,true);
var as=cl.querySelectorAll('a[href]');
for(var i=0;i<as.length;i++){var h=as[i].getAttribute('href')||'';
if(h.charAt(0)==='#')as[i].remove();}
var t=(cl.textContent||'').replace(/\s+/g,' ').trim();if(!t)return true;
if(t.length>20000){t=t.slice(0,20000);trunc=true;}
if(total+t.length>200000){t=t.slice(0,200000-total);trunc=true;
if(t)blocks.push({k:'fn',t:t,id:frag.slice(0,800)});return false;}
blocks.push({k:'fn',t:t,id:frag.slice(0,800)});total+=t.length;pushLinks(el);return true;}
function imgOk(im){if(im.closest(skip)||inJunk(im,root)||!visibleReader(im))return false;
var r=im.getBoundingClientRect();
if(r.width<8&&r.height<8&&!closedDetailsAncestor(im))return false;
if(im.getAttribute('role')==='presentation')return false;return true;}
function ownImgs(fig){var ims=fig.querySelectorAll('img');var out=[];var pics=[];
for(var i=0;i<ims.length;i++){var im=ims[i];if(im.closest('figure')!==fig)continue;
if(!imgOk(im))continue;var pic=im.closest('picture');
if(pic&&pic.closest('figure')===fig){if(pics.indexOf(pic)>=0)continue;pics.push(pic);}
out.push(im);}return out;}
function ownCaptions(fig){var caps=fig.querySelectorAll('figcaption');var out=[];
for(var i=0;i<caps.length;i++){var cap=caps[i];if(cap.closest('figure')!==fig)continue;
if(cap.closest(skip)||inJunk(cap,root)||!visibleReader(cap))continue;
var ct=cap.querySelector('details,math,video,audio,iframe,embed,object')?blockText(cap):textOf(cap,false);
if(ct)out.push({el:cap,t:ct});}return out;}
function blockText(el){var btag=el.tagName.toLowerCase();
var extra=(btag==='li'||btag==='dt'||btag==='dd')?',blockquote,footer,address':
(btag==='dl'?',address':'');
var dets=el.querySelectorAll('details');
if(!el.querySelector('figure,figcaption,dl,math,video,audio,iframe,embed,object'+extra)&&dets.length===0)return textOf(el,false);
var cl=el.cloneNode(true);replaceMathInClone(cl);
replaceMediaInClone(cl,el,false);
replaceEmbedInClone(cl,el,false);
var rm=cl.querySelectorAll('figure,figcaption,dl'+extra+',script,style,iframe,embed,object,noscript,svg,video,audio');
for(var i=0;i<rm.length;i++)rm[i].remove();
var cdets=cl.querySelectorAll('details');
for(var d2=0;d2<dets.length&&d2<cdets.length;d2++){
if(foldIdOf(dets[d2]))cdets[d2].remove();}
var cblks=cl.querySelectorAll('p,li,ul,ol,div,section,article,details,summary,blockquote,dt,dd,dl,table,tr,td,th,caption,figcaption,h1,h2,h3,h4,h5,h6,pre');
for(var b2=0;b2<cblks.length;b2++)cblks[b2].insertAdjacentText('beforeend',' ');
return (cl.textContent||'').replace(/\s+/g,' ').trim();}
function summaryText(el){
if(!el.querySelector('details,math,video,audio,iframe,embed,object'))return textOf(el,false);
var cl=el.cloneNode(true);replaceMathInClone(cl);
replaceMediaInClone(cl,el,true);
replaceEmbedInClone(cl,el,true);
var rm=cl.querySelectorAll('script,style,iframe,embed,object,noscript,svg,video,audio');
for(var i=0;i<rm.length;i++)rm[i].remove();
var cblks=cl.querySelectorAll('p,li,ul,ol,div,section,article,details,summary,blockquote,dt,dd,dl,table,tr,td,th,caption,figcaption,h1,h2,h3,h4,h5,h6,pre');
for(var b2=0;b2<cblks.length;b2++)cblks[b2].insertAdjacentText('beforeend',' ');
return (cl.textContent||'').replace(/\s+/g,' ').trim();}
function directText(el){var parts=[];
for(var i=0;i<el.childNodes.length;i++){var c=el.childNodes[i];
if(c.nodeType===3)parts.push(c.data);
else if(c.nodeType===1&&c.tagName.toLowerCase()==='math'&&
!mathDisplayBlock(c)&&!mathStandalone(c))
parts.push(mathInlineText(c));}
return parts.join(' ').replace(/\s+/g,' ').trim();}
function emitTextBlock(kind,t,extra){if(!t&&kind!=='summary')return true;
if(blocks.length>=1500){trunc=true;return false;}
if(t.length>20000){t=t.slice(0,20000);trunc=true;}
var b={k:kind,t:t};
if(extra){for(var key in extra)b[key]=extra[key];}
if(total+t.length>200000){t=t.slice(0,200000-total);trunc=true;b.t=t;
if(t||kind==='summary')blocks.push(b);prev='';return false;}
blocks.push(b);total+=t.length;
if(kind==='p'||kind==='li')paras++;
prev=t;prevFoldKey=foldKey(currentFoldPath);return true;}
var separatorCount=0;
function emitSeparator(el){
currentFoldPath=foldPathOf(el);
if(blocks.length>=1500){trunc=true;return false;}
if(separatorCount>=300){trunc=true;return true;}
if(blocks.length===0)return true;
var last=blocks[blocks.length-1];
if(last.k==='hr'&&foldKey(last.f||[])===foldKey(currentFoldPath))
return true;
blocks.push({k:'hr',t:''});separatorCount++;prev='';return true;}
var doneAddress=[];var deferredAddress=[];var dlDepth=0;
function addressSimple(el){var all=el.querySelectorAll('*');
if(all.length>200)return false;
for(var i=0;i<all.length;i++){var t=all[i].tagName.toLowerCase();
if(!/^(a|br|span|strong|em|b|i|u|s|small|sub|sup|abbr|time|code|kbd|samp|mark|wbr|data|dfn|cite|q)$/.test(t))return false;
if(inJunk(all[i],el))return false;}
return true;}
function addressText(el){var parts=[];var count=0;var stop=false;
function walk(n){for(var i=0;i<n.childNodes.length&&!stop;i++){var c=n.childNodes[i];
if(c.nodeType===3){parts.push(c.data);continue;}
if(c.nodeType!==1)continue;
if(++count>10000){stop=true;trunc=true;break;}
var t=c.tagName.toLowerCase();
if(t==='iframe'||t==='embed'||t==='object'){
if(embedOk(c))parts.push(' '+embedInlineText(c)+' ');continue;}
if(t==='script'||t==='style'||t==='noscript'||t==='svg'||t==='input'||t==='select'||t==='textarea'||t==='video'||t==='audio')continue;
if(c.hidden||c.getAttribute('aria-hidden')==='true')continue;
var disp='';try{var cs=window.getComputedStyle(c);
if(cs.display==='none'||cs.visibility==='hidden')continue;disp=cs.display||'';}catch(e){}
if(inJunk(c,el))continue;
if(t==='br'){parts.push('\n');continue;}
if(t==='math'){parts.push(' '+mathInlineText(c)+' ');continue;}
if(t==='details'&&!c.open){var sum=c.firstElementChild;
if(sum&&sum.tagName.toLowerCase()==='summary')walk(sum);continue;}
var blocky=/^(p|div|li|dt|dd|tr|td|th|h[1-6]|blockquote|figure|figcaption|dl|details|summary|address|footer|header|nav|aside|section|article|form|dialog|table|ul|ol|pre|hr|button|label)$/.test(t)||
/^(block|list-item|flex|grid|table|table-row|table-cell)$/.test(disp);
if(blocky)parts.push('\n');
walk(c);
if(blocky)parts.push('\n');}}
walk(el);
var rawLines=parts.join('').split('\n');var lines=[];
for(var j=0;j<rawLines.length;j++){
var line=rawLines[j].replace(/\s+/g,' ').trim();
if(line)lines.push(line);}
return lines.join('\n');}
function emitAddress(el,forceP){
if(doneAddress.indexOf(el)>=0)return true;doneAddress.push(el);
currentFoldPath=foldPathOf(el);
var lines=addressText(el);if(!lines)return true;
var simple=!forceP&&addressSimple(el);
var t=simple?lines:lines.replace(/\n/g,' ');
if(t.length>4000){t=t.slice(0,4000);trunc=true;}
if(!emitTextBlock(simple?'address':'p',t))return false;
prev='';pushLinks(el);pushFnRefs(el);prev='';return true;}
function asideText(el){var parts=[];var count=0;var stop=false;
function walk(n){for(var i=0;i<n.childNodes.length&&!stop;i++){var c=n.childNodes[i];
if(c.nodeType===3){parts.push(c.data);continue;}
if(c.nodeType!==1)continue;
if(++count>10000){stop=true;trunc=true;break;}
var t=c.tagName.toLowerCase();
if(t==='math'){parts.push(' '+mathInlineText(c)+' ');continue;}
if(t==='iframe'||t==='embed'||t==='object'){
if(embedOk(c))parts.push(' '+embedInlineText(c)+' ');continue;}
if(t==='script'||t==='style'||t==='noscript'||t==='svg'||t==='button'||t==='select'||t==='textarea'||t==='input'||t==='nav'||t==='header'||t==='form'||t==='dialog'||t==='aside'||t==='figure'||t==='figcaption'||t==='dl'||t==='table'||t==='ul'||t==='ol'||t==='details'||t==='summary'||t==='address'||t==='hr'||t==='img'||t==='video'||t==='audio'||t==='canvas'||t==='fieldset'||t==='pre'||t==='li'||t==='dt'||t==='dd'||t==='section'||t==='article'||/^h[1-6]$/.test(t))continue;
if(c.hidden||c.getAttribute('aria-hidden')==='true')continue;
try{var cs=window.getComputedStyle(c);if(cs.display==='none'||cs.visibility==='hidden')continue;}catch(e){}
if(inJunk(c,el))continue;
if(t==='br'){parts.push(' ');continue;}
walk(c);
if(t==='p'||t==='div'||t==='blockquote'||t==='footer'||t==='cite')parts.push(' ');}}
walk(el);return parts.join(' ').replace(/\s+/g,' ').trim();}
function asideQualifies(el){
var role=(el.getAttribute('role')||'').trim().toLowerCase();
if(role==='complementary'||role==='navigation'||role==='banner'||role==='contentinfo'||role==='dialog'||role==='search'||role==='presentation'||role==='none')return false;
if(inJunk(el,root)||!visibleReader(el))return false;
if(closedDetailsAncestor(el))return false;
var par=el.parentElement;
if(par&&par.closest('nav,header,footer,form,dialog,blockquote,li,ul,ol,dl,dt,dd,table,tr,td,th,figure,figcaption,pre,h1,h2,h3,h4,h5,h6,summary,caption,address,a,button,select,textarea,input,aside,iframe,embed,object,[role="complementary"],[role="navigation"],[role="banner"],[role="contentinfo"],[role="dialog"]'))return false;
if(root===document.body&&!el.closest('article,main,[role="main"]'))return false;
var all=el.querySelectorAll('*');
if(all.length>200)return false;
for(var i=0;i<all.length;i++){var t=all[i].tagName.toLowerCase();
if(all[i].closest('math'))continue;
if(!/^(p|div|blockquote|cite|footer|span|a|br|strong|em|b|i|u|s|small|sub|sup|abbr|time|code|kbd|samp|mark|wbr|data|dfn|q|iframe|embed|object)$/.test(t))return false;
var drole=(all[i].getAttribute('role')||'').trim().toLowerCase();
if(drole==='complementary'||drole==='navigation'||drole==='banner'||drole==='contentinfo'||drole==='dialog'||drole==='search')return false;
if(inJunk(all[i],el))return false;}
var text=asideText(el);
var textNoEmbed=text.replace(/\[sematan(?:: [^\]]*)?\]/g,'').trim();
if(textNoEmbed.length<20||text.length>1000)return false;
var links=el.querySelectorAll('a[href]');var linkText=0;var linkN=0;
for(var j=0;j<links.length;j++){if(links[j].closest('math'))continue;
linkN++;linkText+=textOf(links[j],false).length;}
if(linkN>8)return false;
if(linkText>text.length*0.5)return false;
return true;}
var doneAside=[];
function emitAside(el){
if(doneAside.indexOf(el)>=0)return true;doneAside.push(el);
if(qualifiedAsides.indexOf(el)<0)return true;
currentFoldPath=foldPathOf(el);
var t=asideText(el);if(!t)return true;
if(!emitTextBlock('aside',t))return false;
prev='';pushLinks(el);pushFnRefs(el);prev='';return true;}
var mathCount=0;
function mathClean(t){return t.replace(/\s+/g,' ').trim()
.replace(/\s+([,.;:!?%\)\]\}])/g,'$1')
.replace(/([\(\[\{√])\s+/g,'$1')
.replace(/\s*([\^_])\s*/g,'$1')
.replace(/\s*\/\s*/g,'/');}
function mathHidden(el){var n=el;
while(n&&n.nodeType===1){
if(n.hidden||n.getAttribute('aria-hidden')==='true')return true;
var st=(n.getAttribute('style')||'').toLowerCase();
if(/display\s*:\s*none|visibility\s*:\s*hidden/.test(st))return true;
n=n.parentElement;}
return false;}
function mathVisible(el){
if(mathHidden(el))return false;
var n=el;
while(n&&n!==document.body){
try{var cs=window.getComputedStyle(n);
if(cs.display==='none'||cs.visibility==='hidden')return false;}catch(e){}
n=n.parentElement;}
return true;}
function mathData(el){
if(mathHidden(el))return null;
var alt=(el.getAttribute('alttext')||'').replace(/\s+/g,' ').trim();
var hasImg=!!el.querySelector('img');
if(alt){if(alt.length>2000)trunc=true;return {t:alt.slice(0,2000),img:false};}
var state={nodes:0,over:false};
function elKids(n){var out=[];for(var i=0;i<n.childNodes.length;i++)
if(n.childNodes[i].nodeType===1)out.push(n.childNodes[i]);return out;}
function render(n,depth){
if(state.over)return '';
if(++state.nodes>200){state.over=true;return '';}
if(depth>12){state.over=true;return '';}
if(n.nodeType===3)return n.data;
if(n.nodeType!==1)return '';
var t=n.tagName.toLowerCase();
if(t==='annotation'||t==='annotation-xml'||t==='script'||t==='style'||
t==='iframe'||t==='noscript'||t==='svg'||t==='img'||t==='object'||
t==='embed'||t==='form'||t==='button'||t==='input'||t==='select'||
t==='textarea'||t==='mphantom')return '';
if(t==='mglyph')return n.getAttribute('alt')||'';
if(t==='mspace')return ' ';
var cs=elKids(n);
function part(i){return cs[i]?render(cs[i],depth+1):'';}
function joined(sep){var ps=[];for(var i=0;i<cs.length;i++){
var r=render(cs[i],depth+1);if(r&&r.trim())ps.push(r.trim());}
return ps.join(sep);}
if(t==='msup'&&cs.length>=2)return part(0)+'^('+part(1)+')';
if(t==='msub'&&cs.length>=2)return part(0)+'_('+part(1)+')';
if(t==='msubsup'&&cs.length>=3)
return part(0)+'_('+part(1)+')^('+part(2)+')';
if(t==='mfrac'&&cs.length>=2)return '('+part(0)+')/('+part(1)+')';
if(t==='msqrt')return '√('+joined(' ')+')';
if(t==='mroot'&&cs.length>=2)
return '('+part(0)+')^(1/('+part(1)+'))';
if(t==='mover'&&cs.length>=2)return part(0)+'^('+part(1)+')';
if(t==='munder'&&cs.length>=2)return part(0)+'_('+part(1)+')';
if(t==='munderover'&&cs.length>=3)
return part(0)+'_('+part(1)+')^('+part(2)+')';
if(t==='mfenced'){var open=n.getAttribute('open');
var close=n.getAttribute('close');
var seps=n.getAttribute('separators')||',';
return (open===null?'(':open)+joined(seps.charAt(0)||',')+
(close===null?')':close);}
if(t==='mtable')return joined('; ');
if(t==='mtr'||t==='mlabeledtr')return joined(' | ');
if(t==='maction')return part(0);
var parts=[];
for(var i=0;i<n.childNodes.length;i++){
var r2=render(n.childNodes[i],depth+1);
if(r2)parts.push(r2);}
return parts.join(' ');}
var text=mathClean(render(el,0));
if(state.over){trunc=true;
if(text)text=text.slice(0,999).trim()+' …';}
if(!text){
var anns=el.querySelectorAll('annotation,annotation-xml');
for(var ai=0;ai<anns.length&&!text;ai++){
var annParts=[];var annCount=0;
function annWalk(n,depth){
if(annCount>200||depth>12)return;
if(n.nodeType===3){annParts.push(n.data);return;}
if(n.nodeType!==1)return;
if(++annCount>200)return;
var at=n.tagName.toLowerCase();
if(at==='script'||at==='style'||at==='iframe'||at==='noscript'||
at==='svg'||at==='img'||at==='object'||at==='embed'||at==='form'||
at==='button'||at==='input'||at==='select'||at==='textarea'||
(depth>0&&(at==='annotation'||at==='annotation-xml')))return;
for(var i=0;i<n.childNodes.length;i++)annWalk(n.childNodes[i],depth+1);
annParts.push(' ');}
annWalk(anns[ai],0);
text=mathClean(annParts.join(' '));}
if(text.length>2000){text=text.slice(0,2000);trunc=true;}}
if(!text&&state.over)return {t:'…',img:false};
if(!text&&hasImg)return {t:'',img:true};
if(!text)return null;
if(text.length>2000){text=text.slice(0,2000);trunc=true;}
return {t:text,img:false};}
function mathInlineText(el){
var data=mathData(el);
if(!data)return '';
if(!data.t)return '[rumus]';
if(data.t.length>200)return data.t.slice(0,199).trim()+'…';
return data.t;}
function replaceMathInClone(cl){
var ms=cl.querySelectorAll('math');
for(var i=0;i<ms.length;i++){
var m=ms[i];
if(m.parentElement&&m.parentElement.closest('math'))continue;
var t=mathInlineText(m);
if(m.parentNode)m.parentNode.replaceChild(
document.createTextNode(t?' '+t+' ':' '),m);}}
function mathDisplayBlock(el){
return (el.getAttribute('display')||'').trim().toLowerCase()==='block';}
function onlyMathChildren(par,node){
for(var i=0;i<par.childNodes.length;i++){
var c=par.childNodes[i];
if(c===node)continue;
if(c.nodeType===3){if(c.data.trim())return false;continue;}
if(c.nodeType!==1)continue;
var t=c.tagName.toLowerCase();
if(t==='br'||t==='math')continue;
if(/^(p|div|section|article|main|ul|ol|li|blockquote|table|figure|figcaption|details|summary|dl|dt|dd|h[1-6]|pre|hr|aside|address|header|footer|nav|form|dialog)$/.test(t))continue;
if((c.textContent||'').trim())return false;
if(c.querySelector('img,math,figure,table,video,audio'))return false;}
return true;}
function mathStandalone(el){
var node=el;
while(node.parentElement){
var par=node.parentElement;
if(!onlyMathChildren(par,node))return false;
var pt=par.tagName.toLowerCase();
if(/^(span|font|b|i|em|strong|small|sub|sup)$/.test(pt)){
node=par;continue;}
return true;}
return true;}
function emitMath(el){
currentFoldPath=foldPathOf(el);
if(mathCount>=200){trunc=true;return true;}
if(blocks.length>=1500){trunc=true;return false;}
var data=mathData(el);
if(!data)return true;
var t=data.t;
if(total+t.length>200000){t=t.slice(0,200000-total);trunc=true;
if(t||data.img){var b0={k:'math',t:t};if(data.img&&!t)b0.n=1;
blocks.push(b0);mathCount++;}prev='';return false;}
var b={k:'math',t:t};if(data.img&&!t)b.n=1;
blocks.push(b);mathCount++;total+=t.length;prev='';return true;}
var mediaCount=0;var mediaExtraBlock=null;var doneMedia=[];
function mediaKind(el){return el.tagName.toLowerCase();}
function mediaCompanion(el){
var t=(el.getAttribute('aria-label')||'').replace(/\s+/g,' ').trim();
if(!t)t=(el.getAttribute('title')||'').replace(/\s+/g,' ').trim();
return t.slice(0,1000);}
function mediaInlineText(el){
var t=mediaCompanion(el);
if(t.length>120)t=t.slice(0,119).trim()+'…';
return t?'['+mediaKind(el)+': '+t+']':'['+mediaKind(el)+']';}
function mediaVisible(el){var n=el;
while(n&&n!==document.body){
if(n.hidden||(n.getAttribute&&n.getAttribute('aria-hidden')==='true'))return false;
try{var cs=window.getComputedStyle(n);
if(cs.visibility==='hidden')return false;
if(cs.display==='none'&&!(n===el&&mediaKind(el)==='audio'))return false;}catch(e){}
n=n.parentElement;}return true;}
function mediaOk(el){
if(el.closest(skip)||inJunk(el,root))return false;
if(closedDetailsAncestor(el))return false;
var role=(el.getAttribute('role')||'').trim().toLowerCase();
if(role==='presentation'||role==='none')return false;
if(el.hasAttribute('autoplay')&&el.hasAttribute('muted')&&
!el.hasAttribute('controls'))return false;
if(!mediaVisible(el))return false;
var r=el.getBoundingClientRect();
if(r.width>0&&r.height>0&&r.width<=2&&r.height<=2)return false;
return true;}
function onlyMediaChildren(par,node){
for(var i=0;i<par.childNodes.length;i++){
var c=par.childNodes[i];
if(c===node)continue;
if(c.nodeType===3){if(c.data.trim())return false;continue;}
if(c.nodeType!==1)continue;
var t=c.tagName.toLowerCase();
if(t==='br'||t==='video'||t==='audio')continue;
if(/^(p|div|section|article|main|ul|ol|li|blockquote|table|figure|figcaption|details|summary|dl|dt|dd|h[1-6]|pre|hr|aside|address|header|footer|nav|form|dialog)$/.test(t))continue;
if((c.textContent||'').trim())return false;
if(c.querySelector('img,figure,table,video,audio'))return false;}
return true;}
function mediaStandalone(el){
var node=el;
while(node.parentElement){
var par=node.parentElement;
if(!onlyMediaChildren(par,node))return false;
var pt=par.tagName.toLowerCase();
if(/^(span|font|b|i|em|strong|small|sub|sup)$/.test(pt)){
node=par;continue;}
return /^(p|div|section|article|main|li|blockquote|dd|figure|details|body)$/.test(pt);}
return false;}
function emitMedia(el,cap){
if(doneMedia.indexOf(el)>=0)return true;doneMedia.push(el);
currentFoldPath=foldPathOf(el);
if(blocks.length>=1500){trunc=true;return false;}
if(mediaCount>=20){
if(!mediaExtraBlock){
mediaExtraBlock={k:'mediaextra',t:'',n:0};
blocks.push(mediaExtraBlock);}
mediaExtraBlock.n++;trunc=true;prev='';return true;}
var t=(cap||mediaCompanion(el)).slice(0,1000);
if(total+t.length>200000){t=t.slice(0,200000-total);trunc=true;
blocks.push({k:mediaKind(el),t:t});mediaCount++;prev='';return false;}
blocks.push({k:mediaKind(el),t:t});mediaCount++;
total+=t.length;prev='';return true;}
function replaceMediaInClone(cl,orig,inlineAll){
var oms=[];var all=orig.querySelectorAll('video,audio');
for(var i=0;i<all.length;i++)
if(!all[i].closest('math'))oms.push(all[i]);
var cms=cl.querySelectorAll('video,audio');
for(var j=0;j<cms.length&&j<oms.length;j++){
var m=oms[j];var cm=cms[j];if(!cm.parentNode)continue;
var txt='';
if(mediaOk(m)&&(inlineAll||!mediaStandalone(m)))
txt=' '+mediaInlineText(m)+' ';
cm.parentNode.replaceChild(document.createTextNode(txt),cm);}}
var embedCount=0;var embedExtraBlock=null;var doneEmbed=[];
function embedHost(el){var tag=el.tagName.toLowerCase();
if(tag==='iframe'&&el.hasAttribute('srcdoc'))return '';
var raw=el.getAttribute(tag==='object'?'data':'src');
if(!raw)return '';
try{var u=new URL(raw,document.baseURI);
if(u.protocol!=='http:'&&u.protocol!=='https:')return '';
return (u.hostname||'').slice(0,253);}catch(e){return '';}}
function embedCompanion(el){
var t=(el.getAttribute('aria-label')||'').replace(/\s+/g,' ').trim();
if(!t)t=(el.getAttribute('title')||'').replace(/\s+/g,' ').trim();
return t.slice(0,1000);}
function embedInlineText(el){var h=embedHost(el);
return h?'[sematan: '+h+']':'[sematan]';}
function embedVisible(el){var n=el;
while(n&&n!==document.body){
if(n.hidden||(n.getAttribute&&n.getAttribute('aria-hidden')==='true'))return false;
try{var cs=window.getComputedStyle(n);
if(cs.display==='none'||cs.visibility==='hidden')return false;}catch(e){}
n=n.parentElement;}return true;}
function embedOk(el){
var par=el.parentElement;
if(par&&par.closest('iframe,embed,object'))return false;
if(inJunk(el,root))return false;
if(closedDetailsAncestor(el))return false;
var role=(el.getAttribute('role')||'').trim().toLowerCase();
if(role==='presentation'||role==='none')return false;
if(par&&par.closest('nav,header,footer,form,dialog,[role="navigation"],[role="banner"],[role="contentinfo"],[role="complementary"],[role="dialog"],[role="search"]'))return false;
if(!embedVisible(el))return false;
var r=el.getBoundingClientRect();
if(r.width>0&&r.height>0&&r.width<=2&&r.height<=2)return false;
var aw=parseFloat(el.getAttribute('width'));
var ah=parseFloat(el.getAttribute('height'));
if(aw>0&&ah>0&&aw<=2&&ah<=2)return false;
try{var ecs=window.getComputedStyle(el);
var cw=parseFloat(ecs.width);var ch=parseFloat(ecs.height);
if(cw>0&&ch>0&&cw<=2&&ch<=2)return false;}catch(e){}
return true;}
function onlyEmbedChildren(par,node){
for(var i=0;i<par.childNodes.length;i++){
var c=par.childNodes[i];
if(c===node)continue;
if(c.nodeType===3){if(c.data.trim())return false;continue;}
if(c.nodeType!==1)continue;
var t=c.tagName.toLowerCase();
if(t==='br'||t==='iframe'||t==='embed'||t==='object')continue;
if(/^(p|div|section|article|main|ul|ol|li|blockquote|table|figure|figcaption|details|summary|dl|dt|dd|h[1-6]|pre|hr|aside|address|header|footer|nav|form|dialog)$/.test(t))continue;
if((c.textContent||'').trim())return false;
if(c.querySelector('img,figure,table,video,audio'))return false;}
return true;}
function embedStandalone(el){
var node=el;
while(node.parentElement){
var par=node.parentElement;
if(!onlyEmbedChildren(par,node))return false;
var pt=par.tagName.toLowerCase();
if(/^(span|font|b|i|em|strong|small|sub|sup|a)$/.test(pt)){
node=par;continue;}
return /^(p|div|section|article|main|li|blockquote|dd|figure|details|aside|body)$/.test(pt);}
return false;}
function emitEmbed(el,cap){
if(doneEmbed.indexOf(el)>=0)return true;doneEmbed.push(el);
currentFoldPath=foldPathOf(el);
if(blocks.length>=1500){trunc=true;return false;}
if(embedCount>=20){
if(!embedExtraBlock){
embedExtraBlock={k:'embedextra',t:'',n:0};
blocks.push(embedExtraBlock);}
embedExtraBlock.n++;trunc=true;prev='';return true;}
var t=(cap||embedCompanion(el)).slice(0,1000);
var h=embedHost(el);
if(total+t.length>200000){t=t.slice(0,200000-total);trunc=true;
blocks.push({k:'embed',t:t,h:h});embedCount++;prev='';return false;}
blocks.push({k:'embed',t:t,h:h});embedCount++;
total+=t.length;prev='';return true;}
function replaceEmbedInClone(cl,orig,inlineAll){
var oes=[];var all=orig.querySelectorAll('iframe,embed,object');
for(var i=0;i<all.length;i++)
if(!all[i].closest('math'))oes.push(all[i]);
var cms=cl.querySelectorAll('iframe,embed,object');
for(var j=0;j<cms.length&&j<oes.length;j++){
var m=oes[j];var cm=cms[j];if(!cm.parentNode)continue;
var txt='';
if(embedOk(m)&&(inlineAll||!embedStandalone(m)))
txt=' '+embedInlineText(m)+' ';
cm.parentNode.replaceChild(document.createTextNode(txt),cm);}}
function ownEmbeds(fig){var ms=fig.querySelectorAll('iframe,embed,object');
var out=[];
for(var i=0;i<ms.length;i++){var m=ms[i];
if(m.closest('figure')!==fig)continue;
if(m.closest('figcaption,blockquote,li,dl,table,details,summary,pre,address,dt,button,select,textarea,input'))continue;
if(!embedOk(m))continue;
out.push(m);}return out;}
function ownMedia(fig){var ms=fig.querySelectorAll('video,audio');
var out=[];
for(var i=0;i<ms.length;i++){var m=ms[i];
if(m.closest('figure')!==fig)continue;
if(m.closest('figcaption,blockquote,li,dl,table,details,summary,pre,address,dt,a,button,select,textarea,input'))continue;
if(!mediaOk(m))continue;
out.push(m);}return out;}
function emitFigure(fig,dlScope){
var fimgs=ownImgs(fig);var fmedia=ownMedia(fig);
var fembeds=ownEmbeds(fig);
var fcaps=ownCaptions(fig);var fparts=[];
for(var fi=0;fi<fcaps.length;fi++)fparts.push(fcaps[fi].t);
var fcap=fparts.join(' ');
currentFoldPath=foldPathOf(fig);
if(fimgs.length===0&&fmedia.length===0&&fembeds.length===0){
if(fcap&&!(fcap===prev&&foldKey(currentFoldPath)===prevFoldKey)){
var ft=fcap;
if(ft.length>20000){ft=ft.slice(0,20000);trunc=true;}
if(total+ft.length>200000){ft=ft.slice(0,200000-total);trunc=true;
if(ft)blocks.push({k:'p',t:ft});return false;}
blocks.push({k:'p',t:ft});total+=ft.length;prev=ft;
prevFoldKey=foldKey(currentFoldPath);paras++;}
for(var fl=0;fl<fcaps.length;fl++){
pushLinks(fcaps[fl].el,dlScope);pushFnRefs(fcaps[fl].el);}
return true;}
function emitImgs(){
if(fimgs.length===0)return true;
var falts=[];
for(var fa=0;fa<fimgs.length&&falts.length<20;fa++)
falts.push((fimgs[fa].getAttribute('alt')||'').slice(0,300));
currentFoldPath=foldPathOf(fig);
blocks.push({k:'img',t:falts.length?falts[0]:'',
c:(fmedia.length||fembeds.length)?'':fcap.slice(0,2000),n:fimgs.length,alts:falts});
return true;}
var capForMedia=fmedia.length>0&&(fembeds.length===0||
(fmedia[0].compareDocumentPosition(fembeds[0])&
Node.DOCUMENT_POSITION_FOLLOWING)!==0);
function emitMedias(){
for(var fm=0;fm<fmedia.length;fm++){
if(!emitMedia(fmedia[fm],fm===0&&capForMedia?fcap:''))return false;}
return true;}
function emitEmbeds(){
for(var fe=0;fe<fembeds.length;fe++){
if(!emitEmbed(fembeds[fe],fe===0&&!capForMedia?fcap:''))return false;}
return true;}
var figGroups=[];
if(fimgs.length)figGroups.push({el:fimgs[0],fn:emitImgs});
if(fmedia.length)figGroups.push({el:fmedia[0],fn:emitMedias});
if(fembeds.length)figGroups.push({el:fembeds[0],fn:emitEmbeds});
figGroups.sort(function(x,y){
return (x.el.compareDocumentPosition(y.el)&
Node.DOCUMENT_POSITION_FOLLOWING)!==0?-1:1;});
for(var fg=0;fg<figGroups.length;fg++){
if(!figGroups[fg].fn())return false;}
for(var fl2=0;fl2<fcaps.length;fl2++){
pushLinks(fcaps[fl2].el,dlScope);pushFnRefs(fcaps[fl2].el);}
prev='';return true;}
function mathBlockInP(m,p){
if(m.parentElement&&m.parentElement.closest('math'))return false;
if(m.closest('a,button,select,textarea,input,details,summary'))return false;
if(!mathVisible(m))return false;
return mathDisplayBlock(m)||mathStandalone(m);}
function pHasBlockMath(el){
var ms=el.querySelectorAll('math');
for(var i=0;i<ms.length;i++)if(mathBlockInP(ms[i],el))return true;
return false;}
function emitParagraphWithMath(el){
var linkText=0;var as=el.querySelectorAll('a');
for(var i=0;i<as.length;i++){
if(as[i].closest('math'))continue;
var aDet=as[i].closest('details');
if(aDet&&foldIdOf(aDet)&&el.contains(aDet))continue;
linkText+=textOf(as[i],false).length;}
if(linkText>blockText(el).length*0.6)return true;
var segments=[];var cur='';
function flush(){var t=cur.replace(/\s+/g,' ').trim();
if(t)segments.push({k:'p',t:t});cur='';}
function walk(n){
for(var i=0;i<n.childNodes.length;i++){
var c=n.childNodes[i];
if(c.nodeType===3){cur+=c.data;continue;}
if(c.nodeType!==1)continue;
var t=c.tagName.toLowerCase();
if(t==='math'&&!(c.parentElement&&c.parentElement.closest('math'))){
if(mathBlockInP(c,el)){flush();segments.push({k:'math',el:c});}
else cur+=' '+mathInlineText(c)+' ';
continue;}
if(t==='script'||t==='style'||t==='iframe'||t==='noscript'||
t==='svg'||t==='button'||t==='select'||t==='textarea'||t==='input'||
t==='form'||t==='dialog'||t==='nav'||t==='header'||t==='footer'||
t==='aside'||t==='figure'||t==='figcaption'||t==='dl'||t==='table'||
t==='details'||t==='summary'||t==='address'||t==='hr'||t==='img'||
t==='canvas'||t==='object'||t==='embed')
continue;
if(t==='video'||t==='audio'){
if(mediaOk(c)&&!mediaStandalone(c))cur+=' '+mediaInlineText(c)+' ';
continue;}
if(t==='iframe'||t==='embed'||t==='object'){
if(embedOk(c)&&!embedStandalone(c))cur+=' '+embedInlineText(c)+' ';
continue;}
if(c.hidden||c.getAttribute('aria-hidden')==='true')continue;
try{var cs=window.getComputedStyle(c);
if(cs.display==='none'||cs.visibility==='hidden')continue;}catch(e){}
if(t==='br'){cur+=' ';continue;}
walk(c);
if(/^(p|div|li|dt|dd|tr|td|th|blockquote|section|article|ul|ol|pre)$/.test(t))cur+=' ';}}
walk(el);flush();
for(var si=0;si<segments.length;si++){
currentFoldPath=foldPathOf(el);
if(segments[si].k==='p'){
if(!emitTextBlock('p',segments[si].t))return false;}
else if(!emitMath(segments[si].el))return false;}
pushLinks(el);pushFnRefs(el);prev='';return true;}
var doneTables=[];
function tableImgMarker(alt){return alt?'[gambar: '+alt+']':'[gambar]';}
function tableCellData(cell){var parts=[];var alts=[];var count=0;var stop=false;var hasHr=false;
function walk(n){for(var i=0;i<n.childNodes.length&&!stop;i++){var c=n.childNodes[i];
if(c.nodeType===3){parts.push(c.data);continue;}
if(c.nodeType!==1)continue;
if(++count>10000){stop=true;trunc=true;break;}
var t=c.tagName.toLowerCase();
if(t==='video'||t==='audio'){
if(mediaOk(c))parts.push(' '+mediaInlineText(c)+' ');
continue;}
if(t==='iframe'||t==='embed'||t==='object'){
if(embedOk(c))parts.push(' '+embedInlineText(c)+' ');
continue;}
if(t==='script'||t==='style'||t==='noscript'||t==='svg'||t==='button'||t==='select'||t==='textarea'||t==='input')continue;
if(c.hidden||c.getAttribute('aria-hidden')==='true')continue;
try{var cs=window.getComputedStyle(c);
if(cs.display==='none'||cs.visibility==='hidden')continue;}catch(e){}
if(inJunk(c,cell))continue;
if(t==='br'){parts.push(' ');continue;}
if(t==='math'){parts.push(' '+mathInlineText(c)+' ');continue;}
if(t==='hr'){var hrole=(c.getAttribute('role')||'').toLowerCase();
if(hrole!=='presentation'&&hrole!=='none')hasHr=true;
parts.push(' ');continue;}
if(t==='img'){if(imgOk(c)&&alts.length<8)
alts.push((c.getAttribute('alt')||'').replace(/\s+/g,' ').trim().slice(0,160));continue;}
if(t==='details'&&!c.open){var sum=c.firstElementChild;
if(sum&&sum.tagName.toLowerCase()==='summary')walk(sum);continue;}
walk(c);
if(/^(p|div|li|dt|dd|tr|td|th|caption|figcaption|h[1-6]|blockquote|figure|dl|details|summary|address|section|article|table|ul|ol|pre|footer|header)$/.test(t))parts.push(' ');}}
walk(cell);
var text=parts.join(' ').replace(/\s+/g,' ').trim();
if(text.length>20000){text=text.slice(0,20000);trunc=true;}
return {t:text,alts:alts,hr:hasHr};}
function emitTable(tbl){
doneTables.push(tbl);
currentFoldPath=foldPathOf(tbl);
var captionEl=tbl.caption&&tbl.caption.parentElement===tbl?tbl.caption:null;
var captionText='';var captionHr=false;
if(captionEl&&!inJunk(captionEl,tbl)&&visibleReader(captionEl)){
var capData=tableCellData(captionEl);captionText=capData.t;captionHr=!!capData.hr;
for(var ca=0;ca<capData.alts.length;ca++)
captionText=(captionText?captionText+' ':'')+tableImgMarker(capData.alts[ca]);}
if(captionText.length>1000){captionText=captionText.slice(0,1000);trunc=true;}
var rowEls=[];var allRows=tbl.rows?tbl.rows:tbl.querySelectorAll('tr');
for(var ri=0;ri<allRows.length;ri++){var rowEl=allRows[ri];
if(rowEl.closest('table')!==tbl)continue;
if(inJunk(rowEl,tbl)||!visibleReader(rowEl))continue;
rowEls.push(rowEl);}
var complexSel='ul,ol,dl,figure,figcaption,blockquote,address,details,summary,h1,h2,h3,h4,h5,h6,pre,form,iframe,video,audio,button,select,textarea,input,table,hr,section,article,header,footer,nav,aside,fieldset,object,embed,canvas';
var role=(tbl.getAttribute('role')||'').toLowerCase();
var simple=role!=='presentation'&&role!=='none'&&!tbl.querySelector('table');
if(captionEl&&captionEl.querySelector(complexSel))simple=false;
var maxCols=0;var hasHeader=false;
var scanRows=Math.min(rowEls.length,100);
for(var si=0;si<scanRows;si++){var scanCells=rowEls[si].cells;
if(scanCells.length>maxCols)maxCols=scanCells.length;
for(var sj=0;sj<scanCells.length&&sj<12;sj++){var scanCell=scanCells[sj];
if(scanCell.tagName.toLowerCase()==='th')hasHeader=true;
if(scanCell.colSpan>1||scanCell.rowSpan>1)simple=false;
if(scanCell.querySelector(complexSel))simple=false;}}
if(rowEls.length<2||maxCols<2)simple=false;
if(!hasHeader&&!captionText&&rowEls.length<3)simple=false;
var rowsData=[];var cellTotal=0;var budget=20000-captionText.length;
var linkTextLen=0;var totalTextLen=0;var anyContent=!!captionText;
var takeRows=simple?Math.min(rowEls.length,100):Math.min(rowEls.length,1500);
if(rowEls.length>takeRows)trunc=true;
for(var i=0;i<takeRows;i++){var cells=rowEls[i].cells;
var takeCols=simple?Math.min(cells.length,12):Math.min(cells.length,50);
if(cells.length>takeCols)trunc=true;
var rowData={cells:[]};
for(var j=0;j<takeCols;j++){
if(simple&&cellTotal>=1000){trunc=true;break;}
var cell=cells[j];var data;
if(inJunk(cell,tbl)||!visibleReader(cell))data={t:'',alts:[]};
else data=tableCellData(cell);
var header=cell.tagName.toLowerCase()==='th';var scope='';
if(header){var sc=(cell.getAttribute('scope')||'').trim().toLowerCase();
if(sc==='col'||sc==='row'||sc==='colgroup'||sc==='rowgroup')scope=sc;}
if(simple){var room=Math.max(0,budget-3);
if(data.t.length>room){data.t=data.t.slice(0,room);trunc=true;}
budget-=data.t.length+3;
for(var ai=0;ai<data.alts.length;ai++){
var altRoom=Math.max(0,budget);
if(data.alts[ai].length>altRoom){data.alts[ai]=data.alts[ai].slice(0,altRoom);trunc=true;}
budget-=data.alts[ai].length;}}
var cellOut={t:data.t,h:header,s:scope,alts:data.alts};
if(data.hr)cellOut.hr=true;
rowData.cells.push(cellOut);
cellTotal++;totalTextLen+=data.t.length;
if(data.t||data.alts.length)anyContent=true;
if(simple&&!hasHeader&&!captionText){
var cellLinks=cell.querySelectorAll('a[href]');
for(var li=0;li<cellLinks.length;li++)
linkTextLen+=textOf(cellLinks[li],false).length;}}
rowsData.push(rowData);
if(simple&&cellTotal>=1000){if(i+1<rowEls.length)trunc=true;break;}
if(simple&&budget<=0){if(i+1<rowEls.length)trunc=true;break;}}
if(!anyContent){prev='';return true;}
if(simple&&!hasHeader&&!captionText&&totalTextLen>0&&
linkTextLen>totalTextLen*0.6)simple=false;
for(var ni=0;ni<noteEls.length;ni++){
if(tbl.contains(noteEls[ni])&&emittedNotes.indexOf(noteEls[ni])<0)
emittedNotes.push(noteEls[ni]);}
if(simple){
var flatParts=[];if(captionText)flatParts.push(captionText);
for(var fi=0;fi<rowsData.length;fi++){
var flatCells=[];
for(var fj=0;fj<rowsData[fi].cells.length;fj++)
flatCells.push(rowsData[fi].cells[fj].t);
flatParts.push(flatCells.join(' | '));}
var flat=flatParts.join('\n');
if(blocks.length>=1500){trunc=true;return false;}
if(total+flat.length<=200000){
blocks.push({k:'table',t:flat,c:captionText,rows:rowsData});
total+=flat.length;prev='';
if(captionEl)pushLinks(captionEl);
for(var pi=0;pi<rowsData.length;pi++)pushLinks(rowEls[pi]);
pushFnRefs(tbl);prev='';return true;}}
if(captionText&&!emitTextBlock('p',captionText))return false;
if(captionHr&&!emitSeparator(tbl))return false;
for(var bi=0;bi<rowsData.length;bi++){
var rowParts=[];var rowAny=false;var rowHr=false;
for(var bj=0;bj<rowsData[bi].cells.length;bj++){
var bc=rowsData[bi].cells[bj];var cellText=bc.t;
if(bc.hr)rowHr=true;
for(var ba=0;ba<bc.alts.length;ba++)
cellText=(cellText?cellText+' ':'')+tableImgMarker(bc.alts[ba]);
if(cellText)rowAny=true;
rowParts.push(cellText||'—');}
if(rowAny&&!emitTextBlock('p',rowParts.join(' | ')))return false;
if(rowHr&&!emitSeparator(tbl))return false;}
prev='';
if(captionEl)pushLinks(captionEl);
for(var qi=0;qi<rowsData.length;qi++)pushLinks(rowEls[qi]);
pushFnRefs(tbl);prev='';return true;}
function dlEmittable(dl){
if(dl.closest(skip)||inJunk(dl,root))return false;
if(dl.closest('figure,pre,tr,summary'))return false;
if(!visibleReader(dl))return false;
var anc=dl.parentElement;var depth=0;
while(anc&&anc!==root){var tn=anc.tagName.toLowerCase();
if(tn==='ul'||tn==='ol')depth++;anc=anc.parentElement;}
return depth<=6;}
function collectQuoteText(el,isQuote){var parts=[];var count=0;var stop=false;
function walk(n){for(var i=0;i<n.childNodes.length&&!stop;i++){var c=n.childNodes[i];
if(c.nodeType===3){parts.push(c.data);continue;}
if(c.nodeType!==1)continue;
if(++count>10000){stop=true;trunc=true;break;}
var t=c.tagName.toLowerCase();
if(t==='math'){parts.push(' '+mathInlineText(c)+' ');continue;}
if(t==='video'||t==='audio'){
if(mediaOk(c)&&!mediaStandalone(c))
parts.push(' '+mediaInlineText(c)+' ');
continue;}
if(t==='iframe'||t==='embed'||t==='object'){
if(embedOk(c)&&!embedStandalone(c))
parts.push(' '+embedInlineText(c)+' ');
continue;}
if(t==='script'||t==='style'||t==='noscript'||t==='svg'||t==='button'||t==='select'||t==='textarea'||t==='input'||t==='nav'||t==='header'||t==='aside'||t==='form'||t==='dialog'||t==='footer'||t==='figure'||t==='figcaption'||t==='dl'||t==='blockquote'||t==='address')continue;
if(t==='details'&&foldIdOf(c))continue;
if(isQuote&&t==='cite'&&c.parentElement===el)continue;
if(c.hidden||c.getAttribute('aria-hidden')==='true')continue;
try{var cs=window.getComputedStyle(c);if(cs.display==='none'||cs.visibility==='hidden')continue;}catch(e){}
if(t==='br'){parts.push(' ');continue;}
walk(c);
if(t==='p'||t==='li'||t==='div'||t==='tr'||t==='td'||t==='th'||t==='caption'||t==='table'||t==='cite'||/^h[1-6]$/.test(t))parts.push(' ');}}
walk(el);return parts.join(' ').replace(/\s+/g,' ').trim();}
function quoteChildVisible(k){var n=k;
while(n&&n!==document.body){if(n.hidden||(n.getAttribute&&n.getAttribute('aria-hidden')==='true'))return false;n=n.parentElement;}
try{var cs=window.getComputedStyle(k);if(cs.display==='none'||cs.visibility==='hidden')return false;}catch(e){}
return true;}
function quoteAttribution(el){var parts=[];var kids=el.children;
for(var i=0;i<kids.length;i++){var k=kids[i];var t=k.tagName.toLowerCase();
if(t!=='footer'&&t!=='cite')continue;
if(inJunk(k,root)||!quoteChildVisible(k))continue;
var txt=collectQuoteText(k,false);if(txt)parts.push(txt);}
return parts.join(' — ');}
function emitQuote(el,dlScope){
for(var ni=0;ni<noteEls.length;ni++){if(noteEls[ni]===el)return emitNote(el,noteFrags[ni]);}
currentFoldPath=foldPathOf(el);
var t=collectQuoteText(el,true);
if(!t||(!dlScope&&t===prev&&foldKey(currentFoldPath)===prevFoldKey))return true;
if(blocks.length>=1500){trunc=true;return false;}
if(t.length>20000){t=t.slice(0,20000);trunc=true;}
if(total+t.length>200000){t=t.slice(0,200000-total);trunc=true;
if(t)blocks.push({k:'blockquote',t:t});prev='';return false;}
blocks.push({k:'blockquote',t:t});total+=t.length;prev=t;
prevFoldKey=foldKey(currentFoldPath);paras++;
var cite=quoteAttribution(el);
if(cite){
if(blocks.length>=1500){trunc=true;return false;}
if(cite.length>1000)cite=cite.slice(0,1000);
if(total+cite.length>200000){cite=cite.slice(0,200000-total);trunc=true;
if(cite)blocks.push({k:'qcite',t:cite});return false;}
blocks.push({k:'qcite',t:cite});total+=cite.length;}
pushLinks(el,dlScope);pushFnRefs(el);return true;}
var doneDl=[];
function emitDlAttachments(el,dl){
var media=el.querySelectorAll('figure,img,blockquote,address,hr,video,audio,iframe,embed,object');
for(var i=0;i<media.length;i++){var m=media[i];var mt=m.tagName.toLowerCase();
if(m.closest('dl')!==dl)continue;
var mDet=m.closest('details');
if(mDet&&foldIdOf(mDet)&&el.contains(mDet))continue;
currentFoldPath=foldPathOf(m);
if(mt==='img'&&m.closest('figure'))continue;
if(mt==='blockquote'){if(m.closest('figure'))continue;
if(!emitQuote(m,dl))return false;continue;}
if(mt==='address'){
if(m.closest('figcaption,caption,pre,tr,td,th,summary,h1,h2,h3,h4,h5,h6'))continue;
if(!visibleReader(m))continue;
deferredAddress.push(m);continue;}
if(mt==='hr'){
if(m.closest('figure,figcaption,pre,table,tr,td,th,caption,h1,h2,h3,h4,h5,h6,summary,address,a'))continue;
var mrole=(m.getAttribute('role')||'').toLowerCase();
if(mrole==='presentation'||mrole==='none')continue;
if(!visibleReader(m))continue;
if(!emitSeparator(m))return false;continue;}
if(mt==='video'||mt==='audio'){
if(m.closest('figure,figcaption,pre,table,tr,td,th,caption,h1,h2,h3,h4,h5,h6,summary,address,dt,a,button,select,textarea,input'))continue;
if(!mediaOk(m)||!mediaStandalone(m))continue;
if(!emitMedia(m))return false;continue;}
if(mt==='iframe'||mt==='embed'||mt==='object'){
if(m.closest('figure,figcaption,pre,table,tr,td,th,caption,h1,h2,h3,h4,h5,h6,summary,address,dt,button,select,textarea,input'))continue;
if(!embedOk(m)||!embedStandalone(m))continue;
if(!emitEmbed(m))return false;continue;}
if(blocks.length>=1500){trunc=true;return false;}
if(mt==='figure'){if(!emitFigure(m,dl))return false;continue;}
if(!imgOk(m))continue;
var pic=m.closest('picture');
if(pic){if(seenPictures.indexOf(pic)>=0)continue;seenPictures.push(pic);}
blocks.push({k:'img',t:(m.getAttribute('alt')||'').slice(0,300)});}
pushLinks(el,dl);pushFnRefs(el);
var nested=el.querySelectorAll('dl');
for(var d=0;d<nested.length;d++){var nd=nested[d];
var anc=nd.parentElement;var own=true;
while(anc&&anc!==el){if(anc.tagName.toLowerCase()==='dl'){own=false;break;}anc=anc.parentElement;}
if(!own||doneDl.indexOf(nd)>=0)continue;
var ndDet=nd.closest('details');
if(ndDet&&foldIdOf(ndDet)&&el.contains(ndDet))continue;
if(nd.closest(skip)||inJunk(nd,root)||!visibleReader(nd))continue;
if(!emitDl(nd))return false;}
return true;}
function emitDl(dl){dlDepth++;
var ok=emitDlInner(dl);dlDepth--;
if(dlDepth===0){var def=deferredAddress;deferredAddress=[];
if(ok){for(var di2=0;di2<def.length;di2++){
if(!emitAddress(def[di2],true)){ok=false;break;}}}}
return ok;}
function emitDlInner(dl){
doneDl.push(dl);currentFoldPath=foldPathOf(dl);
var items=[];var kids=dl.children;
for(var i=0;i<kids.length;i++){var k=kids[i];var kt=k.tagName.toLowerCase();
if(kt==='dt'||kt==='dd'||kt==='p'||kt==='hr')items.push(k);
else if(kt==='div'){var sub=k.children;
for(var s2=0;s2<sub.length;s2++){var st=sub[s2].tagName.toLowerCase();
if(st==='dt'||st==='dd'||st==='p'||st==='hr')items.push(sub[s2]);}}}
var entries=[];
for(var a=0;a<items.length;a++){var it=items[a];
if(it.closest(skip)||inJunk(it,root)||!visibleReader(it))continue;
var noteIdx=-1;
for(var n2=0;n2<noteEls.length;n2++){
if(noteEls[n2]===it||noteEls[n2].contains(it)){noteIdx=n2;break;}}
if(noteIdx>=0){entries.push({el:it,kind:'fn',t:'',note:noteIdx});continue;}
if(it.tagName.toLowerCase()==='hr'){
var irole=(it.getAttribute('role')||'').toLowerCase();
if(irole==='presentation'||irole==='none')continue;
entries.push({el:it,kind:'hr',t:'',note:-1});continue;}
var t=blockText(it);
if(!t&&!it.querySelector('dl,figure,img,blockquote,address,video,audio,iframe,embed,object'))continue;
var itTag=it.tagName.toLowerCase();
entries.push({el:it,kind:(t||itTag==='dt'||itTag==='dd')?itTag:'p',t:t,note:-1});}
if(entries.length===0){
var ft2=blockText(dl);
if(ft2&&ft2!==prev){
if(blocks.length>=1500){trunc=true;prev='';return false;}
if(ft2.length>20000){ft2=ft2.slice(0,20000);trunc=true;}
if(total+ft2.length>200000){ft2=ft2.slice(0,200000-total);trunc=true;
if(ft2)blocks.push({k:'p',t:ft2});prev='';return false;}
blocks.push({k:'p',t:ft2});total+=ft2.length;paras++;}
if(!emitDirectDl(kids)){prev='';return false;}
prev='';return true;}
var group=[];var hasDt=false;var hasDd=false;
function closeGroup(){
if(!(hasDt&&hasDd)){for(var g=0;g<group.length;g++)group[g].kind='p';}
group=[];hasDt=false;hasDd=false;}
for(var e=0;e<entries.length;e++){var en=entries[e];
if(en.kind==='hr')continue;
if(en.kind==='fn'||en.kind==='p'){closeGroup();continue;}
if(en.kind==='dt'&&hasDd)closeGroup();
if(en.kind==='dt')hasDt=true;else hasDd=true;
group.push(en);}
closeGroup();
for(var e2=0;e2<entries.length;e2++){var en2=entries[e2];
currentFoldPath=foldPathOf(dl);
if(en2.kind==='fn'){
if(!emitNote(noteEls[en2.note],noteFrags[en2.note])){prev='';return false;}
continue;}
if(en2.kind==='hr'){
if(!emitSeparator(en2.el)){prev='';return false;}
continue;}
if(en2.t){
if(blocks.length>=1500){trunc=true;prev='';return false;}
var t2=en2.t;
if(t2.length>20000){t2=t2.slice(0,20000);trunc=true;}
if(total+t2.length>200000){t2=t2.slice(0,200000-total);trunc=true;
if(t2)blocks.push({k:en2.kind,t:t2});prev='';return false;}
blocks.push({k:en2.kind,t:t2});total+=t2.length;
if(en2.kind==='dd'||en2.kind==='p')paras++;}
if(!emitDlAttachments(en2.el,dl)){prev='';return false;}}
if(!emitDirectDl(kids)){prev='';return false;}
prev='';return true;}
function emitDirectDl(kids){
for(var c2=0;c2<kids.length;c2++){var ck=kids[c2];
var cands=ck.tagName.toLowerCase()==='dl'?[ck]:
ck.tagName.toLowerCase()==='div'?ck.children:[];
for(var c3=0;c3<cands.length;c3++){var cd=cands[c3];
if(cd.tagName.toLowerCase()!=='dl'||doneDl.indexOf(cd)>=0)continue;
if(cd.closest(skip)||inJunk(cd,root)||!visibleReader(cd))continue;
if(!emitDl(cd))return false;}}
return true;}
for(var j2=0;j2<els.length;j2++){if(++scanned>25000){trunc=true;break;}
if(blocks.length>=1500){trunc=true;break;}
var el=els[j2];var tag=el.tagName.toLowerCase();
currentFoldPath=foldPathOf(el);
var inDoneTable=false;var ancNode=el.parentElement;
while(ancNode&&ancNode!==root){
if(ancNode.tagName&&ancNode.tagName.toLowerCase()==='table'&&
doneTables.indexOf(ancNode)>=0){inDoneTable=true;break;}
ancNode=ancNode.parentElement;}
if(inDoneTable)continue;
if(tag==='aside'){
if(!emitAside(el))break;
continue;}
if(tag==='address'){
if(el.closest('iframe,embed,object'))continue;
if(el.parentElement&&el.parentElement.closest('address'))continue;
if(!visibleReader(el))continue;
var addrNote=-1;for(var ani=0;ani<noteEls.length;ani++){
if(noteEls[ani]===el||noteEls[ani].contains(el)){addrNote=ani;break;}}
if(addrNote>=0){
if(!emitNote(noteEls[addrNote],noteFrags[addrNote]))break;continue;}
if(el.closest('pre,h1,h2,h3,h4,h5,h6,summary,figcaption,caption,tr,td,th'))continue;
var ancDlA=el.parentElement?el.parentElement.closest('dl'):null;
if(ancDlA&&root.contains(ancDlA)){
var betweenFoldA=false;var bnA=el.parentElement;
while(bnA&&bnA!==ancDlA){
if(bnA.tagName.toLowerCase()==='details'&&foldIdOf(bnA)){betweenFoldA=true;break;}
bnA=bnA.parentElement;}
if(!betweenFoldA){
if(el.closest('dt,dd')&&dlEmittable(ancDlA))continue;
if(!emitAddress(el,true))break;continue;}}
var forceAddrP=!!el.closest(skip)||inJunk(el,root)||
!!el.closest('li,blockquote,figure');
if(!emitAddress(el,forceAddrP))break;
continue;}
if(tag!=='img'&&el.closest('address'))continue;
if((el.closest(skip)&&tag!=='iframe'&&tag!=='embed'&&
tag!=='object')||inJunk(el,root))continue;
var ownerNote=-1;for(var oni=0;oni<noteEls.length;oni++){
if(noteEls[oni]===el||noteEls[oni].contains(el)){ownerNote=oni;break;}}
if(ownerNote>=0){if(!emitNote(noteEls[ownerNote],noteFrags[ownerNote]))break;continue;}
if(tag==='table'){
if(el.closest('li,blockquote,dt,dd,figcaption,pre,h1,h2,h3,h4,h5,h6,summary,caption,address,a,button,select,textarea,input'))continue;
if(!visibleReader(el))continue;
if(!emitTable(el))break;
continue;}
var ancDl=el.parentElement?el.parentElement.closest('dl'):null;
if(ancDl&&root.contains(ancDl)){
var betweenFold=false;var bn=el.parentElement;
while(bn&&bn!==ancDl){
if(bn.tagName.toLowerCase()==='details'&&foldIdOf(bn)){betweenFold=true;break;}
bn=bn.parentElement;}
if(!betweenFold)continue;}
if(tag==='hr'){
if(el.closest('figure,figcaption,pre,table,tr,td,th,caption,h1,h2,h3,h4,h5,h6,summary,address,a,button,select,textarea,input'))continue;
var hrole=(el.getAttribute('role')||'').toLowerCase();
if(hrole==='presentation'||hrole==='none')continue;
if(!visibleReader(el))continue;
var hdepth=0;var hanc=el.parentElement;
while(hanc&&hanc!==root){var htn=hanc.tagName.toLowerCase();
if(htn==='ul'||htn==='ol')hdepth++;hanc=hanc.parentElement;}
if(hdepth>6)continue;
if(!emitSeparator(el))break;
continue;}
if(tag==='details'){
if(foldIdOf(el))continue;
if(el.closest('figure,figcaption,pre,tr,td,th,caption,h1,h2,h3,h4,h5,h6,summary,li,blockquote,dt,dd'))continue;
if(!visibleReader(el))continue;
currentFoldPath=foldPathOf(el);
var directT=directText(el);
if(directT&&!emitTextBlock('p',directT))break;
pushLinks(el,null,true);pushFnRefs(el,true);
prev='';continue;}
if(tag==='summary'){
var sumDet=el.parentElement;
var sumIsDet=sumDet&&sumDet.tagName.toLowerCase()==='details';
if(sumIsDet&&foldIdOf(sumDet)&&sumDet.firstElementChild===el){
if(!visibleReader(el))continue;
currentFoldPath=foldPathOf(sumDet);
if(!emitTextBlock('summary',summaryText(el).slice(0,1000),
{fid:foldIdOf(sumDet),open:!!sumDet.open}))break;
prev='';
pushLinks(el);pushFnRefs(el);
currentFoldPath=foldPathOf(sumDet).concat(foldIdOf(sumDet));
var foldDirectT=directText(sumDet);
if(foldDirectT&&!emitTextBlock('p',foldDirectT))break;
pushLinks(sumDet,null,true);pushFnRefs(sumDet,true);
prev='';continue;}
if(sumIsDet&&!summaryEmits(el))continue;
if(!sumIsDet&&el.closest('figure,figcaption,pre,tr,td,th,caption,h1,h2,h3,h4,h5,h6,summary,li,blockquote,dt,dd'))continue;
if(!visibleReader(el))continue;
currentFoldPath=foldPathOf(el);
var sumT=summaryText(el);
if(sumT&&!emitTextBlock('p',sumT))break;
pushLinks(el);pushFnRefs(el);
prev='';continue;}
if(el.closest('summary')&&tag!=='img'&&tag!=='figure')continue;
if(tag==='dl'){
if(el.closest('figure,pre,tr'))continue;
var danc=el.parentElement;var ddepth=0;
while(danc&&danc!==root){var dtn=danc.tagName.toLowerCase();
if(dtn==='ul'||dtn==='ol')ddepth++;danc=danc.parentElement;}
if(ddepth>6||!visibleReader(el))continue;
if(!emitDl(el))break;continue;}
if(tag==='figure'){if(!emitFigure(el))break;continue;}
if((tag==='img'||tag==='figcaption')&&el.closest('figure'))continue;
if(tag==='math'){
if(el.parentElement&&el.parentElement.closest('math'))continue;
if(el.closest('p,li,blockquote,dt,dd,td,th,figcaption,caption,summary,h1,h2,h3,h4,h5,h6,pre,address,a,button,select,textarea,input'))continue;
if(!mathVisible(el))continue;
if(mathDisplayBlock(el)||mathStandalone(el)||
(el.parentElement&&el.parentElement.tagName.toLowerCase()==='figure')){
if(!emitMath(el))break;}
continue;}
if(tag==='video'||tag==='audio'){
if(el.closest('figure,figcaption,pre,table,tr,td,th,caption,h1,h2,h3,h4,h5,h6,summary,address,dt,a,button,select,textarea,input'))continue;
if(!mediaOk(el)||!mediaStandalone(el))continue;
var mdepth=0;var manc=el.parentElement;
while(manc&&manc!==root){var mtn=manc.tagName.toLowerCase();
if(mtn==='ul'||mtn==='ol')mdepth++;manc=manc.parentElement;}
if(mdepth>6)continue;
if(!emitMedia(el))break;
continue;}
if(tag==='iframe'||tag==='embed'||tag==='object'){
if(el.closest('figure,figcaption,pre,table,tr,td,th,caption,h1,h2,h3,h4,h5,h6,summary,address,dt,button,select,textarea,input'))continue;
var embAside=el.closest('aside');
if(embAside&&(qualifiedAsides.indexOf(embAside)>=0||
(embAside.textContent||'').trim()))continue;
if(!embedOk(el)||!embedStandalone(el))continue;
var edepth=0;var eanc=el.parentElement;
while(eanc&&eanc!==root){var etn=eanc.tagName.toLowerCase();
if(etn==='ul'||etn==='ol')edepth++;eanc=eanc.parentElement;}
if(edepth>6)continue;
if(!emitEmbed(el))break;
continue;}
var anc=el.parentElement;var nested=false;var quoteNested=false;
var quoteDecided=false;var depth=0;
while(anc&&anc!==root){var tn=anc.tagName.toLowerCase();
if(tn==='pre'||tn==='tr'||tn==='figcaption'||tn==='caption'||/^h[1-6]$/.test(tn))nested=true;
if(!quoteDecided&&(tn==='li'||tn==='blockquote')){quoteNested=true;quoteDecided=true;}
if(!quoteDecided&&tn==='details'&&foldIdOf(anc))quoteDecided=true;
if(tn==='ul'||tn==='ol')depth++;anc=anc.parentElement;}
if(tag==='blockquote'){
if(nested||depth>6||!visibleReader(el))continue;
if(!emitQuote(el))break;continue;}
if((nested||quoteNested)&&tag!=='img')continue;
if(tag==='li'&&depth>6)continue;
if(!visibleReader(el))continue;
if(tag==='p'&&pHasBlockMath(el)){
if(!emitParagraphWithMath(el))break;
continue;}
if(tag==='img'){var r=el.getBoundingClientRect();
if(r.width<8&&r.height<8&&!closedDetailsAncestor(el))continue;
if(el.getAttribute('role')==='presentation')continue;
var pic=el.closest('picture');
if(pic){if(seenPictures.indexOf(pic)>=0)continue;seenPictures.push(pic);}
blocks.push({k:'img',t:(el.getAttribute('alt')||'').slice(0,300)});continue;}
var kind=tag==='tr'?'pre':(tag==='figcaption'||tag==='caption')?'p':tag;
var t='';
if(tag==='tr'){var cells=el.querySelectorAll('th,td');var parts=[];
for(var ci=0;ci<cells.length;ci++){
var ct=cells[ci].querySelector('details,math,video,audio,iframe,embed,object')?blockText(cells[ci]):textOf(cells[ci],false);
if(ct)parts.push(ct);}
t=parts.join(' | ');}else if(tag==='pre'&&el.querySelector('math,video,audio,iframe,embed,object')){
var pcl=el.cloneNode(true);replaceMathInClone(pcl);
replaceMediaInClone(pcl,el,true);
replaceEmbedInClone(pcl,el,true);
t=(pcl.textContent||'').trim();}
else{t=tag==='pre'?textOf(el,true):blockText(el);}
if(!t||(t===prev&&foldKey(currentFoldPath)===prevFoldKey))continue;
if(tag==='p'||tag==='li'){var la=el.querySelectorAll('a');var lt=0;
for(var a=0;a<la.length;a++){
if(la[a].closest('math'))continue;
var laDet=la[a].closest('details');
if(laDet&&foldIdOf(laDet)&&el.contains(laDet))continue;
var laSum=la[a].closest('summary');
if(laSum&&el.contains(laSum)&&summaryEmits(laSum))continue;
lt+=textOf(la[a],false).length;}
if(lt>t.length*0.6)continue;}
if(tag==='h1'&&!title)title=t.slice(0,300);
if(t.length>20000){t=t.slice(0,20000);trunc=true;}
if(total+t.length>200000){t=t.slice(0,200000-total);trunc=true;
if(t){blocks.push({k:kind,t:t});}break;}
blocks.push({k:kind,t:t});total+=t.length;prev=t;
prevFoldKey=foldKey(currentFoldPath);
if(kind==='p'||kind==='li'||kind==='blockquote')paras++;
if(kind==='p'||kind==='li'||kind==='blockquote'||/^h[1-6]$/.test(kind)){pushLinks(el);pushFnRefs(el);}}
for(var mni=0;mni<noteEls.length;mni++){
if(emittedNotes.indexOf(noteEls[mni])<0){
if(!emitNote(noteEls[mni],noteFrags[mni]))break;}}
if(!title)title=(document.title||'').slice(0,300);
var reason='none';
if(total<400||paras<2){
var pw=document.querySelectorAll('input[type="password"]');var hasPw=false;
for(var p=0;p<pw.length;p++){if(visible(pw[p])){hasPw=true;break;}}
if(hasPw)reason='login';
else{var fr=document.querySelectorAll('iframe');var area=0;
for(var f=0;f<fr.length;f++){var fr2=fr[f].getBoundingClientRect();
area+=Math.max(0,fr2.width)*Math.max(0,fr2.height);}
var view=Math.max(1,window.innerWidth*window.innerHeight);
if(fr.length&&(area>view*0.4||total<400))reason='iframe';}}
send(title,blocks,reason,media,trunc);
}catch(e){send('',[],'none',false,false);}
})();"#;
    TEMPLATE
        .replace("__ID__", &id.to_string())
        .replace("__TOKEN__", &token.to_string())
}

/// Picture-in-picture video: script tetap di-evaluate ke
/// webview tab aktif hanya saat menu diklik (tanpa shortcut
/// tab baru), nol renderer/proses baru, tanpa unduh ulang,
/// tanpa menyalin src video. Hasil balik lewat IPC hanya
/// enum status pendek ini; host tidak menerima URL/judul
/// dan tidak memakai hasil halaman buat keputusan keamanan.
/// Status PiP hidup di memori saja, tidak pernah ditulis ke
/// disk/sesi/riwayat/log, termasuk tab privat dan Sekali
/// Pakai yang boleh memakai fitur ini selama tabnya hidup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PipStatus {
    /// Video masuk picture-in-picture.
    Masuk,
    /// Keluar dari picture-in-picture (toggle menu atau
    /// jendela PiP ditutup user di halaman).
    Keluar,
    /// Tidak ada video sama sekali di halaman yang bisa
    /// dijangkau script.
    TidakAdaVideo,
    /// Situs melarang: semua video yang bisa dijangkau
    /// memakai disablePictureInPicture. Atributnya tidak
    /// pernah dihapus atau dipaksa.
    Ditolak,
    /// Video hanya mungkin ada di iframe lintas origin
    /// yang tidak bisa diakses dari halaman utama.
    BingkaiLain,
    /// Permintaan PiP ditolak halaman/browser karena
    /// sebab lain (termasuk Permissions-Policy, yang tidak
    /// bisa dibedakan host dari penolakan lain).
    GagalMulai,
    /// PiP tidak tersedia di halaman ini: API tidak ada,
    /// atau video ada tapi tidak terlihat/belum siap.
    TidakTersedia,
}

/// Payload IPC PiP sah hanya enum status pendek; yang lebih
/// besar dari ini ditolak sebelum parse apa pun.
pub const PIP_MAX_PAYLOAD_BYTES: usize = 1024;

/// Parse + validasi payload IPC PiP dari halaman. Ukuran
/// diperiksa sebelum parse, status di luar allowlist
/// ditolak, field lain (URL/judul titipan halaman) diabaikan
/// total. Mengembalikan (id tab, token permintaan, status).
pub fn parse_pip_payload(body: &str) -> Option<(u64, u64, PipStatus)> {
    if body.len() > PIP_MAX_PAYLOAD_BYTES {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    if v.get("cmd").and_then(|c| c.as_str()) != Some("pip") {
        return None;
    }
    let id = v.get("id").and_then(|x| x.as_u64())?;
    let token = v.get("token").and_then(|x| x.as_u64())?;
    if token == 0 {
        return None;
    }
    let status = match v.get("status").and_then(|s| s.as_str())? {
        "pip_masuk" => PipStatus::Masuk,
        "pip_keluar" => PipStatus::Keluar,
        "tidak_ada_video" => PipStatus::TidakAdaVideo,
        "ditolak" => PipStatus::Ditolak,
        "bingkai_lain" => PipStatus::BingkaiLain,
        "gagal_mulai" => PipStatus::GagalMulai,
        "tidak_tersedia" => PipStatus::TidakTersedia,
        _ => return None,
    };
    Some((id, token, status))
}

/// Hasil permintaan PiP hanya diterima kalau token, id tab,
/// dan URL tab itu saat meminta masih sama persis; hasil
/// basi (tab tertutup, navigasi, permintaan sudah diganti)
/// dibuang. Tab tidak harus aktif: user boleh pindah tab
/// selagi permintaan terbang, PiP-nya tetap milik tab asal.
pub fn pip_result_current(
    pending: Option<(u64, u64, &str)>,
    got_id: u64,
    got_token: u64,
    tab_url: Option<&str>,
) -> bool {
    match (pending, tab_url) {
        (Some((token, tab_id, url)), Some(current)) => {
            token != 0 && token == got_token && tab_id == got_id && url == current
        }
        _ => false,
    }
}

/// Label toast jujur buat hasil PiP yang gagal; masuk dan
/// keluar tidak perlu toast karena jendela PiP-nya sendiri
/// yang tampil/hilang. Dua bahasa ikut pola label lain.
pub fn pip_label(status: PipStatus, lang_en: bool) -> Option<&'static str> {
    match (status, lang_en) {
        (PipStatus::TidakAdaVideo, true) => Some("No video on this page"),
        (PipStatus::TidakAdaVideo, false) => Some("Tidak ada video di halaman ini"),
        (PipStatus::Ditolak, true) => {
            Some("Picture-in-picture is not allowed by this site")
        }
        (PipStatus::Ditolak, false) => {
            Some("Picture-in-picture tidak diizinkan situs")
        }
        (PipStatus::BingkaiLain, true) => Some(
            "A video inside another site's frame cannot be opened as picture-in-picture from here.",
        ),
        (PipStatus::BingkaiLain, false) => Some(
            "Video di dalam bingkai situs lain tidak bisa dibuka sebagai picture-in-picture dari sini.",
        ),
        (PipStatus::GagalMulai, true) => {
            Some("Picture-in-picture could not be started for this video.")
        }
        (PipStatus::GagalMulai, false) => {
            Some("Picture-in-picture tidak bisa dimulai untuk video ini.")
        }
        (PipStatus::TidakTersedia, true) => {
            Some("Picture-in-picture is not available on this page")
        }
        (PipStatus::TidakTersedia, false) => {
            Some("Picture-in-picture tidak tersedia di halaman ini")
        }
        (PipStatus::Masuk | PipStatus::Keluar, _) => None,
    }
}

/// Keadaan item menu PiP tab aktif dari data host saja,
/// tanpa evaluate script ke halaman hanya buat membuka
/// menu: "active" bila tab ini pemilik PiP menurut
/// laporan halaman terakhir, "home" beranda native,
/// "sleeping" tab tidur (tidak dibangunkan), "ok" halaman
/// web yang webview-nya hidup, selain itu "invalid".
/// Ada/tidaknya video di halaman tidak diketahui host
/// sebelum klik, jadi label "ok" tidak menjanjikan video;
/// hasil klik dilaporkan toast apa adanya.
pub fn pip_menu_state(
    url: &str,
    has_view: bool,
    pip_active_this_tab: bool,
) -> &'static str {
    if pip_active_this_tab {
        return "active";
    }
    if url == HOME_URL {
        return "home";
    }
    if !has_view {
        return "sleeping";
    }
    let scheme = url.split(':').next().unwrap_or("");
    if matches!(scheme, "http" | "https" | "file") {
        "ok"
    } else {
        "invalid"
    }
}

/// Label item menu PiP sesudah Mode baca: kata kerja +
/// objek jelas, berubah masuk/keluar mengikuti status
/// PiP tab aktif, dan beralasan jujur (nonaktif) di
/// beranda/tab tidur/halaman lain. Tanpa shortcut.
pub fn pip_menu_label(state: &str, lang_en: bool) -> &'static str {
    match (state, lang_en) {
        ("active", true) => "Bring video back to the tab (PiP)",
        ("active", false) => "Kembalikan video ke tab (PiP)",
        ("home", true) => {
            "Show floating video (PiP) (not available on the home page)"
        }
        ("home", false) => {
            "Tampilkan video melayang (PiP) (tidak tersedia di beranda)"
        }
        ("sleeping", true) => {
            "Show floating video (PiP) (sleeping tab \u{2014} open the tab first)"
        }
        ("sleeping", false) => {
            "Tampilkan video melayang (PiP) (tab tidur \u{2014} aktifkan tab dulu)"
        }
        ("ok", true) => "Show floating video (PiP)",
        ("ok", false) => "Tampilkan video melayang (PiP)",
        (_, true) => {
            "Show floating video (PiP) (not available on this page)"
        }
        (_, false) => {
            "Tampilkan video melayang (PiP) (tidak tersedia di halaman ini)"
        }
    }
}

/// Toast saat PiP tab lain digantikan PiP tab ini: hanya
/// satu PiP aktif, video lama kembali ke tabnya dengan
/// status main/jeda dipertahankan halaman.
pub fn pip_replaced_label(lang_en: bool) -> &'static str {
    if lang_en {
        "The previous floating video went back to its tab"
    } else {
        "Video melayang sebelumnya kembali ke tabnya"
    }
}

/// Script picture-in-picture, di-evaluate ke tab aktif hanya
/// saat menu diklik. Sudah PiP di tab ini (dokumen utama
/// atau iframe se-origin) berarti toggle keluar, tidak
/// pernah PiP kedua. Kandidat dipilih berurutan: sedang
/// main dulu, lalu terlihat, lalu terbesar; sesudah itu
/// video main di luar layar, lalu video jeda/selesai
/// terbesar yang terlihat dan siap (readyState cukup,
/// frame terakhir tampil, jadi PiP dari video selesai
/// tetap bisa diputar ulang di jendela yang sama).
/// Video disablePictureInPicture dilewati mutlak:
/// atributnya tidak dihapus dan tidak dipaksa. Iframe
/// se-origin dicari terbatas (kedalaman dan jumlah dibatasi);
/// lintas origin tidak ditembus, video yang hanya ada di
/// sana dilaporkan sebagai bingkai situs lain. Semua
/// video terjangkau yang dilarang situs dilaporkan
/// tidak diizinkan situs; permintaan yang ditolak sebab
/// lain dilaporkan tidak bisa dimulai. Tidak ada unduhan/fetch,
/// src tidak disalin, halaman tidak diubah selain masuk/
/// keluar PiP itu sendiri dan satu listener
/// leavepictureinpicture sekali pakai supaya host tahu
/// kalau jendela PiP ditutup user. Hasil hanya enum status
/// pendek lewat window.ipc.postMessage dengan id tab +
/// token permintaan, tanpa URL/judul.
pub fn pip_script(id: u64, token: u64) -> String {
    const TEMPLATE: &str = r#"(function(){var ID=__ID__,TOKEN=__TOKEN__;
function send(s){try{window.ipc.postMessage(JSON.stringify({src:'tab',id:ID,cmd:'pip',token:TOKEN,status:s}));}catch(e){}}
try{
if(!document.pictureInPictureEnabled||typeof HTMLVideoElement==='undefined'||!HTMLVideoElement.prototype.requestPictureInPicture){send('tidak_tersedia');return;}
var docs=[document];var crossOrigin=false;var queue=[[document,0]];
while(queue.length&&docs.length<21){var item=queue.shift();var doc=item[0];var depth=item[1];if(depth>=3)continue;
var frames;try{frames=doc.querySelectorAll('iframe');}catch(e){continue;}
for(var i=0;i<frames.length&&docs.length<21;i++){var sub=null;try{sub=frames[i].contentDocument;}catch(e){sub=null;}
if(sub&&sub!==doc){docs.push(sub);queue.push([sub,depth+1]);}else if(!sub){crossOrigin=true;}}}
for(var d=0;d<docs.length;d++){var pipEl=null;try{pipEl=docs[d].pictureInPictureElement;}catch(e){}
if(pipEl){var out;try{out=docs[d].exitPictureInPicture();}catch(e){send('tidak_tersedia');return;}
if(out&&out.then){out.then(function(){send('pip_keluar');},function(){send('tidak_tersedia');});}else{send('pip_keluar');}
return;}}
var bestPlaying=null,bestPlayingArea=-1,bestOffscreen=null,bestOffscreenArea=-1,bestPaused=null,bestPausedArea=-1;
var anyVideo=false,anyLayak=false;
for(var d2=0;d2<docs.length;d2++){var doc2=docs[d2];var view=doc2.defaultView;
var videos;try{videos=doc2.querySelectorAll('video');}catch(e){continue;}
for(var j=0;j<videos.length;j++){var v=videos[j];anyVideo=true;
if(v.disablePictureInPicture){continue;}
anyLayak=true;
if(v.readyState<2)continue;
var rect;try{rect=v.getBoundingClientRect();}catch(e){continue;}
if(!rect||rect.width<=0||rect.height<=0)continue;
try{var cs=view.getComputedStyle(v);if(cs.display==='none'||cs.visibility==='hidden')continue;}catch(e){}
var vw=view?view.innerWidth:0,vh=view?view.innerHeight:0;
var visW=Math.min(rect.right,vw)-Math.max(rect.left,0);
var visH=Math.min(rect.bottom,vh)-Math.max(rect.top,0);
var area=visW>0&&visH>0?visW*visH:0;
if(!v.paused&&!v.ended){
if(area>0){if(area>bestPlayingArea){bestPlayingArea=area;bestPlaying=v;}}
else{var full=rect.width*rect.height;if(full>bestOffscreenArea){bestOffscreenArea=full;bestOffscreen=v;}}}
else if(area>0&&area>bestPausedArea){bestPausedArea=area;bestPaused=v;}}}
var target=bestPlaying||bestOffscreen||bestPaused;
if(!target){
if(anyVideo&&!anyLayak&&!crossOrigin){send('ditolak');}
else if(!anyVideo&&crossOrigin){send('bingkai_lain');}
else if(anyVideo){send('tidak_tersedia');}
else{send('tidak_ada_video');}
return;}
try{target.addEventListener('leavepictureinpicture',function(){send('pip_keluar');},{once:true});}catch(e){}
var req;try{req=target.requestPictureInPicture();}catch(e){send('gagal_mulai');return;}
if(req&&req.then){req.then(function(){send('pip_masuk');},function(err){
send('gagal_mulai');});}
else{send('pip_masuk');}
}catch(e){send('tidak_tersedia');}
})();"#;
    TEMPLATE
        .replace("__ID__", &id.to_string())
        .replace("__TOKEN__", &token.to_string())
}

/// Script keluar PiP buat tab pemilik lama saat tab lain
/// meminta PiP: hanya satu PiP aktif, niat terakhir user
/// yang menang. Di-evaluate ke webview tab lama yang
/// sudah hidup (tidak membangunkan tab tidur; pemilik
/// PiP memang tidak pernah ditidurkan), video kembali ke
/// tabnya dengan status main/jeda dipertahankan halaman.
/// Laporan pip_keluar memakai id + token masuk lama
/// supaya host mencocokkannya; kalau PiP baru sudah
/// tercatat duluan, laporan lama ini dibuang host.
pub fn pip_exit_script(id: u64, token: u64) -> String {
    const TEMPLATE: &str = r#"(function(){var ID=__ID__,TOKEN=__TOKEN__;
function send(s){try{window.ipc.postMessage(JSON.stringify({src:'tab',id:ID,cmd:'pip',token:TOKEN,status:s}));}catch(e){}}
try{
var docs=[document];var queue=[[document,0]];
while(queue.length&&docs.length<21){var item=queue.shift();var doc=item[0];var depth=item[1];if(depth>=3)continue;
var frames;try{frames=doc.querySelectorAll('iframe');}catch(e){continue;}
for(var i=0;i<frames.length&&docs.length<21;i++){var sub=null;try{sub=frames[i].contentDocument;}catch(e){sub=null;}
if(sub&&sub!==doc){docs.push(sub);queue.push([sub,depth+1]);}}}
for(var d=0;d<docs.length;d++){var pipEl=null;try{pipEl=docs[d].pictureInPictureElement;}catch(e){}
if(pipEl){var out;try{out=docs[d].exitPictureInPicture();}catch(e){return;}
if(out&&out.then){out.then(function(){send('pip_keluar');},function(){});}else{send('pip_keluar');}
return;}}
}catch(e){}
})();"#;
    TEMPLATE
        .replace("__ID__", &id.to_string())
        .replace("__TOKEN__", &token.to_string())
}

/// Info keamanan situs (menu, tanpa shortcut): status
/// koneksi tab aktif dari data host saja. HTTPS tanpa
/// error sertifikat dari host hanya disebut terenkripsi,
/// bukan tepercaya; detail sertifikat (penerbit, tanggal)
/// tidak dibaca host jadi tidak pernah dikarang.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteSecurity {
    /// HTTPS dan host tidak melaporkan error sertifikat
    /// buat host ini.
    Encrypted,
    /// HTTP ke host publik: tidak terenkripsi.
    InsecureHttp,
    /// HTTP ke localhost/IP privat: tetap tidak
    /// terenkripsi, tidak disebut aman.
    LocalHttp,
    /// Host menangkap error sertifikat buat host ini;
    /// kode kategori COREWEBVIEW2_WEB_ERROR_STATUS.
    InvalidCertificate(i32),
    /// Beranda native/skema non-http(s): tidak ada
    /// koneksi situs yang bisa dilaporkan.
    NotAvailable,
}

/// Host lokal/privat buat label HTTP: localhost (termasuk
/// subdomain .localhost), loopback, dan rentang IP privat
/// RFC1918 + link-local + ULA/loopback IPv6. Hostname
/// publik yang kebetulan mirip IP tidak lolos parse.
pub fn is_local_host(host: &str) -> bool {
    let h = host.trim().trim_start_matches('[').trim_end_matches(']');
    let h = h.to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".localhost") {
        return true;
    }
    if let Ok(ip) = h.parse::<std::net::Ipv4Addr>() {
        return ip.is_loopback()
            || ip.is_private()
            || ip.is_link_local()
            || ip.is_unspecified();
    }
    if let Ok(ip) = h.parse::<std::net::Ipv6Addr>() {
        let seg = ip.segments();
        return ip.is_loopback()
            || ip.is_unspecified()
            || (seg[0] & 0xfe00) == 0xfc00
            || (seg[0] & 0xffc0) == 0xfe80;
    }
    false
}

/// Klasifikasi keamanan dari URL tab aktif dan kode error
/// sertifikat terakhir dari host buat host yang sama
/// (None bila host tidak melaporkan apa-apa). Error
/// sertifikat hanya berlaku di HTTPS; skema lain jujur
/// tidak tersedia.
pub fn classify_site_security(url: &str, cert_error: Option<i32>) -> SiteSecurity {
    let Some(origin) = site_origin(url) else {
        return SiteSecurity::NotAvailable;
    };
    let (scheme, authority) = origin.split_once("://").unwrap_or(("", ""));
    let host = if let Some(rest) = authority.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    match scheme {
        "https" => match cert_error {
            Some(code) => SiteSecurity::InvalidCertificate(code),
            None => SiteSecurity::Encrypted,
        },
        "http" if is_local_host(host) => SiteSecurity::LocalHttp,
        "http" => SiteSecurity::InsecureHttp,
        _ => SiteSecurity::NotAvailable,
    }
}

/// Kategori error sertifikat dari kode
/// COREWEBVIEW2_WEB_ERROR_STATUS host; kode di luar
/// daftar sertifikat tidak diberi kategori karangan.
pub fn cert_error_category(code: i32, en: bool) -> Option<&'static str> {
    Some(match (code, en) {
        (1, false) => "nama host tidak cocok dengan sertifikat",
        (1, true) => "host name does not match the certificate",
        (2, false) => "sertifikat kedaluwarsa",
        (2, true) => "certificate expired",
        (3, false) => "sertifikat klien mengandung kesalahan",
        (3, true) => "client certificate contains errors",
        (4, false) => "sertifikat dicabut",
        (4, true) => "certificate revoked",
        (5, false) => "sertifikat tidak valid",
        (5, true) => "certificate is invalid",
        _ => return None,
    })
}

/// Label status keamanan dua bahasa. HTTPS disebut
/// terenkripsi saja, tidak pernah tepercaya/aman penuh;
/// HTTP lokal tidak disebut aman.
pub fn site_security_label(security: SiteSecurity, en: bool) -> String {
    match (security, en) {
        (SiteSecurity::Encrypted, false) => "Koneksi terenkripsi".into(),
        (SiteSecurity::Encrypted, true) => "Encrypted connection".into(),
        (SiteSecurity::InsecureHttp, false) => {
            "Tidak aman — tidak terenkripsi".into()
        }
        (SiteSecurity::InsecureHttp, true) => {
            "Not secure — not encrypted".into()
        }
        (SiteSecurity::LocalHttp, false) => {
            "HTTP lokal, tidak terenkripsi".into()
        }
        (SiteSecurity::LocalHttp, true) => {
            "Local HTTP, not encrypted".into()
        }
        (SiteSecurity::InvalidCertificate(code), false) => {
            match cert_error_category(code, false) {
                Some(cat) => {
                    format!("Tidak aman — sertifikat tidak valid ({cat})")
                }
                None => "Tidak aman — sertifikat tidak valid".into(),
            }
        }
        (SiteSecurity::InvalidCertificate(code), true) => {
            match cert_error_category(code, true) {
                Some(cat) => {
                    format!("Not secure — invalid certificate ({cat})")
                }
                None => "Not secure — invalid certificate".into(),
            }
        }
        (SiteSecurity::NotAvailable, false) => {
            "Info keamanan tidak tersedia di halaman ini".into()
        }
        (SiteSecurity::NotAvailable, true) => {
            "Security info is not available on this page".into()
        }
    }
}

/// Penjelasan jujur di bawah label keamanan panel Info
/// situs. HTTPS terenkripsi tidak pernah diklaim sebagai
/// jaminan situsnya jujur; HTTP lokal tetap disebut
/// tidak terenkripsi; sertifikat bermasalah melarang
/// data penting secara eksplisit.
pub fn site_security_detail_label(security: SiteSecurity, en: bool) -> &'static str {
    match (security, en) {
        (SiteSecurity::Encrypted, false) => {
            "Data antara kamu dan situs ini terenkripsi. Ini tidak menjamin situsnya jujur."
        }
        (SiteSecurity::Encrypted, true) => {
            "Data between you and this site is encrypted. This does not guarantee the site is honest."
        }
        (SiteSecurity::InsecureHttp, false) => {
            "Data yang kamu kirim ke situs ini bisa dibaca atau diubah pihak lain di jaringan. Jangan masukkan kata sandi atau data penting."
        }
        (SiteSecurity::InsecureHttp, true) => {
            "Data you send to this site can be read or changed by others on the network. Do not enter passwords or important data."
        }
        (SiteSecurity::LocalHttp, false) => {
            "Alamat lokal atau jaringan pribadi, tetap tidak terenkripsi. Ini bukan jaminan koneksinya aman."
        }
        (SiteSecurity::LocalHttp, true) => {
            "A local or private-network address, still not encrypted. This is not a guarantee the connection is safe."
        }
        (SiteSecurity::InvalidCertificate(_), false) => {
            "Koneksi tidak bisa dipastikan aman. Jangan masukkan kata sandi atau data penting."
        }
        (SiteSecurity::InvalidCertificate(_), true) => {
            "The connection cannot be verified as safe. Do not enter passwords or important data."
        }
        (SiteSecurity::NotAvailable, false) => {
            "Halaman ini tidak punya koneksi situs yang bisa dilaporkan."
        }
        (SiteSecurity::NotAvailable, true) => {
            "This page has no site connection to report."
        }
    }
}

/// Keadaan item menu Info situs tab aktif, pola yang
/// sama dengan mode baca/PiP: "ok" hanya halaman
/// http/https yang webview-nya hidup (tab privat dan
/// Sekali Pakai termasuk, izin profilnya tidak ikut
/// ditampilkan). Beranda native "home" tidak pernah
/// membuat WebView2, tab tanpa webview "sleeping"
/// tidak dibangunkan diam-diam, skema lain "invalid".
/// Selain ok item menu nonaktif berlabel alasannya.
pub fn site_info_menu_state(url: &str, has_view: bool) -> &'static str {
    if url == HOME_URL {
        return "home";
    }
    if !has_view {
        return "sleeping";
    }
    if site_origin(url).is_some() {
        "ok"
    } else {
        "invalid"
    }
}

/// Label item menu Info situs: polos bila tab aktif
/// boleh, beralasan jujur (dan nonaktif) di beranda,
/// tab tidur, atau halaman lain. Tanpa shortcut.
pub fn site_info_menu_label(state: &str, en: bool) -> &'static str {
    match (state, en) {
        ("home", false) => "Info situs (tidak tersedia di beranda)",
        ("home", true) => "Site information (not available on the home page)",
        ("sleeping", false) => {
            "Info situs (tab tidur \u{2014} aktifkan tab dulu)"
        }
        ("sleeping", true) => {
            "Site information (sleeping tab \u{2014} open the tab first)"
        }
        ("ok", false) => "Info situs",
        ("ok", true) => "Site information",
        (_, false) => "Info situs (tidak tersedia di halaman ini)",
        (_, true) => "Site information (not available on this page)",
    }
}

/// Judul bagian izin panel Info situs di tab privat/
/// Sekali Pakai: izin tab itu tidak disimpan, jadi
/// tidak ada daftar izin tersimpan yang ditinjau atau
/// dicabut di panel ini. None buat tab normal.
pub fn site_info_session_permissions_title(kind: &str, en: bool) -> Option<&'static str> {
    match (kind, en) {
        ("private" | "sekali-pakai", false) => Some("Izin situs tidak disimpan"),
        ("private" | "sekali-pakai", true) => {
            Some("Site permissions are not saved")
        }
        _ => None,
    }
}

/// Catatan izin panel Info situs di tab privat/Sekali
/// Pakai: panel keamanan boleh dilihat, tapi izin tab
/// ini hanya berlaku sesaat dan tidak disimpan,
/// sehingga tidak ada izin tersimpan yang bisa ditinjau
/// atau dicabut di sini. Catatan ini tidak menampilkan
/// dan tidak menyebut izin tersimpan profil mana pun.
/// None buat tab normal.
pub fn site_info_session_permissions_label(kind: &str, en: bool) -> Option<&'static str> {
    match (kind, en) {
        ("private", false) => Some(
            "Izin di tab privat hanya berlaku untuk sesi ini dan tidak disimpan. Karena itu, tidak ada izin tersimpan yang bisa ditinjau atau dicabut di sini.",
        ),
        ("private", true) => Some(
            "Permissions in a private tab apply only to this session and are not saved. There are no saved permissions to review or revoke here.",
        ),
        ("sekali-pakai", false) => Some(
            "Izin di tab sekali pakai hanya berlaku untuk tab ini dan dibuang saat tab ditutup. Karena itu, tidak ada izin tersimpan yang bisa ditinjau atau dicabut di sini.",
        ),
        ("sekali-pakai", true) => Some(
            "Permissions in a single-use tab apply only to this tab and are discarded when it closes. There are no saved permissions to review or revoke here.",
        ),
        _ => None,
    }
}

/// Baris kosong jujur panel Info situs bila origin
/// aktif belum punya keputusan tersimpan.
pub fn site_info_permissions_empty_label(en: bool) -> &'static str {
    if en {
        "No permissions for this site yet"
    } else {
        "Belum ada izin untuk situs ini"
    }
}

/// Label baris cabut semua izin origin aktif; kliknya
/// langsung mencabut tanpa konfirmasi.
pub fn site_info_revoke_all_label(count: usize, en: bool) -> String {
    if en {
        format!("Revoke all permissions for this site ({count})")
    } else {
        format!("Cabut semua izin situs ini ({count})")
    }
}

/// Keadaan satu baris izin panel Info situs. AskAgain
/// adalah izin yang baru dicabut dari panel yang sama:
/// keputusannya sudah tidak tersimpan dan situs akan
/// bertanya lagi lain kali. Ini beda dari Denied, yang
/// keputusannya tersimpan menolak. Baris AskAgain hanya
/// label status di memori panel, tidak bisa diklik
/// untuk memberi izin (memberi izin tetap lewat
/// pertanyaan situs) dan tidak pernah ditulis ke disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SitePermissionRowState {
    Allowed,
    Denied,
    AskAgain,
}

/// Label pendek baris izin yang baru dicabut.
pub fn site_permission_ask_again_label(en: bool) -> &'static str {
    if en {
        "Ask again"
    } else {
        "Tanya dulu"
    }
}

/// Detail baris izin yang baru dicabut: jujur bahwa
/// situs bertanya lagi lain kali, dan buat kamera/
/// mikrofon sesi yang sedang jalan berhenti sesudah
/// halaman dimuat ulang (panel tidak tahu dan tidak
/// mengklaim ada sesi yang sedang jalan).
pub fn site_info_ask_again_detail(
    kind: SitePermissionKind,
    en: bool,
) -> &'static str {
    match (kind, en) {
        (SitePermissionKind::Camera, false) => {
            "Izin dicabut \u{b7} situs akan bertanya lagi lain kali \u{b7} sesi kamera yang sedang jalan berhenti sesudah halaman dimuat ulang"
        }
        (SitePermissionKind::Camera, true) => {
            "Permission revoked \u{b7} the site will ask again next time \u{b7} a camera session already running stops after the page reloads"
        }
        (SitePermissionKind::Microphone, false) => {
            "Izin dicabut \u{b7} situs akan bertanya lagi lain kali \u{b7} sesi mikrofon yang sedang jalan berhenti sesudah halaman dimuat ulang"
        }
        (SitePermissionKind::Microphone, true) => {
            "Permission revoked \u{b7} the site will ask again next time \u{b7} a microphone session already running stops after the page reloads"
        }
        (_, false) => {
            "Izin dicabut \u{b7} situs akan bertanya lagi lain kali"
        }
        (_, true) => {
            "Permission revoked \u{b7} the site will ask again next time"
        }
    }
}

/// Catatan jujur pencabutan di panel Info situs:
/// berlaku permintaan berikutnya, sesi kamera/
/// mikrofon yang sedang jalan berhenti sesudah
/// halaman dimuat ulang, dan data yang sudah diterima
/// situs tidak terhapus.
pub fn site_info_revoke_note_label(en: bool) -> &'static str {
    if en {
        "Click a row to revoke it right away; it applies from the next request, a camera or microphone session already running stops after the page reloads, and data the site already received is not deleted"
    } else {
        "Klik baris untuk mencabut langsung; berlaku permintaan berikutnya, sesi kamera atau mikrofon yang sedang jalan berhenti sesudah halaman dimuat ulang, dan data yang sudah diterima situs tidak terhapus"
    }
}

/// Catatan yang sama tanpa ajakan klik, buat keadaan
/// semua izin origin ini sudah dicabut dari panel ini
/// dan tidak ada baris tersimpan yang bisa diklik.
pub fn site_info_revoked_note_label(en: bool) -> &'static str {
    if en {
        "Revoking applies from the next request; a camera or microphone session already running stops after the page reloads, and data the site already received is not deleted"
    } else {
        "Pencabutan berlaku permintaan berikutnya; sesi kamera atau mikrofon yang sedang jalan berhenti sesudah halaman dimuat ulang, dan data yang sudah diterima situs tidak terhapus"
    }
}

/// Gabungkan keputusan tersimpan origin aktif dengan
/// jenis yang baru dicabut dari panel yang sama jadi
/// baris panel, urutan jenis tetap SITE_PERMISSION_ORDER
/// (baris tidak berpindah sesudah dicabut). Hanya jenis
/// dikenal yang memang tercatat yang jadi baris:
/// jenis asing tidak mengarang baris, dan keputusan
/// tersimpan yang masih ada menang atas catatan cabut
/// (mis. situs bertanya lagi dan dijawab selalu).
/// `revoked` adalah state memori panel saja; pemanggil
/// membersihkannya saat panel tutup, ganti tab,
/// navigasi, atau ganti profil.
pub fn site_info_permission_rows(
    saved: &[(SitePermissionKind, bool)],
    revoked: &[SitePermissionKind],
) -> Vec<(SitePermissionKind, SitePermissionRowState)> {
    SITE_PERMISSION_ORDER
        .iter()
        .filter_map(|kind| {
            if let Some((_, allowed)) =
                saved.iter().find(|(k, _)| k == kind)
            {
                Some((
                    *kind,
                    if *allowed {
                        SitePermissionRowState::Allowed
                    } else {
                        SitePermissionRowState::Denied
                    },
                ))
            } else if revoked.contains(kind) {
                Some((*kind, SitePermissionRowState::AskAgain))
            } else {
                None
            }
        })
        .collect()
}

/// Satu cookie situs dari CookieManager host, tanpa nilai:
/// struct ini sengaja tidak punya field nilai supaya nilai
/// cookie tidak bisa ikut tampil, tersalin, terlog, atau
/// tertulis ke disk lewat jalur panel ini.
#[derive(Debug, Clone, PartialEq)]
pub struct CookieInfo {
    pub name: String,
    pub domain: String,
    pub path: String,
    /// Detik Unix kedaluwarsa dari host; None buat cookie
    /// sesi atau nilai host yang tidak masuk akal.
    pub expires_unix: Option<i64>,
    pub secure: bool,
    pub http_only: bool,
    /// 0=None, 1=Lax, 2=Strict (COREWEBVIEW2_COOKIE_SAME_SITE_KIND).
    pub same_site: Option<i32>,
    pub session: bool,
}

/// Batas baris cookie yang ditampilkan panel; total
/// jumlahnya tetap disebut apa adanya.
pub const MAX_SITE_COOKIES_SHOWN: usize = 50;
/// Batas panjang nama cookie yang ditampilkan.
pub const MAX_COOKIE_NAME_CHARS: usize = 64;

/// Potong teks tidak tepercaya (URL, nama/domain/path
/// cookie) ke batas karakter, buang karakter kontrol dan
/// override arah teks, ratakan tab/newline. Teks polos
/// saja, tidak pernah dirender sebagai HTML.
pub fn clean_untrusted_text(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if out.chars().count() >= max_chars {
            break;
        }
        if c.is_control()
            || matches!(
                c,
                '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'
            )
        {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out.trim().to_string()
}

/// Tanggal YYYY-MM-DD dari detik Unix (UTC), hitungan
/// kalender murni tanpa dependensi tanggal.
pub fn format_unix_date(unix: i64) -> Option<String> {
    if !(0..=253_402_300_799).contains(&unix) {
        return None;
    }
    let days = unix.div_euclid(86_400);
    // Algoritma civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

/// Satu baris cookie panel: (nama terpotong, rincian
/// domain/path/kedaluwarsa/flag). Nilai cookie tidak
/// pernah masuk sini karena CookieInfo tidak membawanya.
pub fn cookie_row(info: &CookieInfo, en: bool) -> (String, String) {
    let name = clean_untrusted_text(&info.name, MAX_COOKIE_NAME_CHARS);
    let name = if name.is_empty() {
        if en { "(unnamed cookie)".into() } else { "(cookie tanpa nama)".into() }
    } else {
        name
    };
    let mut parts: Vec<String> = Vec::new();
    let domain = clean_untrusted_text(&info.domain, 128);
    if !domain.is_empty() {
        parts.push(domain);
    }
    let path = clean_untrusted_text(&info.path, 128);
    if !path.is_empty() {
        parts.push(path);
    }
    if info.session {
        parts.push(if en { "session".into() } else { "sesi".into() });
    } else if let Some(date) = info.expires_unix.and_then(format_unix_date) {
        parts.push(if en {
            format!("expires {date}")
        } else {
            format!("kedaluwarsa {date}")
        });
    }
    if info.secure {
        parts.push("Secure".into());
    }
    if info.http_only {
        parts.push("HttpOnly".into());
    }
    match info.same_site {
        Some(0) => parts.push("SameSite=None".into()),
        Some(1) => parts.push("SameSite=Lax".into()),
        Some(2) => parts.push("SameSite=Strict".into()),
        _ => {}
    }
    (name, parts.join(" · "))
}

/// Hasil cookie panel masih berlaku hanya bila token, id
/// tab, dan URL persis sama dengan permintaan dan tab
/// aktif sekarang; hasil basi dibuang (pola mode baca/PiP).
pub fn site_cookies_current(
    pending: Option<(u64, u64, &str)>,
    token: u64,
    id: u64,
    active_id: u64,
    active_url: &str,
) -> bool {
    pending == Some((token, id, active_url)) && id == active_id
}

/// Simpan halaman sebagai PDF dari menu (tanpa shortcut):
/// dicetak dari webview tab aktif yang sudah hidup lewat
/// PrintToPdf host, nol renderer/proses baru, tanpa unduh
/// ulang. Satu job pada satu waktu. Berkas hasil adalah
/// satu-satunya jejak: tidak masuk riwayat/sesi/log,
/// termasuk tab privat dan Sekali Pakai yang boleh
/// menyimpan atas perintah eksplisit user (dengan
/// peringatan berkasnya menetap di luar mode privat).

/// Batas panjang batang nama berkas PDF (karakter, bukan
/// byte), cukup buat judul terbaca dan jauh dari batas
/// path Windows.
pub const PDF_MAX_STEM_CHARS: usize = 100;

/// Batas waktu satu job PDF; lewat ini job dianggap
/// gagal, berkas sementara dibersihkan, dan hasil yang
/// datang sesudahnya basi (token tidak cocok).
pub const PDF_TIMEOUT_SECS: u64 = 120;

/// Keadaan menu simpan PDF buat tab aktif: "ok" hanya
/// halaman http/https (atau view-source-nya) yang
/// webview-nya hidup dan tidak ada job PDF lain jalan.
/// Beranda native "home" (tidak pernah membuat WebView2
/// baru), tab tanpa webview "sleeping" (tidak dibangunkan
/// diam-diam), job lain jalan "busy", skema lain
/// "invalid". Selain ok item menu nonaktif berlabel
/// alasannya.
pub fn pdf_save_state(url: &str, has_view: bool, busy: bool) -> &'static str {
    if url == HOME_URL {
        "home"
    } else if !has_view {
        "sleeping"
    } else if busy {
        "busy"
    } else if pdf_url_ok(url) {
        "ok"
    } else {
        "invalid"
    }
}

/// URL yang boleh dicetak ke PDF: http/https, atau
/// view-source yang membungkus http/https. Skema lain
/// (about, data, file, internal) ditolak.
fn pdf_url_ok(url: &str) -> bool {
    let inner = strip_prefix_ci(url, "view-source:").unwrap_or(url);
    let lower = inner.to_ascii_lowercase();
    let rest = match lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    {
        Some(rest) => rest,
        None => return false,
    };
    !rest.split(['/', '?', '#']).next().unwrap_or("").is_empty()
}

/// Host aman buat nama berkas: tanpa userinfo, port,
/// path, query, dan fragment, jadi token di URL tidak
/// pernah bocor ke nama berkas. IPv6 tanpa kurung siku.
pub fn pdf_host(url: &str) -> Option<String> {
    let inner = strip_prefix_ci(url, "view-source:").unwrap_or(url);
    let rest = inner.split("://").nth(1)?;
    let authority = rest.split(['/', '?', '#']).next()?;
    // Userinfo dibuang: ambil sesudah '@' terakhir.
    let hostport = authority.rsplit('@').next()?;
    let host = if let Some(stripped) = hostport.strip_prefix('[') {
        stripped.split(']').next()?
    } else {
        hostport.split(':').next()?
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        None
    } else {
        Some(host)
    }
}

/// Bersihkan batang nama berkas Windows: karakter
/// terlarang <>:"/\|?*, karakter kontrol, dan override
/// arah teks jadi spasi, spasi diratakan, titik/spasi di
/// tepi dibuang, akhiran .pdf yang sudah ada dibuang
/// (ekstensi dipaksa sekali di akhir), nama cadangan
/// Windows (CON, PRN, AUX, NUL, COM1-9, LPT1-9, juga
/// dengan ekstensi lain) diberi garis bawah di akhir komponen pertamanya (CON jadi CON_), dan
/// panjang dibatasi PDF_MAX_STEM_CHARS karakter.
fn pdf_sanitize_stem(raw: &str) -> String {
    let mut cleaned = String::new();
    let mut last_space = true;
    for c in raw.chars() {
        let bad = c.is_control()
            || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            || matches!(
                c,
                '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'
            );
        if bad || c.is_whitespace() {
            if !last_space {
                cleaned.push(' ');
                last_space = true;
            }
        } else {
            cleaned.push(c);
            last_space = false;
        }
    }
    let mut stem = cleaned.trim().trim_matches('.').trim().to_string();
    while stem.len() > 4
        && stem
            .get(stem.len() - 4..)
            .map_or(false, |tail| tail.eq_ignore_ascii_case(".pdf"))
    {
        stem.truncate(stem.len() - 4);
        stem = stem.trim().trim_matches('.').trim().to_string();
    }
    if stem.chars().count() > PDF_MAX_STEM_CHARS {
        // Jangan potong di tengah karakter gabungan:
        // tanda gabung/variasi sesudah batas ikut diambil.
        let mut kept = String::new();
        for c in stem.chars() {
            let combining = matches!(
                c,
                '\u{0300}'..='\u{036f}'
                    | '\u{1ab0}'..='\u{1aff}'
                    | '\u{1dc0}'..='\u{1dff}'
                    | '\u{20d0}'..='\u{20ff}'
                    | '\u{fe00}'..='\u{fe0f}'
                    | '\u{fe20}'..='\u{fe2f}'
            );
            if kept.chars().count() >= PDF_MAX_STEM_CHARS && !combining {
                break;
            }
            kept.push(c);
        }
        stem = kept.trim().trim_matches('.').trim().to_string();
    }
    // Judul cuma emoji/simbol tidak jadi nama: jatuh ke
    // host, lalu "halaman".
    if !stem.chars().any(|c| c.is_alphanumeric()) {
        return String::new();
    }
    let first = stem.split('.').next().unwrap_or("").to_ascii_uppercase();
    if matches!(
        first.as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
            | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    ) {
        // CON -> CON_, CON.txt -> CON_.txt.
        stem = match stem.find('.') {
            Some(dot) => format!("{}_{}", &stem[..dot], &stem[dot..]),
            None => format!("{stem}_"),
        };
    }
    stem
}

/// Nama berkas awal dialog simpan PDF: judul halaman
/// disanitasi, judul kosong atau judul berupa URL penuh
/// (bisa membawa query/token) jatuh ke host aman, host
/// pun kosong jatuh ke "halaman". URL penuh, query, dan
/// userinfo tidak pernah masuk nama. Ekstensi .pdf
/// selalu dipaksa tepat sekali.
pub fn pdf_file_name(title: &str, url: &str) -> String {
    let title = title.trim();
    let mut stem = if title.contains("://") {
        String::new()
    } else {
        pdf_sanitize_stem(title)
    };
    if stem.is_empty() {
        if let Some(host) = pdf_host(url) {
            stem = pdf_sanitize_stem(&host.replace(':', "-"));
        }
    }
    if stem.is_empty() {
        stem = "halaman".to_string();
    }
    format!("{stem}.pdf")
}

/// Paksa ekstensi .pdf pada path pilihan dialog: sudah
/// .pdf (huruf apa pun) tetap, ekstensi lain diganti,
/// tanpa ekstensi ditambah. Folder dan nama tersembunyi
/// berawalan titik tidak dirusak.
pub fn pdf_force_extension(path: &str) -> String {
    force_extension(path, "pdf")
}

/// Paksa satu ekstensi (tanpa titik) pada path pilihan
/// dialog, pola pdf_force_extension buat semua format
/// simpan dari menu.
fn force_extension(path: &str, ext: &str) -> String {
    let name_start = path.rfind(['\\', '/']).map(|i| i + 1).unwrap_or(0);
    let name = &path[name_start..];
    let dotted = format!(".{ext}");
    if name.len() > dotted.len()
        && name
            .get(name.len() - dotted.len()..)
            .map_or(false, |tail| tail.eq_ignore_ascii_case(&dotted))
    {
        return path.to_string();
    }
    match name.rfind('.') {
        Some(dot) if dot > 0 => format!("{}.{ext}", &path[..name_start + dot]),
        _ => format!("{path}.{ext}"),
    }
}

/// Label toast jujur hasil simpan PDF dua bahasa.
/// "saved" hanya sesudah berkas final ada dan ukurannya
/// di atas nol, detailnya nama berkas. "failed" detailnya
/// alasan pendek. "cancelled" batal dialog/peringatan,
/// "tab_gone" tab ditutup atau navigasi sebelum selesai
/// (berkas sementara dibuang, tidak ada klaim sukses),
/// "busy" klik kedua selagi job jalan, "unavailable"
/// beranda/tab tidur/halaman tidak sah.
pub fn pdf_status_label(en: bool, outcome: &str, detail: &str) -> String {
    match (en, outcome) {
        (true, "saved") => format!("PDF saved: {detail}"),
        (false, "saved") => format!("PDF tersimpan: {detail}"),
        (true, "cancelled") => "Saving the PDF was cancelled.".into(),
        (false, "cancelled") => "Penyimpanan PDF dibatalkan.".into(),
        (true, "tab_gone") => {
            "Saving the PDF was cancelled because the tab was closed or navigated away.".into()
        }
        (false, "tab_gone") => {
            "Penyimpanan PDF dibatalkan karena tab ditutup atau berpindah halaman.".into()
        }
        (true, "timeout") => {
            "Could not save the PDF. It took too long and was cancelled.".into()
        }
        (false, "timeout") => {
            "Gagal menyimpan PDF. Terlalu lama, penyimpanan dibatalkan.".into()
        }
        (true, "busy") => "A PDF is still being saved. Wait for it to finish.".into(),
        (false, "busy") => "PDF masih disimpan. Tunggu sampai selesai.".into(),
        (true, "unavailable") => {
            "This page cannot be saved as a PDF. Open an active tab first.".into()
        }
        (false, "unavailable") => {
            "Halaman ini tidak dapat disimpan sebagai PDF. Buka tab aktif terlebih dahulu.".into()
        }
        (true, _) if detail.is_empty() => "Could not save the PDF.".into(),
        (false, _) if detail.is_empty() => "Gagal menyimpan PDF.".into(),
        (true, _) => format!("Could not save the PDF. {detail}"),
        (false, _) => format!("Gagal menyimpan PDF. {detail}"),
    }
}

/// Tangkapan layar halaman aktif sebagai PNG dari menu
/// (tanpa shortcut): hanya bagian halaman yang terlihat
/// di viewport tab aktif, ditangkap dari webview yang
/// sudah hidup lewat CapturePreview host, nol renderer/
/// proses/fetch baru. Bukan halaman penuh dan labelnya
/// bilang begitu apa adanya. Satu tangkapan pada satu
/// waktu. Berkas hasil adalah satu-satunya jejak: tidak
/// masuk riwayat/unduhan/sesi/log/store, termasuk tab
/// privat dan Sekali Pakai yang boleh menyimpan hanya
/// atas perintah eksplisit user lewat dialog simpan
/// (dengan peringatan berkasnya menetap di luar mode
/// privat), dan nama usulannya tidak membawa host buat
/// tab-tab itu.

/// Batas waktu satu tangkapan layar; lewat ini job
/// dianggap gagal, berkas sementara dibersihkan, dan
/// hasil yang datang sesudahnya basi (token tidak
/// cocok). CapturePreview viewport mestinya jauh lebih
/// cepat dari cetak PDF, jadi batasnya lebih pendek.
pub const SCREENSHOT_TIMEOUT_SECS: u64 = 30;

/// Batas ukuran PNG hasil tangkapan yang diterima.
/// Viewport terlihat PNG biasanya beberapa MiB; di atas
/// ini hasilnya ditolak jujur, bukan ditulis setengah,
/// supaya RAM dan disk tidak dibanjiri satu tangkapan.
pub const SCREENSHOT_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Keadaan menu tangkapan layar buat tab aktif, pola
/// pdf_save_state: "ok" hanya halaman http/https (atau
/// view-source-nya) yang webview-nya hidup dan tidak
/// ada tangkapan lain jalan. Beranda native "home"
/// (tidak pernah membuat WebView2 baru), tab tanpa
/// webview "sleeping" (tidak dibangunkan diam-diam),
/// tangkapan lain jalan "busy", skema lain "invalid".
/// Selain ok item menu nonaktif berlabel alasannya.
pub fn screenshot_save_state(url: &str, has_view: bool, busy: bool) -> &'static str {
    if url == HOME_URL {
        "home"
    } else if !has_view {
        "sleeping"
    } else if busy {
        "busy"
    } else if pdf_url_ok(url) {
        "ok"
    } else {
        "invalid"
    }
}

/// Host yang disanitasi buat nama berkas tangkapan
/// layar: dari pdf_host (tanpa userinfo, port, path,
/// query, fragment), hanya huruf/angka/titik/strip/
/// garis bawah yang dipertahankan, karakter lain
/// (termasuk titik dua IPv6) jadi strip, strip dan
/// titik beruntun diratakan, tepi dibersihkan, dan
/// panjang dibatasi. None bila tidak ada host yang
/// bisa dipakai.
pub fn screenshot_host(url: &str) -> Option<String> {
    let host = pdf_host(url)?;
    // Petakan dulu, lalu ratakan deretan pemisah jadi
    // satu: titik menang bila ada di deretan itu, jadi
    // "c!.contoh" tetap "c.contoh", bukan "c-contoh".
    let mut cleaned = String::new();
    let mut sep: Option<char> = None;
    for c in host.chars() {
        if c.is_alphanumeric() || c == '_' {
            if let Some(s) = sep.take() {
                if !cleaned.is_empty() {
                    cleaned.push(s);
                }
            }
            cleaned.push(c);
        } else {
            let mapped = if c == '.' { '.' } else { '-' };
            sep = Some(match (sep, mapped) {
                (Some('.'), _) | (_, '.') => '.',
                _ => '-',
            });
        }
    }
    let mut host = cleaned
        .trim_matches(['.', '-'])
        .chars()
        .take(80)
        .collect::<String>()
        .trim_matches(['.', '-'])
        .to_string();
    if !host.chars().any(|c| c.is_alphanumeric()) {
        return None;
    }
    // Nama cadangan Windows tidak bisa jadi komponen
    // pertama nama berkas; batang tangkapan selalu
    // diawali "hampa-", tapi host tetap dijaga sendiri
    // supaya fungsi ini aman dipakai di mana pun.
    let first = host.split('.').next().unwrap_or("").to_ascii_uppercase();
    if matches!(
        first.as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
            | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    ) {
        host = match host.find('.') {
            Some(dot) => format!("{}-{}", &host[..dot], &host[dot + 1..]),
            None => format!("{host}_"),
        };
        host = host.trim_matches(['.', '-']).to_string();
        if host.is_empty() {
            return None;
        }
    }
    Some(host)
}

/// Nama berkas usulan dialog simpan tangkapan layar
/// dari waktu lokal pemanggil: tab normal
/// hampa-<host>-YYYYMMDD-HHmmss.png dengan host
/// tersanitasi, tab privat/Sekali Pakai
/// hampa-privat-YYYYMMDD-HHmmss.png tanpa host sama
/// sekali. URL penuh, query, dan userinfo tidak pernah
/// masuk nama. Host yang tidak bisa dipakai pada tab
/// normal jatuh ke hampa-halaman-... .
pub fn screenshot_file_name(
    url: &str,
    private: bool,
    year: u32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
) -> String {
    let stamp = format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}");
    if private {
        return format!("hampa-privat-{stamp}.png");
    }
    match screenshot_host(url) {
        Some(host) => format!("hampa-{host}-{stamp}.png"),
        None => format!("hampa-halaman-{stamp}.png"),
    }
}

/// Paksa ekstensi .png pada path pilihan dialog, pola
/// pdf_force_extension.
pub fn screenshot_force_extension(path: &str) -> String {
    force_extension(path, "png")
}

/// Tanda tangan PNG di awal hasil CapturePreview:
/// berkas yang tidak diawali magic PNG ditolak, bukan
/// disimpan dengan ekstensi .png menipu.
pub fn screenshot_png_signature_ok(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

/// Label toast jujur hasil tangkapan layar dua bahasa,
/// pola pdf_status_label. "saved" hanya sesudah berkas
/// final ada dan ukurannya di atas nol, detailnya nama
/// berkas. "failed" detailnya alasan pendek.
/// "cancelled" batal dialog/peringatan, "tab_gone" tab
/// ditutup atau navigasi sebelum selesai (berkas
/// sementara dibuang, tidak ada klaim sukses), "busy"
/// klik kedua selagi tangkapan jalan, "unavailable"
/// beranda/tab tidur/halaman tidak sah.
pub fn screenshot_status_label(en: bool, outcome: &str, detail: &str) -> String {
    match (en, outcome) {
        (true, "saved") => format!("Screenshot saved: {detail}"),
        (false, "saved") => format!("Tangkapan layar tersimpan: {detail}"),
        (true, "cancelled") => "Saving the screenshot was cancelled.".into(),
        (false, "cancelled") => "Penyimpanan tangkapan layar dibatalkan.".into(),
        (true, "tab_gone") => {
            "Saving the screenshot was cancelled because the tab was closed or navigated away."
                .into()
        }
        (false, "tab_gone") => {
            "Penyimpanan tangkapan layar dibatalkan karena tab ditutup atau berpindah halaman."
                .into()
        }
        (true, "timeout") => {
            "Could not save the screenshot. It took too long and was cancelled.".into()
        }
        (false, "timeout") => {
            "Gagal menyimpan tangkapan layar. Terlalu lama, penyimpanan dibatalkan.".into()
        }
        (true, "busy") => "A screenshot is still being saved. Wait for it to finish.".into(),
        (false, "busy") => "Tangkapan layar masih disimpan. Tunggu sampai selesai.".into(),
        (true, "unavailable") => {
            "This page cannot be captured. Open an active tab first.".into()
        }
        (false, "unavailable") => {
            "Halaman ini tidak bisa ditangkap. Buka tab aktif terlebih dahulu.".into()
        }
        (true, _) if detail.is_empty() => "Could not save the screenshot.".into(),
        (false, _) if detail.is_empty() => "Gagal menyimpan tangkapan layar.".into(),
        (true, _) => format!("Could not save the screenshot. {detail}"),
        (false, _) => format!("Gagal menyimpan tangkapan layar. {detail}"),
    }
}


/// Buka halaman tab aktif di tab privat dari menu (tanpa
/// shortcut): hanya tab normal http/https yang webview-nya
/// hidup yang boleh (Hel). Beranda, tab privat, tab sekali
/// pakai, tab tidur, dan URL tidak sah ditolak dengan
/// keadaan jujur buat label menu nonaktif. Tab asal tetap
/// terbuka; yang ikut ke tab privat hanya URL terkonfirmasi
/// ini (Urd): riwayat, saran alamat, zoom per situs, bisu,
/// grup, pin, dan sesi tab asal tidak ikut, dan kunjungan
/// privatnya tidak tercatat seperti tab privat lain.
/// Kredensial di URL (user:pass@host) ditolak supaya kata
/// sandi tidak ikut terbawa ke tab lain.
pub fn open_private_state(kind: &str, url: &str, has_view: bool) -> &'static str {
    match kind {
        "private" => "private",
        "sekali-pakai" => "sekali",
        "normal" if url == HOME_URL => "home",
        "normal" if !has_view => "sleeping",
        "normal" if open_private_url_ok(url) => "ok",
        _ => "invalid",
    }
}

/// URL yang boleh dibuka ulang di tab privat: http/https
/// polos dengan host, tanpa kredensial, tanpa spasi/
/// kontrol/backslash. view-source dan skema lain ditolak:
/// yang dibuka halaman aslinya, bukan pembungkusnya.
pub fn open_private_url_ok(url: &str) -> bool {
    if url.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
        return false;
    }
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    site_origin(url).is_some()
}

/// Posisi sisip tab privat hasil "Buka di tab privat":
/// tepat di kanan tab asal dan langsung aktif (Skadi),
/// tidak masuk grup/pin asal (Vali). Tab asal ter-pin:
/// mendarat sesudah blok pin seperti duplikat, supaya
/// blok pin tetap utuh di kiri. Tab asal bergrup:
/// mendarat sesudah anggota terakhir grupnya, supaya
/// grup tidak terbelah tab bukan anggota; tanpa grup
/// dan tidak ter-pin persis active + 1.
pub fn open_private_insert_index(
    active: usize,
    pinned: &[bool],
    groups: &[Option<String>],
) -> usize {
    let count = pinned.len().min(groups.len());
    if active >= count {
        return count;
    }
    if pinned[active] {
        return duplicate_insert_index(active, count, pinned);
    }
    if let Some(group) = &groups[active] {
        let mut at = active + 1;
        while at < count && groups[at].as_deref() == Some(group.as_str()) {
            at += 1;
        }
        return at;
    }
    (active + 1).min(count)
}

/// Label toast jujur sesudah membuka tab privat (Uzume):
/// privat bukan anonimitas, situs dan jaringan tetap
/// bisa melihat kunjungan ini. "unavailable" buat
/// penolakan balapan (tab berubah sebelum aksi jalan).
pub fn open_private_status_label(en: bool, outcome: &str) -> String {
    match (en, outcome) {
        (true, "opened") => {
            "Opened in a private tab. Private is not anonymity: sites and your network can still see this visit."
                .into()
        }
        (false, "opened") => {
            "Dibuka di tab privat. Privat bukan anonimitas: situs dan jaringanmu tetap bisa melihat kunjungan ini."
                .into()
        }
        (true, _) => "This page cannot be opened in a private tab.".into(),
        (false, _) => "Halaman ini tidak bisa dibuka di tab privat.".into(),
    }
}

/// Batas alamat yang boleh dibuka di tab sekali pakai
/// (Hel): 16.384 byte UTF-8, di atas itu ditolak utuh
/// sebagai terlalu panjang, tidak pernah dipotong.
pub const OPEN_DISPOSABLE_MAX_URL_BYTES: usize = 16_384;

/// Buka halaman tab aktif di tab sekali pakai dari menu
/// (tanpa shortcut): tab normal dan tab privat http/https
/// yang webview-nya hidup boleh (Bragi) — sekali pakai
/// lebih ketat dari privat (folder data sendiri terhapus
/// saat ditutup, tanpa riwayat/sesi/tab tertutup), jadi
/// turun dari privat tidak melemahkan privasi selama yang
/// ikut hanya alamat atas klik eksplisit ini: cookie, sesi
/// login, pin, dan grup tidak ikut, tab sumber tidak
/// berubah. Beranda, tab sekali pakai, tab tidur, dan
/// alamat tidak sah ditolak dengan keadaan jujur buat
/// label menu nonaktif; tab tidur tidak dibangunkan dan
/// penolakan tidak membuat tab/folder/hitung mundur.
/// Alamat sah sama persis dengan tab privat (Hel):
/// http/https berhost sah termasuk localhost, tanpa
/// kredensial; view-source/data/blob/javascript/file dan
/// skema lain ditolak.
pub fn open_disposable_state(kind: &str, url: &str, has_view: bool) -> &'static str {
    match kind {
        "sekali-pakai" => "sekali",
        "normal" | "private" if url == HOME_URL => "home",
        "normal" | "private" if !has_view => "sleeping",
        "normal" | "private" if open_private_url_ok(url) && url.len() > OPEN_DISPOSABLE_MAX_URL_BYTES => {
            "toolong"
        }
        "normal" | "private" if open_private_url_ok(url) => "ok",
        _ => "invalid",
    }
}

/// Label toast jujur sesudah membuka tab sekali pakai
/// (Hoenir): folder datanya terhapus saat tab ditutup dan
/// hitung mundurnya berjalan, tanpa janji anonimitas.
/// "unavailable" buat penolakan balapan (tab berubah
/// sebelum aksi jalan); alamat tidak pernah disebut.
pub fn open_disposable_status_label(en: bool, outcome: &str) -> String {
    match (en, outcome) {
        (true, "opened") => {
            "Opened in a disposable tab. Its data folder is deleted when the tab closes; countdown running."
                .into()
        }
        (false, "opened") => {
            "Dibuka di tab sekali pakai. Folder datanya terhapus saat tab ditutup, hitung mundur berjalan."
                .into()
        }
        (true, _) => "This address can't open in a disposable tab.".into(),
        (false, _) => "Alamat ini tidak bisa dibuka di tab sekali pakai.".into(),
    }
}

/// Batas persetujuan klik pertama bookmark tab privat/
/// sekali pakai (Pangu): lewat 30 detik keadaan yakin
/// batal sendiri, klik berikutnya adalah klik pertama
/// lagi dengan peringatan ulang, bukan penyimpanan.
pub const PRIVATE_BOOKMARK_CONFIRM_SECS: u64 = 30;

/// Persetujuan klik pertama yang sedang menunggu klik
/// kedua, memori saja dan tidak pernah ditulis ke disk.
/// Terikat tab, profil, jenis tab, dan alamat persis
/// saat peringatan tampil (Hermod): ganti tab, alamat
/// berubah (termasuk redirect dan parameter pelacak
/// yang beda, Urd), tab ditutup, atau profil berganti
/// membatalkannya, jadi klik kedua hanya pernah
/// menyimpan alamat yang benar-benar diperingatkan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrivateBookmarkPending {
    pub tab_id: u64,
    pub kind: String,
    pub url: String,
    pub profile: String,
}

impl PrivateBookmarkPending {
    pub fn matches(&self, tab_id: u64, kind: &str, url: &str, profile: &str) -> bool {
        self.tab_id == tab_id
            && self.kind == kind
            && self.url == url
            && self.profile == profile
    }
}

/// Keputusan satu klik bintang/Ctrl+D pada tab aktif.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrivateBookmarkAction {
    /// Klik pertama tab privat/sekali pakai: tampilkan
    /// peringatan saja, tidak menyimpan apa pun dan
    /// bintang belum terisi.
    Warn,
    /// Klik kedua yang sah sesudah peringatan: simpan
    /// lalu toast tersimpan.
    SaveConfirmed,
    /// Tab normal: simpan langsung seperti perilaku lama.
    SaveNormal,
    /// Alamat sudah ter-bookmark: hapus langsung tanpa
    /// peringatan di jenis tab apa pun (Urd), karena
    /// menghapus mengurangi jejak di profil.
    Remove,
}

/// Nilai klik bintang/Ctrl+D (Sif/Hermod/Urd/Skadi):
/// menambah bookmark dari tab privat/sekali pakai wajib
/// dua langkah karena alamatnya keluar dari janji
/// privat/sekali pakai dan menetap di profil; klik
/// pertama hanya peringatan, klik kedua pada tab,
/// profil, jenis, dan alamat persis yang sama dalam
/// PRIVATE_BOOKMARK_CONFIRM_SECS baru menyimpan.
/// Menghapus bookmark yang sudah ada selalu satu klik
/// tanpa peringatan, dan menambah lagi sesudah dihapus
/// di sesi privat yang sama kembali dua langkah karena
/// persetujuan lama sudah habis dipakai. Tab normal
/// persis perilaku lama. Bintang dan Ctrl+D lewat
/// jalur yang sama, tanpa shortcut baru.
pub fn private_bookmark_decision(
    kind: &str,
    already_bookmarked: bool,
    pending: Option<(&PrivateBookmarkPending, u64)>,
    tab_id: u64,
    url: &str,
    profile: &str,
) -> PrivateBookmarkAction {
    if already_bookmarked {
        return PrivateBookmarkAction::Remove;
    }
    if kind != "private" && kind != "sekali-pakai" {
        return PrivateBookmarkAction::SaveNormal;
    }
    match pending {
        Some((armed, elapsed_secs))
            if elapsed_secs < PRIVATE_BOOKMARK_CONFIRM_SECS
                && armed.matches(tab_id, kind, url, profile) =>
        {
            PrivateBookmarkAction::SaveConfirmed
        }
        _ => PrivateBookmarkAction::Warn,
    }
}

/// Teks peringatan klik pertama (Sif): menyebut akibat
/// sebenarnya, alamat tersimpan di profil dan tetap ada
/// sesudah tab ditutup, label jenis tabnya dibedakan
/// (Forseti), tanpa kata menakutkan dan tanpa judul
/// atau alamat tab di dalam teksnya.
pub fn private_bookmark_warning_label(en: bool, kind: &str) -> &'static str {
    match (en, kind) {
        (true, "sekali-pakai") => "One-time tab: this address will be saved as a bookmark in your profile and will remain after the tab is closed. Click the star again to save it.",
        (true, _) => "Private tab: this address will be saved as a bookmark in your profile and will remain after the tab is closed. Click the star again to save it.",
        (false, "sekali-pakai") => "Tab sekali pakai: alamat ini akan tersimpan sebagai bookmark di profil dan tetap ada setelah tab ditutup. Klik bintang sekali lagi untuk menyimpan.",
        (false, _) => "Tab privat: alamat ini akan tersimpan sebagai bookmark di profil dan tetap ada setelah tab ditutup. Klik bintang sekali lagi untuk menyimpan.",
    }
}

/// Toast sesudah klik kedua benar-benar menyimpan (Sif).
pub fn private_bookmark_saved_label(en: bool) -> &'static str {
    if en {
        "Bookmark saved to your profile."
    } else {
        "Bookmark tersimpan di profil."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_url_dan_cari() {
        assert_eq!(normalize_input("example.com"), "https://example.com");
        assert_eq!(normalize_input("localhost:8080/x"), "http://localhost:8080/x");
        assert_eq!(normalize_input("https://a.b/c"), "https://a.b/c");
        assert_eq!(
            normalize_input("rust webview2"),
            "https://duckduckgo.com/?q=rust%20webview2"
        );
        assert_eq!(normalize_input("  "), HOME_URL);
        assert_eq!(normalize_input("hampa:home"), HOME_URL);
        assert_eq!(normalize_input("hampa://home"), HOME_URL);
        assert_eq!(normalize_input("hampa://beranda"), HOME_URL);
        assert_eq!(HOME_URL, "hampa://beranda");
    }

    #[test]
    fn klasifikasi_address_bar_host_atau_cari() {
        let cari = |q: &str| search_url("duckduckgo", q);
        // nama file dan angka bertitik jadi pencarian, bukan host
        for q in ["file.txt", "arsip.tar.gz", "laporan.pdf", "1.5", "1.2.3",
                  "999.1.1.1", "kata", "example.c", "-example.com",
                  "example-.com", "example..com", ".example.com",
                  "example.com:99999", "example.com:abc"] {
            assert_eq!(normalize_input(q), cari(q), "{q}");
        }
        // skema berbahaya/asing tidak diteruskan ke WebView;
        // view-source:http/https pengecualian (lihat tes
        // lihat_sumber_diketik_manual_di_address_bar)
        for q in ["javascript:alert(document.domain)", "data:text/html,halo",
                  "file:///C:/rahasia.txt"] {
            assert_eq!(normalize_input(q), cari(q), "{q}");
        }
        // host beneran tetap dibuka, skema sesuai jenisnya
        assert_eq!(normalize_input("example.com/path?x=1"), "https://example.com/path?x=1");
        assert_eq!(normalize_input("example.com."), "https://example.com.");
        assert_eq!(normalize_input("sub.example.co.id"), "https://sub.example.co.id");
        assert_eq!(normalize_input("example.com:8443/x"), "https://example.com:8443/x");
        assert_eq!(normalize_input("user@example.com"), cari("user@example.com"));
        assert_eq!(normalize_input("user:pass@example.com"), "https://user:pass@example.com");
        assert_eq!(normalize_input("user@localhost:3000"), "http://user@localhost:3000");
        assert_eq!(normalize_input("about:blank"), "about:blank");
        assert_eq!(normalize_input("about:config"), cari("about:config"));
        assert_eq!(normalize_input("12:30"), cari("12:30"));
        assert_eq!(normalize_input("::1"), cari("::1"));
        assert_eq!(normalize_input("localhost"), "http://localhost");
        assert_eq!(normalize_input("myserver:8080/panel"), "http://myserver:8080/panel");
        assert_eq!(normalize_input("127.0.0.1:3000"), "http://127.0.0.1:3000");
        assert_eq!(normalize_input("192.168.1.1"), "http://192.168.1.1");
        assert_eq!(normalize_input("8.8.8.8"), "https://8.8.8.8");
        assert_eq!(normalize_input("[::1]:8080/x"), "http://[::1]:8080/x");
        // tab privat ikut mesin pencari profil yang sama
        assert_eq!(
            normalize_input_with("file.txt", "brave"),
            "https://search.brave.com/search?q=file.txt"
        );
    }

    #[test]
    fn host_idn_unicode_jadi_punycode() {
        let cari = |q: &str| search_url("duckduckgo", q);
        // host IDN mentah dibuka sebagai punycode kanonis
        assert_eq!(normalize_input("münchen.de"), "https://xn--mnchen-3ya.de");
        assert_eq!(normalize_input("MÜNCHEN.DE"), "https://xn--mnchen-3ya.de");
        assert_eq!(normalize_input("bücher.de"), "https://xn--bcher-kva.de");
        assert_eq!(normalize_input("café.fr"), "https://xn--caf-dma.fr");
        assert_eq!(normalize_input("faß.de"), "https://xn--fa-hia.de");
        assert_eq!(normalize_input("日本語.jp"), "https://xn--wgv71a119e.jp");
        assert_eq!(normalize_input("例え.テスト"), "https://xn--r8jz45g.xn--zckzah");
        assert_eq!(normalize_input("пример.рф"), "https://xn--e1afmkfd.xn--p1ai");
        assert_eq!(normalize_input("مثال.com"), "https://xn--mgbh0fb.com");
        assert_eq!(normalize_input("☕.com"), "https://xn--53h.com");
        // titik Unicode dan fullwidth dipetakan, titik akar sah
        assert_eq!(normalize_input("münchen。de"), "https://xn--mnchen-3ya.de");
        assert_eq!(normalize_input("ｍünchen.de"), "https://xn--mnchen-3ya.de");
        assert_eq!(normalize_input("ｅｘａｍｐｌｅ。ｃｏｍ"), "https://example.com");
        assert_eq!(normalize_input("münchen.de."), "https://xn--mnchen-3ya.de.");
        // port, path, query, userinfo persis; host saja berubah
        assert_eq!(
            normalize_input("user:pass@münchen.de:8443/x?y=ü"),
            "https://user:pass@xn--mnchen-3ya.de:8443/x?y=ü"
        );
        assert_eq!(normalize_input("münchen:8080"), "http://xn--mnchen-3ya:8080");
        // URL utuh yang diketik ikut dikanonisasi host-nya
        assert_eq!(
            normalize_input("https://münchen.de/path?x=ü"),
            "https://xn--mnchen-3ya.de/path?x=ü"
        );
        assert_eq!(
            typed_view_source("view-source:https://münchen.de/"),
            Some(ViewSourceInput::Open(
                "view-source:https://xn--mnchen-3ya.de/".into()
            ))
        );
        // sudah xn--: tidak di-encode dobel, huruf besar dikanonisasi
        assert_eq!(
            normalize_input("xn--mnchen-3ya.de"),
            "https://xn--mnchen-3ya.de"
        );
        assert_eq!(
            normalize_input("XN--MNCHEN-3YA.DE"),
            "https://xn--mnchen-3ya.de"
        );
        // kata tunggal dan alamat email tetap pencarian teks asli
        assert_eq!(normalize_input("münchen"), cari("münchen"));
        assert_eq!(normalize_input("user@münchen.de"), cari("user@münchen.de"));
        // label/host tidak sah jadi pencarian, bukan host rusak:
        // xn-- rusak/ascii, label kosong, hubung tepi, spasi,
        // kontrol bidi/tak terlihat, campuran RTL+Latin,
        // diakritik terurai tanpa NFC, persen-encoded
        for q in [
            "xn--.de", "xn--a.de", "xn--abc-.de", "xn--mnchen-3y.de",
            "-münchen.de", "münchen-.de", "münchen..de", ".münchen.de",
            "mün chen.de", "mün\u{202e}chen.de", "mün\u{200b}chen.de",
            "مثالa.com", "cafe\u{0301}.fr", "m%C3%BCnchen.de",
            "https://xn--a.de/", "https://mün\u{202e}chen.de/",
        ] {
            assert_eq!(normalize_input(q), cari(q), "{q}");
        }
        // batas DNS sesudah encode: label 63 sah, 64 pencarian;
        // host total lewat 253 pencarian
        let label63 = format!("{}.münchen.de", "a".repeat(63));
        assert_eq!(
            normalize_input(&label63),
            format!("https://{}.xn--mnchen-3ya.de", "a".repeat(63))
        );
        let label64 = format!("{}.münchen.de", "a".repeat(64));
        assert_eq!(normalize_input(&label64), cari(&label64));
        let host_panjang = format!(
            "{}.{}.{}.{}.münchen.de",
            "a".repeat(63),
            "b".repeat(63),
            "c".repeat(63),
            "d".repeat(63)
        );
        assert_eq!(normalize_input(&host_panjang), cari(&host_panjang));
    }

    #[test]
    fn mesin_pencari_pilihan_dan_encoding() {
        assert_eq!(
            search_url("bing", "fish & chips"),
            "https://www.bing.com/search?q=fish%20%26%20chips"
        );
        assert_eq!(
            search_url("google", "site:example.com \"a&b=c#d\""),
            "https://www.google.com/search?q=site%3Aexample.com%20%22a%26b%3Dc%23d%22"
        );
        assert_eq!(
            search_url("brave", "a+b 100%"),
            "https://search.brave.com/search?q=a%2Bb%20100%25"
        );
        assert_eq!(
            search_url("duckduckgo", "kopi \u{2615}"),
            "https://duckduckgo.com/?q=kopi%20%E2%98%95"
        );
        // nilai rusak/tidak dikenal jatuh ke DuckDuckGo, tidak crash
        assert_eq!(search_url("yahoo", "kopi"), "https://duckduckgo.com/?q=kopi");
        assert_eq!(next_search_engine("duckduckgo"), "bing");
        assert_eq!(next_search_engine("bing"), "google");
        assert_eq!(next_search_engine("google"), "brave");
        assert_eq!(next_search_engine("brave"), "duckduckgo");
        assert_eq!(next_search_engine(""), "duckduckgo");
        // alamat situs tetap alamat di semua mesin
        assert_eq!(normalize_input_with("example.com", "google"), "https://example.com");
        assert_eq!(
            normalize_input_with("kopi susu", "google"),
            "https://www.google.com/search?q=kopi%20susu"
        );
        // pengaturan lama tanpa field / nilai rusak: DuckDuckGo
        let lama: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(lama.sanitized().search_engine, "duckduckgo");
        let rusak = Settings { search_engine: "yahoo".into(), ..Default::default() }.sanitized();
        assert_eq!(rusak.search_engine, "duckduckgo");
    }

    #[test]
    fn display_url_tidak_pernah_data_internal() {
        let data = "data:text/html;charset=utf-8;base64,PCFkb2N0eXBlIGh0bWw+";
        assert_eq!(display_url(data), "hampa://beranda");
        assert_eq!(display_url("hampa://home"), "hampa://beranda");
        assert_eq!(display_url("about:blank"), "hampa://beranda");
        assert_eq!(display_url("data:image/png;base64,AAAA"), "data:\u{2026}");
        assert_eq!(display_url("https://example.com/x"), "https://example.com/x");
        assert_eq!(canonical_url(data), HOME_URL);
        assert_eq!(canonical_url("https://example.com"), "https://example.com");
    }

    #[test]
    fn display_url_kata_sandi_tidak_pernah_tampil() {
        // Nama tampil apa adanya tanpa placeholder, kata
        // sandi hilang seluruhnya (frigg, hodr); alamat
        // tersimpan tidak diubah fungsi tampilan ini.
        for (tersimpan, tampil) in [
            ("https://nama:sandi@contoh.id/", "https://nama@contoh.id/"),
            ("https://nama@contoh.id/", "https://nama@contoh.id/"),
            ("https://nama:@contoh.id/", "https://nama@contoh.id/"),
            ("https://:sandi@contoh.id/", "https://contoh.id/"),
            ("https://@contoh.id/", "https://contoh.id/"),
            // '@' terakhir pemisah userinfo: sandi ber-'@'
            // ikut terbuang utuh (baldur).
            ("https://nama:sa@ndi@contoh.id/x?y=1#z", "https://nama@contoh.id/x?y=1#z"),
            // Persen-encoding nama tidak didekode: %40/%3A
            // tidak menyamar jadi pemisah.
            ("https://na%40ma%3Ax:sandi@contoh.id/", "https://na%40ma%3Ax@contoh.id/"),
            ("https://nama:sandi@[2001:db8::1]:8443/a", "https://nama@[2001:db8::1]:8443/a"),
            ("https://nama@[::1]/", "https://nama@[::1]/"),
            (
                "view-source:https://nama:sandi@contoh.id/",
                "view-source:https://nama@contoh.id/",
            ),
            // Skema ber-authority selain http/https ikut bersih.
            ("ftp://nama:sandi@contoh.id/berkas", "ftp://nama@contoh.id/berkas"),
            ("wss://nama:sandi@contoh.id/socket", "wss://nama@contoh.id/socket"),
            (
                "view-source:ftp://nama:sandi@contoh.id/",
                "view-source:ftp://nama@contoh.id/",
            ),
            // Tanpa authority tidak berubah.
            ("mailto:nama@contoh.id", "mailto:nama@contoh.id"),
            ("file:///C:/dokumen/a.html", "file:///C:/dokumen/a.html"),
            // '@' dan ':' di path/query/fragment bukan userinfo.
            (
                "https://contoh.id/@nama:halaman?u=a:b@c#d:e@f",
                "https://contoh.id/@nama:halaman?u=a:b@c#d:e@f",
            ),
            ("https://contoh.id/", "https://contoh.id/"),
        ] {
            assert_eq!(display_url(tersimpan), tampil, "{tersimpan}");
            assert!(!display_url(tersimpan).contains("sandi"), "{tersimpan}");
        }
        // Host IDN beruserinfo: unicode aman + nama@ tetap,
        // sandi hilang; selalu-punycode tetap xn--.
        assert_eq!(
            display_url("https://nama:sandi@xn--mnchen-3ya.de/"),
            "https://nama@münchen.de/"
        );
        assert_eq!(
            display_url_with("https://nama:sandi@xn--mnchen-3ya.de/", true),
            "https://nama@xn--mnchen-3ya.de/"
        );
        // Enter persis tampilan bersih = muat ulang alamat
        // tersimpan; suntingan apa pun bukan (uzume).
        let tersimpan = "https://nama:sandi@contoh.id/a";
        assert!(unchanged_display_enter("https://nama@contoh.id/a", tersimpan, false));
        assert!(unchanged_display_enter("  https://nama@contoh.id/a  ", tersimpan, false));
        assert!(!unchanged_display_enter("https://nama@contoh.id/b", tersimpan, false));
        assert!(!unchanged_display_enter(tersimpan, tersimpan, false));
        assert!(!unchanged_display_enter(
            "https://contoh.id/",
            "https://contoh.id/",
            false
        ));
        // Salin alamat/judul: sandi tidak ikut, nama tetap;
        // salin bersih/QR/Markdown: seluruh userinfo hilang
        // (khonsu).
        assert_eq!(
            copyable_address(tersimpan),
            Some("https://nama@contoh.id/a".to_string())
        );
        assert_eq!(
            copy_title_address_text("Judul", tersimpan),
            Some("Judul\nhttps://nama@contoh.id/a".to_string())
        );
        assert_eq!(
            clean_address("https://nama:sandi@contoh.id/a?utm_source=x&b=1"),
            Some(("https://contoh.id/a?b=1".to_string(), 1))
        );
        assert_eq!(
            qr_address(tersimpan),
            Some("https://contoh.id/a".to_string())
        );
        assert_eq!(
            markdown_link_text("Judul", tersimpan),
            Some("[Judul](https://contoh.id/a)".to_string())
        );
        // Ekspor tidak membawa kata sandi.
        let ekspor = export_history_html(&[("", tersimpan, 1)]);
        assert!(!ekspor.contains("sandi"), "{ekspor}");
        assert!(ekspor.contains("https://nama@contoh.id/a"), "{ekspor}");
        let ekspor = export_bookmarks_html(&[(String::new(), tersimpan.to_string())], 1);
        assert!(!ekspor.contains("sandi"), "{ekspor}");
        // Mengetik kata sandi tidak menemukan entri lewat
        // saring riwayat/bookmark maupun saran alamat.
        assert_eq!(filter_history(&[("Judul", tersimpan)], "sandi").total, 0);
        assert!(filter_bookmarks(&[("Judul", tersimpan)], "sandi").is_empty());
        assert!(address_suggestions("sandi", &[], &[("Judul", tersimpan, 1)], 5).is_empty());
        // Nama pengguna tetap bisa dicari.
        assert_eq!(filter_history(&[("Judul", tersimpan)], "nama").total, 1);
    }

    #[test]
    fn peringatan_nama_pengguna_mirip_domain() {
        // Pemicu: nama pengguna bertitik mirip domain,
        // host sebenarnya yang dikembalikan (freya,
        // sif). Berlaku http dan https.
        for (url, host) in [
            ("https://bank.example@jahat.example/", "jahat.example"),
            ("http://www.bank.co.id@jahat.example/login", "jahat.example"),
            ("https://bank.example:sandi@jahat.example/", "jahat.example"),
            // Kata sandi ber-'@': '@' terakhir pemisah
            // userinfo (hermod).
            ("https://bank.example:sa@ndi@jahat.example/", "jahat.example"),
            // Persen-encoded di-decode dulu: titik, '@',
            // dan skema tersamar tetap memicu (freya).
            ("https://bank%2Eexample@jahat.example/", "jahat.example"),
            ("https://bank.example%40login@jahat.example/", "jahat.example"),
            (
                "https://https%3A%2F%2Fbank.example@jahat.example/",
                "jahat.example",
            ),
            ("https://bank.example%3A443@jahat.example/", "jahat.example"),
            // Titik unicode dan titik akhir tetap domain.
            ("https://bank\u{3002}example@jahat.example/", "jahat.example"),
            ("https://bank.example.@jahat.example/", "jahat.example"),
            // Nama mirip IP dan host asli IP/IPv6/port.
            ("https://192.168.1.1@jahat.example/", "jahat.example"),
            ("https://bank.example@127.0.0.1:8080/", "127.0.0.1"),
            ("https://bank.example@[2001:db8::1]:8443/", "[2001:db8::1]"),
            (
                "view-source:https://bank.example@jahat.example/",
                "jahat.example",
            ),
        ] {
            assert_eq!(
                deceptive_username_host(url).as_deref(),
                Some(host),
                "{url}"
            );
        }
        // Tidak memicu: nama biasa tanpa titik, bentuk
        // bukan domain, dan '@'/':' di luar userinfo.
        for url in [
            "https://nama@jahat.example/",
            "https://nama:sandi@jahat.example/",
            // Mirip domain hanya di kata sandi: bukan
            // nama pengguna, tidak memicu dan tidak
            // ditampilkan.
            "https://nama:bank.example@jahat.example/",
            "https://jahat.example/@bank.example",
            "https://jahat.example/?u=bank.example@x",
            "https://jahat.example/#bank.example@x",
            "https://jahat.example/",
            "https://@jahat.example/",
            "https://:sandi@jahat.example/",
            // Label kosong, TLD satu huruf, label
            // berawalan/berakhiran tanda hubung.
            "https://bank..example@jahat.example/",
            "https://bank.e@jahat.example/",
            "https://-bank.example@jahat.example/",
            "https://bank-.example@jahat.example/",
            // Skema bukan web dan host kosong.
            "ftp://bank.example@jahat.example/",
            "mailto:bank.example@jahat.example",
            "https://bank.example@/x",
            "hampa://beranda",
            "about:blank",
            "",
        ] {
            assert_eq!(deceptive_username_host(url), None, "{url}");
        }
        // Teks penanda dan rincian menyebut host asli
        // saja: nama pengguna penuh dan kata sandi
        // tidak pernah ikut (sif, forseti).
        let label = deceptive_username_warning_label("jahat.example", true);
        assert_eq!(label, "\u{26a0} Real host: jahat.example");
        let detail = deceptive_username_detail_label("jahat.example", true);
        assert!(detail.contains("jahat.example"), "{detail}");
        assert!(!detail.contains("bank.example"), "{detail}");
        assert!(!detail.contains("sandi"), "{detail}");
        assert!(
            deceptive_username_warning_label("jahat.example", false)
                .contains("jahat.example")
        );
        // Host sangat panjang dipotong elipsis di
        // penanda bilah alamat, bukan diam-diam utuh.
        let panjang = "a".repeat(60);
        let label = deceptive_username_warning_label(&panjang, true);
        assert!(label.ends_with('\u{2026}'), "{label}");
        assert!(label.chars().count() < 60, "{label}");
    }

    #[test]
    fn host_asli_panel_dan_peringkat_nama_pengguna() {
        // host_of membaca host asli: '@' terakhir pemisah
        // userinfo, kata sandi dan port tidak ikut.
        assert_eq!(
            host_of("https://bank.example@jahat.example/").as_deref(),
            Some("jahat.example")
        );
        assert_eq!(
            host_of("https://nama:sandi@jahat.example:8443/x").as_deref(),
            Some("jahat.example")
        );
        assert_eq!(
            host_of("https://bank.example@[2001:db8::1]:8443/").as_deref(),
            Some("[2001:db8::1]")
        );

        // Label panel: host asli paling depan, jadi
        // pemotongan kanan panel sempit mengorbankan
        // nama pengguna/path lebih dulu (frigg, khonsu).
        // Persen-encoded yang terdekode domain-like dan
        // kata sandi ber-'@' ('@' terakhir pemisah)
        // tetap memicu; kata sandi tidak pernah tampil.
        for url in [
            "https://bank.example:sandi@jahat.example/login",
            "https://bank%2Eexample@jahat.example/",
            "https://bank.example%40login@jahat.example/",
            "https://bank.example:sa@ndi@jahat.example/",
        ] {
            let label = panel_address_label(url, false, true);
            assert!(
                label.starts_with("\u{26a0} Real host: jahat.example \u{b7} "),
                "{url}: {label}"
            );
            assert!(!label.contains("sandi"), "{label}");
            // Host asli muncul sebelum nama pengguna.
            assert!(
                label.find("jahat.example").unwrap()
                    < label.find("bank").unwrap(),
                "{label}"
            );
        }
        // Port dan IPv6 utuh di depan.
        assert!(panel_address_label(
            "https://bank.example@jahat.example:8443/",
            false,
            false
        )
        .starts_with("\u{26a0} Host asli: jahat.example:8443 \u{b7} "));
        assert!(panel_address_label(
            "https://bank.example@[2001:db8::1]:8443/",
            false,
            true
        )
        .starts_with("\u{26a0} Real host: [2001:db8::1]:8443 \u{b7} "));
        // Nama pengguna biasa dan tanpa userinfo: label
        // alamat tampil apa adanya, tanpa penanda.
        assert_eq!(
            panel_address_label("https://nama@jahat.example/", false, true),
            "https://nama@jahat.example/"
        );
        assert_eq!(
            panel_address_label("https://bank.example/", false, true),
            "https://bank.example/"
        );

        // Pencarian panel (uzume): kecocokan nama
        // pengguna tetap menemukan entri, termasuk
        // bentuk persen-encoded, tetapi di bawah
        // kecocokan host asli, walau entri menipu
        // tersimpan lebih dulu (bookmark) atau lebih
        // baru (riwayat).
        let bookmarks = [
            ("Masuk", "https://bank.example@jahat.example/"),
            ("Bank", "https://bank.example/"),
            ("Tersamar", "https://bank%2Eexample@jahat.example/"),
        ];
        assert_eq!(filter_bookmarks(&bookmarks, "bank.example"), vec![1, 0, 2]);
        assert!(deceptive_username_only_match(
            "Masuk",
            "https://bank%2Eexample@jahat.example/",
            "bank.example"
        ));
        // Token cocok juga di judul: bukan nama-pengguna-
        // saja, tidak diturunkan (host asli tetap di
        // label barisnya).
        assert!(!deceptive_username_only_match(
            "bank.example resmi",
            "https://bank.example@jahat.example/",
            "bank.example"
        ));
        // Kata sandi tidak menemukan entri.
        assert!(filter_bookmarks(
            &[("Masuk", "https://bank.example:sandi@jahat.example/")],
            "sandi"
        )
        .is_empty());
        let history = [
            ("Bank", "https://bank.example/"),
            ("Masuk", "https://bank.example@jahat.example/"),
        ];
        let hasil = filter_history(&history, "bank.example");
        assert_eq!(hasil.indices, vec![0, 1]);
        assert_eq!(hasil.total, 2);
        // Kueri host asli menemukan entri menipu lewat
        // hostnya, tanpa penurunan.
        assert_eq!(
            filter_history(&history, "jahat.example").indices,
            vec![1]
        );

        // Saran alamat: entri menipu lebih baru tetap di
        // bawah kecocokan host asli; nama pengguna
        // persen-encoded tetap ditemukan lewat bentuk
        // terdekodenya.
        let hist = [
            ("Bank", "https://bank.example/", 100),
            ("Masuk", "https://bank.example@jahat.example/", 200),
            ("Tersamar", "https://bank%2Eexample@lain.example/", 300),
        ];
        let out = address_suggestions("bank.example", &[], &hist, 8);
        let urls: Vec<&str> = out.iter().map(|x| x.url.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                "https://bank.example/",
                "https://bank%2Eexample@lain.example/",
                "https://bank.example@jahat.example/",
            ]
        );
        // Kueri host asli menaikkan entri menipu lewat
        // hostnya sendiri.
        let out = address_suggestions("jahat", &[], &hist, 8);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].url, "https://bank.example@jahat.example/");
    }

    #[test]
    fn alamat_tersimpan_lama_dibersihkan_kata_sandinya() {
        // Hanya kata sandi yang dibuang (hermod): nama
        // pengguna dipertahankan, boolean kedua hanya
        // true bila kata sandi tidak kosong dibuang.
        for (tersimpan, bersih, sandi_dibuang) in [
            ("https://nama:sandi@contoh.id/", "https://nama@contoh.id/", true),
            // Hanya nama pengguna: utuh.
            ("https://nama@contoh.id/", "https://nama@contoh.id/", false),
            // Kata sandi kosong: ':' dibuang, bukan
            // pemberitahuan kata sandi.
            ("https://nama:@contoh.id/", "https://nama@contoh.id/", false),
            // Nama kosong: userinfo hilang seluruhnya.
            ("https://:sandi@contoh.id/", "https://contoh.id/", true),
            ("https://@contoh.id/", "https://contoh.id/", false),
            // Persen-encoded tidak didekode: %40/%3A di
            // kata sandi dibuang utuh, di nama tetap.
            (
                "https://nama:sa%40ndi%3Ax@contoh.id/",
                "https://nama@contoh.id/",
                true,
            ),
            (
                "https://na%40ma%3Ax:sandi@contoh.id/",
                "https://na%40ma%3Ax@contoh.id/",
                true,
            ),
            // '@' terakhir pemisah: sandi ber-'@' utuh.
            (
                "https://nama:sa@ndi@contoh.id/x?y=1#z",
                "https://nama@contoh.id/x?y=1#z",
                true,
            ),
            // IPv6 berkurung adalah host, bukan userinfo.
            (
                "https://nama:sandi@[2001:db8::1]:8443/a?x=1#y",
                "https://nama@[2001:db8::1]:8443/a?x=1#y",
                true,
            ),
            ("https://nama@[::1]/", "https://nama@[::1]/", false),
            // Skema ber-authority bukan http ikut bersih;
            // skema opak tidak diubah.
            ("ftp://nama:sandi@contoh.id/berkas", "ftp://nama@contoh.id/berkas", true),
            ("wss://nama:sandi@contoh.id/socket", "wss://nama@contoh.id/socket", true),
            ("file://nama:sandi@host/berkas", "file://nama@host/berkas", true),
            ("file:///C:/dokumen/a.html", "file:///C:/dokumen/a.html", false),
            ("data:text/plain,nama:sandi@contoh.id", "data:text/plain,nama:sandi@contoh.id", false),
            ("mailto:nama@contoh.id", "mailto:nama@contoh.id", false),
            ("about:blank", "about:blank", false),
            // Relatif skema dan view-source: ikut bersih.
            ("//nama:sandi@contoh.id/x", "//nama@contoh.id/x", true),
            (
                "view-source:https://nama:sandi@contoh.id/",
                "view-source:https://nama@contoh.id/",
                true,
            ),
            // ':'/'@' di path/query/fragment bukan
            // userinfo dan tidak disentuh.
            (
                "https://contoh.id/@nama:halaman?u=a:b@c#d:e@f",
                "https://contoh.id/@nama:halaman?u=a:b@c#d:e@f",
                false,
            ),
            (
                "https://nama@contoh.id/?next=x:y@z",
                "https://nama@contoh.id/?next=x:y@z",
                false,
            ),
            ("https://contoh.id/", "https://contoh.id/", false),
            ("", "", false),
        ] {
            let (hasil, dibuang) = clean_stored_url_password(tersimpan);
            assert_eq!(hasil, bersih, "{tersimpan}");
            assert_eq!(dibuang, sandi_dibuang, "{tersimpan}");
            // Idempoten: muat kedua tidak berubah dan
            // tidak mengklaim kata sandi lagi.
            let (lagi, dibuang_lagi) = clean_stored_url_password(&hasil);
            assert_eq!(lagi, bersih, "{tersimpan}");
            assert!(!dibuang_lagi, "{tersimpan}");
        }
        // Alamat rusak berpola kredensial: entri
        // dipertahankan pemanggil, alamatnya penanda
        // teredaksi, kata sandi tidak ditulis kembali.
        for rusak in [
            "nama:sandi@contoh.id",
            "https:nama:sandi@contoh.id",
            "https:/nama:sandi@contoh.id",
            "://nama:sandi@contoh.id",
            "ht tps://nama:sandi@contoh.id",
            "https:\\\\nama:sandi@contoh.id",
            "nama:sandi@[::1]/x",
        ] {
            let (hasil, dibuang) = clean_stored_url_password(rusak);
            assert_eq!(hasil, REDACTED_STORED_ADDRESS, "{rusak}");
            assert!(dibuang, "{rusak}");
            assert!(!hasil.contains("sandi"), "{rusak}");
        }
        // Rusak tetapi kata sandi kosong: tetap
        // teredaksi, tanpa klaim kata sandi dibuang.
        let (hasil, dibuang) = clean_stored_url_password("nama:@contoh.id");
        assert_eq!(hasil, REDACTED_STORED_ADDRESS);
        assert!(!dibuang);
        // Authority masih bisa diparse walau hostnya
        // rusak/kosong: kata sandi dibuang, sisanya
        // dipertahankan apa adanya.
        assert_eq!(
            clean_stored_url_password("https://nama:sandi@/x").0,
            "https://nama@/x"
        );
        assert_eq!(
            clean_stored_url_password("https://nama:sandi@[::1/x").0,
            "https://nama@[::1/x"
        );
    }

    #[test]
    fn daftar_bacaan_userinfo_dibuang_seluruhnya() {
        // Beda dari riwayat/bookmark/sesi: daftar
        // bacaan tidak menyimpan nama pengguna juga.
        for (tersimpan, bersih, sandi_dibuang) in [
            ("https://nama:sandi@contoh.id/a", "https://contoh.id/a", true),
            ("https://nama@contoh.id/a", "https://contoh.id/a", false),
            ("https://nama:@contoh.id/a", "https://contoh.id/a", false),
            ("https://:sandi@contoh.id/a", "https://contoh.id/a", true),
            ("https://@contoh.id/a", "https://contoh.id/a", false),
            (
                "https://nama:sandi@lain@contoh.id/a",
                "https://contoh.id/a",
                true,
            ),
            (
                "https://nama%40x:sandi%3Ay@contoh.id/a",
                "https://contoh.id/a",
                true,
            ),
            ("https://contoh.id/@nama", "https://contoh.id/@nama", false),
            (
                "view-source:https://nama:sandi@contoh.id/",
                "view-source:https://contoh.id/",
                true,
            ),
        ] {
            let (hasil, dibuang) = strip_url_userinfo(tersimpan);
            assert_eq!(hasil, bersih, "{tersimpan}");
            assert_eq!(dibuang, sandi_dibuang, "{tersimpan}");
            let (lagi, dibuang_lagi) = strip_url_userinfo(&hasil);
            assert_eq!(lagi, bersih, "{tersimpan}");
            assert!(!dibuang_lagi, "{tersimpan}");
        }
    }

    #[test]
    fn teks_rusak_pola_kredensial_dibersihkan_di_tempat() {
        // Karantina sesi: nama pengguna dipertahankan,
        // struktur dan teks lain utuh, '@' path dan
        // kata sandi query/fragment tidak disentuh.
        let rusak = "{\"tabs\":[{\"title\":\"Tab @ rumah\",\"url\":\"https://nama:sandi@contoh.id/a?x=a:b@c#d:e@f\"},{\"url\":\"//nama:sandi2@lain.id/b\"},{\"url\":\"https://nama@tetap.id/\"},{\"url\":\"mailto:nama@contoh.id\"}]}";
        let (bersih, dibuang) = clean_credential_text(rusak, true);
        assert!(dibuang);
        assert_eq!(
            bersih,
            "{\"tabs\":[{\"title\":\"Tab @ rumah\",\"url\":\"https://nama@contoh.id/a?x=a:b@c#d:e@f\"},{\"url\":\"//nama@lain.id/b\"},{\"url\":\"https://nama@tetap.id/\"},{\"url\":\"mailto:nama@contoh.id\"}]}"
        );
        let (lagi, dibuang_lagi) = clean_credential_text(&bersih, true);
        assert_eq!(lagi, bersih);
        assert!(!dibuang_lagi);
        // Daftar bacaan rusak: seluruh userinfo pergi,
        // termasuk nama pengguna saja; IPv6 utuh.
        let (bersih, dibuang) = clean_credential_text(
            "x https://nama:sandi@[::1]:8443/a y https://nama@contoh.id/ z",
            false,
        );
        assert!(dibuang);
        assert_eq!(bersih, "x https://[::1]:8443/a y https://contoh.id/ z");
        // Tanpa pola: teks sama persis, tanpa klaim.
        let (sama, dibuang) = clean_credential_text("{rusak", true);
        assert_eq!(sama, "{rusak");
        assert!(!dibuang);
    }

    #[test]
    fn display_idn_unicode_hanya_bila_aman_homograf() {
        // IDN aman tampil unicode; yang disimpan/dibuka
        // tetap kanonis xn-- (display hanya lapisan baca).
        for (kanonis, tampil) in [
            ("https://xn--bcher-kva.de/", "https://bücher.de/"),
            ("https://xn--mnchen-3ya.de/", "https://münchen.de/"),
            ("https://xn--caf-dma.fr/", "https://café.fr/"),
            ("https://xn--fa-hia.de/", "https://faß.de/"),
            (
                "https://xn--80adxhks.xn--p1ai/",
                "https://москва.рф/",
            ),
            (
                "https://xn--e1afmkfd.xn--p1ai/",
                "https://пример.рф/",
            ),
            ("https://xn--jxafb0a0a.gr/", "https://αθήνα.gr/"),
            ("https://xn--hxakic4aa.gr/", "https://ελλάδα.gr/"),
            ("https://xn--wgv71a119e.jp/", "https://日本語.jp/"),
            (
                "https://xn--r8jz45g.xn--zckzah/",
                "https://例え.テスト/",
            ),
            // Campuran Jepang sah dan brand Latin+CJK.
            (
                "https://xn--u8j2ct84octq.jp/",
                "https://漢字かな.jp/",
            ),
            (
                "https://xn--abc-dm9di64i.jp/",
                "https://東京abc.jp/",
            ),
            (
                "https://xn--abc-lt8lk11n.kr/",
                "https://한국abc.kr/",
            ),
            // RTL murni tanpa angka, Armenia/Georgia asli,
            // Indic/Thai dengan tanda khas aksaranya.
            ("https://xn--mgbh0fb.com/", "https://مثال.com/"),
            ("https://xn--4dbcd.il/", "https://אבג.il/"),
            (
                "https://xn--y9aaa1d0ai1cq.am/",
                "https://հայաստան.am/",
            ),
            (
                "https://xn--lodamdjuvtg5b.ge/",
                "https://საქართველო.ge/",
            ),
            (
                "https://xn--j2bd4cyah0f.in/",
                "https://हिन्दी.in/",
            ),
            ("https://xn--o3cw4h.th/", "https://ไทย.th/"),
            // Angka/tanda hubung netral di label aman,
            // huruf besar hasil decode ditampilkan kecil,
            // titik akar dan port/path/query/fragment utuh.
            (
                "https://xn--mnchen2-n2a.de:8443/x?y=ü#z",
                "https://münchen2.de:8443/x?y=ü#z",
            ),
            (
                "https://xn--2-7sbf5ajmv.xn--p1ai./",
                "https://москва2.рф./",
            ),
            ("https://xn--c0adxhks.ru/", "https://москва.ru/"),
            (
                "view-source:https://xn--mnchen-3ya.de/",
                "view-source:https://münchen.de/",
            ),
            (
                // Nama pengguna tampil, kata sandi tidak pernah.
                "https://user:pass@xn--mnchen-3ya.de/",
                "https://user@münchen.de/",
            ),
        ] {
            assert_eq!(display_url(kanonis), tampil, "{kanonis}");
        }
        // Ragu tetap xn-- persis bentuk kanonisnya:
        // campuran Latin+Kiril/Yunani, label satu aksara
        // yang semua hurufnya mirip Latin, emoji/ZWJ,
        // tanda gabung umum, aksara tak dikenal tabel
        // (Cherokee mirip Latin), RTL berangka, label
        // xn-- rusak/ASCII, dan fullwidth.
        for kanonis in [
            "https://xn--pypal-4ve.com/", // p + а Kiril + ypal
            "https://xn--gogle-rce.com/", // g + ο Yunani + ogle
            "https://xn--80ak9a.ru/",     // асе, semua mirip Latin
            "https://xn--e1arg.ru/",      // оре, semua mirip Latin
            "https://xn--mxa2ao.gr/",     // ατο, semua mirip Latin
            "https://xn--ubbj.am/",       // օր, semua mirip Latin
            "https://xn--53h.com/",       // emoji kopi
            "https://xn--1ug1855pcha.com/", // emoji ZWJ
            "https://xn--cafe-yvc.fr/",   // diakritik terurai
            "https://xn--g9d0ioc.com/",   // Cherokee
            "https://xn--2-ymcl5hc.com/", // RTL berangka
            "https://xn--2-zhcde.il/",    // Ibrani berangka
            "https://xn--a.de/",          // xn-- rusak
            "https://xn--abc-.de/",       // decode ASCII polos
            "https://xn--ph7ccd.com/",    // fullwidth
            "https://xn--ll-0ea.cat/",    // titik tengah
        ] {
            assert_eq!(display_url(kanonis), kanonis, "{kanonis}");
        }
        // Per label: label aman unicode, label berbahaya
        // di host yang sama tetap xn--.
        assert_eq!(
            display_url("https://xn--mnchen-3ya.xn--pypal-4ve.com/"),
            "https://münchen.xn--pypal-4ve.com/"
        );
        // Sakelar selalu-punycode: tidak ada unicode,
        // termasuk host unicode mentah data lama.
        assert_eq!(
            display_url_with("https://xn--mnchen-3ya.de/", true),
            "https://xn--mnchen-3ya.de/"
        );
        assert_eq!(
            display_url_with("https://münchen.de/", true),
            "https://xn--mnchen-3ya.de/"
        );
        // Host unicode mentah data lama: aman tampil
        // unicode kecil, ragu tampil kanonis xn--.
        assert_eq!(
            display_url("https://MÜNCHEN.DE/"),
            "https://münchen.DE/"
        );
        assert_eq!(
            display_url("https://p\u{0430}ypal.com/"),
            "https://xn--pypal-4ve.com/"
        );
        // Salin alamat tetap kanonis, bukan tampilan.
        assert_eq!(
            copyable_address("https://xn--mnchen-3ya.de/"),
            Some("https://xn--mnchen-3ya.de/".to_string())
        );
        assert_eq!(
            canonicalize_stored_url("https://münchen.de/x?y=ü"),
            "https://xn--mnchen-3ya.de/x?y=ü"
        );
        assert_eq!(
            canonicalize_stored_url("https://xn--a.de/"),
            "https://xn--a.de/"
        );
        // Label tab cadangan host ikut penjaga yang sama;
        // judul halaman asli tidak disentuh.
        assert_eq!(
            tab_display_title(
                "xn--mnchen-3ya.de",
                "https://xn--mnchen-3ya.de/",
                false
            ),
            "münchen.de"
        );
        assert_eq!(
            tab_display_title(
                "xn--pypal-4ve.com",
                "https://xn--pypal-4ve.com/",
                false
            ),
            "xn--pypal-4ve.com"
        );
        assert_eq!(
            tab_display_title("Judul Asli", "https://xn--mnchen-3ya.de/", false),
            "Judul Asli"
        );
        // Settings lama tanpa sakelar berarti mati;
        // sakelar menyala terbaca apa adanya.
        assert!(!parse_settings(r#"{"dark":true}"#).always_punycode);
        assert!(parse_settings(r#"{"always_punycode":true}"#).always_punycode);
        // Judul cadangan riwayat host+path ikut tampilan.
        assert_eq!(
            history_display_title("", "https://xn--mnchen-3ya.de/artikel"),
            "münchen.de/artikel"
        );
        assert_eq!(
            history_display_title_with(
                "",
                "https://xn--mnchen-3ya.de/artikel",
                true
            ),
            "xn--mnchen-3ya.de/artikel"
        );
    }

    #[test]
    fn cari_idn_cocok_bentuk_unicode_dan_punycode() {
        let bookmarks = [("Kota", "https://xn--mnchen-3ya.de/")];
        assert_eq!(filter_bookmarks(&bookmarks, "münchen"), vec![0]);
        assert_eq!(filter_bookmarks(&bookmarks, "xn--mnchen"), vec![0]);
        assert_eq!(filter_bookmarks(&bookmarks, "munchen"), vec![0]);
        let history = [("Kota", "https://xn--mnchen-3ya.de/")];
        assert_eq!(filter_history(&history, "münchen").indices, vec![0]);
        assert_eq!(
            filter_history(&history, "xn--mnchen-3ya").indices,
            vec![0]
        );
        // Saran alamat cocok kedua bentuk, URL hasil tetap
        // kanonis xn-- buat dibuka.
        let saran = address_suggestions("münch", &bookmarks, &[], 8);
        assert_eq!(saran.len(), 1);
        assert_eq!(saran[0].url, "https://xn--mnchen-3ya.de/");
        let saran = address_suggestions("xn--mnch", &bookmarks, &[], 8);
        assert_eq!(saran.len(), 1);
        // Cari tab: entri tampil unicode, ketikan xn-- dan
        // unicode sama-sama menemukan.
        let tabs = [("Kota", "https://münchen.de/")];
        assert_eq!(filter_open_tabs(&tabs, "xn--mnchen", 50).indices, vec![0]);
        assert_eq!(filter_open_tabs(&tabs, "münchen", 50).indices, vec![0]);
    }

    #[test]
    fn descendant_hanya_pohon_sendiri() {
        // 10=root hampa, 11/12 turunan WebView2, 99 WebView2 aplikasi lain,
        // 13 anak 99, 20<->21 siklus tidak nyambung root.
        let procs = [(10, 1), (11, 10), (12, 11), (99, 1), (13, 99), (20, 21), (21, 20)];
        let mut got = descendant_pids(&procs, 10);
        got.sort_unstable();
        assert_eq!(got, vec![10, 11, 12]);
    }

    #[test]
    fn adblock_subresource() {
        assert!(should_block_subresource("https://ads.doubleclick.net/x.js", false));
        assert!(should_block_subresource("https://www.google-analytics.com/collect", false));
        assert!(!should_block_subresource("https://ads.doubleclick.net/", true));
        assert!(!should_block_subresource("https://example.com/app.js", false));
        let f = adblock_filters();
        assert!(f.contains(&"https://*.doubleclick.net/*".to_string()));
        assert_eq!(f.len(), BLOCKED_DOMAINS.len() * 4);
    }

    #[test]
    fn profil_dan_terjemahan() {
        assert_eq!(profile_slug("Kerja"), "kerja");
        let s = Settings { profile: "ngawur".into(), ..Default::default() }.sanitized();
        assert_eq!(s.profile, "Utama");
        assert!(translate_url("https://example.com/a?b=1", "id").unwrap().contains("tl=id"));
        assert!(translate_url("hampa://beranda", "id").is_none());
        assert!(Settings::default().browser_args().contains("--disable-extensions"));
        let s2 = Settings { extensions: true, ..Default::default() };
        assert!(!s2.browser_args().contains("--disable-extensions"));
    }

    #[test]
    fn blocklist_domain() {
        assert!(is_blocked_url("https://ads.doubleclick.net/x"));
        assert!(is_blocked_url("https://www.google-analytics.com/a"));
        assert!(!is_blocked_url("https://example.com/doubleclick.net"));
        assert!(!is_blocked_url("https://notdoubleclick.net.evil.com/"));
    }

    #[test]
    fn sekali_pakai_expiry() {
        assert!(!sekali_pakai_expired(1000, 1000 + 299, 5));
        assert!(sekali_pakai_expired(1000, 1000 + 300, 5));
        assert_eq!(sekali_pakai_remaining_secs(1000, 1100, 5), 200);
        // clamp 60 menit
        assert!(!sekali_pakai_expired(0, 3599, 999));
        assert!(sekali_pakai_expired(0, 3600, 999));
    }

    #[test]
    fn sleep_policy() {
        assert!(!should_sleep(true, 9999, 10, 9999, 100));
        assert!(should_sleep(false, 600, 10, 100, 1536));
        assert!(!should_sleep(false, 60, 10, 100, 1536));
        assert!(should_sleep(false, 0, 10, 2000, 1536));
    }

    #[test]
    fn settings_sanitized_dan_dns() {
        let s = Settings {
            sekali_pakai_minutes: 1,
            dns: "ngawur".into(),
            lang: "xx".into(),
            ..Default::default()
        }
        .sanitized();
        assert_eq!(s.sekali_pakai_minutes, 5);
        assert_eq!(s.dns, "system");
        assert_eq!(s.lang, "id");
        let s2 = Settings {
            dns: "cloudflare".into(),
            ..Default::default()
        };
        assert!(s2.browser_args().contains("cloudflare-dns.com"));
        assert!(s2.browser_args().contains("msSmartScreenProtection"));
        assert!(s2.browser_args().contains("SpareRendererForSitePerProcess"));
        assert!(!Settings::default().browser_args().is_empty());
        assert_eq!(Settings::default().accent(), ACCENT_DARK);
    }

    #[test]
    fn kata_sandi_autofill_hanya_tab_normal_ikut_sakelar() {
        // tab normal mengikuti sakelar profil dua arah
        assert!(password_autofill_enabled(true, "normal"));
        assert!(!password_autofill_enabled(false, "normal"));
        // privat dan Sekali Pakai selalu mati, sakelar ON pun
        assert!(!password_autofill_enabled(true, "private"));
        assert!(!password_autofill_enabled(true, "sekali-pakai"));
        assert!(!password_autofill_enabled(false, "private"));
        assert!(!password_autofill_enabled(false, "sekali-pakai"));
        // jenis asing/kosong tidak pernah ikut menyala
        assert!(!password_autofill_enabled(true, "asing"));
        assert!(!password_autofill_enabled(true, ""));
        // bawaan menyala; settings lama tanpa field = menyala,
        // nilai eksplisit false tetap dihormati sesudah sanitized
        assert!(Settings::default().password_autofill);
        let lama: Settings = serde_json::from_str("{}").unwrap();
        assert!(lama.password_autofill);
        assert!(lama.sanitized().password_autofill);
        let mati: Settings =
            serde_json::from_str(r#"{"password_autofill":false}"#).unwrap();
        assert!(!mati.sanitized().password_autofill);
    }

    #[test]
    fn duplikat_tab_di_kanan_asal() {
        assert_eq!(duplicate_insert_index(0, 1, &[false]), 1);
        assert_eq!(duplicate_insert_index(1, 4, &[false; 4]), 2);
        assert_eq!(duplicate_insert_index(3, 4, &[false; 4]), 4);
        assert_eq!(duplicate_insert_index(9, 4, &[false; 4]), 4);
    }

    #[test]
    fn duplikat_tab_terpin_mendarat_sesudah_grup_pin() {
        // grup pin [0,1], tab biasa di 2: duplikat tab pin mana
        // pun (tidak ikut ter-pin) masuk di indeks 2, bukan di
        // tengah grup pin.
        let pinned = [true, true, false];
        assert_eq!(duplicate_insert_index(0, 3, &pinned), 2);
        assert_eq!(duplicate_insert_index(1, 3, &pinned), 2);
        // duplikat tab biasa tetap tepat di kanan asalnya
        assert_eq!(duplicate_insert_index(2, 3, &pinned), 3);
        // semua ter-pin: duplikat masuk di ujung
        assert_eq!(duplicate_insert_index(0, 2, &[true, true]), 2);
    }

    #[test]
    fn jendela_baru_daftar_izin_saja() {
        let open = |u: &str| match new_window_target(u) {
            NewWindowTarget::Open(url) => url,
            other => panic!("{u:?} -> {other:?}"),
        };
        assert_eq!(open("https://contoh.id/a?b=1"), "https://contoh.id/a?b=1");
        assert_eq!(open("http://contoh.id/"), "http://contoh.id/");
        // skema huruf besar dinormalkan, sisanya persis
        assert_eq!(open("HTTPS://Contoh.ID/A"), "https://Contoh.ID/A");
        assert_eq!(open("about:blank"), "about:blank");
        assert_eq!(open("ABOUT:BLANK#x"), "about:blank#x");
        // window.open() tanpa alamat = about:blank
        assert_eq!(open(""), "about:blank");
        assert_eq!(open("  "), "about:blank");
        // di luar daftar izin: ditolak, tidak jadi pencarian
        // (beda dari address bar) dan tidak membuka tab
        for u in [
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            " javascript:alert(1)",
            "data:text/html,<h1>x</h1>",
            "data:image/png;base64,AAAA",
            "file:///C:/rahasia.txt",
            "blob:https://contoh.id/123",
            "vbscript:msgbox",
            "view-source:https://contoh.id/",
            "hampa://beranda",
            "about:config",
            "about:blanket",
            "mailto:a@contoh.id",
            "tel:+628123",
            "chrome://settings",
            "contoh.id/tanpa-skema",
            "https://",
            "https://contoh.id/ ada spasi",
        ] {
            assert_eq!(new_window_target(u), NewWindowTarget::Blocked, "{u}");
        }
        // label penolakan tidak memuat URL
        assert!(!new_window_blocked_label(false).contains("://"));
        assert!(!new_window_blocked_label(true).contains("://"));
    }

    #[test]
    fn jendela_baru_posisi_dan_grup() {
        let g = |s: Option<&str>| s.map(str::to_string);
        let url = "https://contoh.id/";
        // sesudah tab sumber, bukan di ujung strip
        assert_eq!(
            new_window_insert(Some(0), "normal", url, &[false; 3], &[None, None, None]),
            (1, None)
        );
        assert_eq!(
            new_window_insert(Some(2), "private", url, &[false; 3], &[None, None, None]),
            (3, None)
        );
        // sumber bergrup: anak normal masuk grup sama tepat
        // sesudah sumbernya
        let groups = [None, g(Some("Grup 1")), g(Some("Grup 1")), None];
        assert_eq!(
            new_window_insert(Some(1), "normal", url, &[false; 4], &groups),
            (2, g(Some("Grup 1")))
        );
        // anak privat/sekali pakai tidak pernah bergrup,
        // walau jangkarnya bergrup
        assert_eq!(
            new_window_insert(Some(1), "private", url, &[false; 4], &groups),
            (2, None)
        );
        assert_eq!(
            new_window_insert(Some(1), "sekali-pakai", url, &[false; 4], &groups),
            (2, None)
        );
        // sumber tersemat: pin tidak diwarisi, mendarat
        // sesudah zona pin tanpa grup
        assert_eq!(
            new_window_insert(
                Some(0),
                "normal",
                url,
                &[true, true, false],
                &[None, None, None]
            ),
            (2, None)
        );
        // sumber sudah ditutup: ujung strip, tanpa grup;
        // jenisnya urusan pemanggil (jenis tertangkap)
        assert_eq!(
            new_window_insert(None, "private", url, &[false; 2], &[None, None]),
            (2, None)
        );
        assert_eq!(
            new_window_insert(Some(9), "normal", url, &[false; 2], &[None, None]),
            (2, None)
        );
        // beberapa bukaan berurutan dari sumber yang sama:
        // jangkar anak terakhir menjaga urutan klik
        let mut strip = vec!["sumber", "lain"];
        let mut anchor = Some(0);
        for anak in ["anak1", "anak2", "anak3"] {
            let pinned = vec![false; strip.len()];
            let groups = vec![None; strip.len()];
            let (at, _) = new_window_insert(anchor, "normal", url, &pinned, &groups);
            strip.insert(at, anak);
            anchor = Some(at);
        }
        assert_eq!(strip, ["sumber", "anak1", "anak2", "anak3", "lain"]);
    }

    #[test]
    fn tempel_dan_jalan_klasifikasi() {
        let open = |t: &str| match paste_go_target(t, "duckduckgo") {
            PasteGo::Open { url, truncated } => (url, truncated),
            other => panic!("{t:?} -> {other:?}"),
        };
        // kosong / cuma spasi dan baris kosong: diam
        assert_eq!(paste_go_target("", "duckduckgo"), PasteGo::Empty);
        assert_eq!(paste_go_target("  \n\t\n ", "duckduckgo"), PasteGo::Empty);
        // multi-baris: baris pertama berisi, sisanya dibuang
        assert_eq!(
            open("\n\n  example.com/path  \nbaris kedua diabaikan"),
            ("https://example.com/path".into(), false)
        );
        assert_eq!(
            open("kopi susu\nhttps://example.com"),
            (search_url("duckduckgo", "kopi susu"), false)
        );
        // host intranet dan .zip tetap host seperti address bar
        assert_eq!(open("myserver:8080/panel").0, "http://myserver:8080/panel");
        assert_eq!(open("arsip.zip").0, "https://arsip.zip");
        // email jadi pencarian, bukan mailto
        assert_eq!(
            open("user@example.com").0,
            search_url("duckduckgo", "user@example.com")
        );
        // mesin profil dipakai buat pencarian
        assert_eq!(
            paste_go_target("kopi susu", "google"),
            PasteGo::Open {
                url: search_url("google", "kopi susu"),
                truncated: false
            }
        );
    }

    #[test]
    fn tempel_dan_jalan_skema_berbahaya_ditolak() {
        for t in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "  DATA:text/html,halo",
            "file:///C:/rahasia.txt",
            "File:C:\\rahasia.txt",
            "vbscript:msgbox",
            "VBScript:msgbox",
            "blob:https://example.com/abc",
            "view-source:https://example.com",
            "VIEW-SOURCE:https://example.com",
        ] {
            assert_eq!(
                paste_go_target(t, "duckduckgo"),
                PasteGo::UnsupportedScheme,
                "{t}"
            );
        }
        // skema lain di luar daftar tetap perilaku address bar:
        // jadi pencarian, bukan dibuka
        assert_eq!(
            paste_go_target("ftp://example.com/f", "duckduckgo"),
            PasteGo::Open {
                url: search_url("duckduckgo", "ftp://example.com/f"),
                truncated: false
            }
        );
    }

    #[test]
    fn tempel_dan_jalan_potong_baris_panjang() {
        // URL panjang dipotong ke 2048 karakter
        let url_panjang = format!("https://example.com/{}", "a".repeat(3000));
        match paste_go_target(&url_panjang, "duckduckgo") {
            PasteGo::Open { url, truncated } => {
                assert!(truncated);
                assert_eq!(url.chars().count(), 2048);
                assert!(url.starts_with("https://example.com/"));
            }
            other => panic!("{other:?}"),
        }
        // teks bebas panjang dipotong ke 500 karakter sebelum
        // jadi pencarian
        let teks_panjang = "kopi ".repeat(600); // 3000 karakter
        match paste_go_target(&teks_panjang, "duckduckgo") {
            PasteGo::Open { url, truncated } => {
                assert!(truncated);
                let cut: String = teks_panjang.trim().chars().take(500).collect();
                // potongan bisa berakhir spasi; normalize trim lagi
                assert_eq!(url, search_url("duckduckgo", cut.trim()));
            }
            other => panic!("{other:?}"),
        }
        // pencarian di bawah 2048 tidak dipotong walau lewat 500
        let teks_sedang = "kopi ".repeat(200); // 1000 karakter
        match paste_go_target(&teks_sedang, "duckduckgo") {
            PasteGo::Open { url, truncated } => {
                assert!(!truncated);
                assert_eq!(url, search_url("duckduckgo", teks_sedang.trim()));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn tempel_dan_jalan_posisi_sisip() {
        let g = |s: &str| Some(s.to_string());
        // biasa: tepat sesudah aktif, tanpa grup
        assert_eq!(
            paste_go_insert(1, &[false; 4], &[None, None, None, None], &[]),
            (2, None)
        );
        // aktif ter-pin: sesudah grup pin, tidak ikut pin/grup
        assert_eq!(
            paste_go_insert(0, &[true, true, false], &[None, None, None], &[]),
            (2, None)
        );
        // aktif di grup terbuka: masuk grup sama di kanannya
        assert_eq!(
            paste_go_insert(
                1,
                &[false; 4],
                &[None, g("Grup 1"), g("Grup 1"), None],
                &[]
            ),
            (2, g("Grup 1"))
        );
        // aktif di grup terlipat: di luar grup, sesudah anggota
        // terakhir grup itu
        assert_eq!(
            paste_go_insert(
                1,
                &[false; 4],
                &[None, g("Grup 1"), g("Grup 1"), None],
                &["Grup 1".to_string()]
            ),
            (3, None)
        );
    }

    #[test]
    fn lihat_sumber_hanya_http_https_committed() {
        // http/https lolos persis, query/fragment utuh
        assert_eq!(
            view_source_target("https://contoh.id/a?b=1#c"),
            Some("view-source:https://contoh.id/a?b=1#c".into())
        );
        assert_eq!(
            view_source_target("http://localhost:8080/x"),
            Some("view-source:http://localhost:8080/x".into())
        );
        // huruf besar skema boleh, isi tidak diubah
        assert_eq!(
            view_source_target("HTTPS://Contoh.ID/Path"),
            Some("view-source:HTTPS://Contoh.ID/Path".into())
        );
        // spasi pinggir dibuang
        assert_eq!(
            view_source_target("  https://contoh.id/  "),
            Some("view-source:https://contoh.id/".into())
        );
        // URL sangat panjang tidak dipotong diam-diam
        let panjang = format!("https://contoh.id/{}", "a".repeat(5000));
        assert_eq!(
            view_source_target(&panjang),
            Some(format!("view-source:{panjang}"))
        );
        // selain http/https committed ditolak semua
        for url in [
            HOME_URL,
            "hampa://pengaturan",
            "about:blank",
            "about:config",
            "data:text/html,halo",
            "javascript:alert(1)",
            "file:///C:/dokumen/a.html",
            "blob:https://contoh.id/abc",
            "vbscript:msgbox",
            // sudah view-source: tidak bersarang
            "view-source:https://contoh.id/",
            "VIEW-SOURCE:https://contoh.id/",
            "",
            "https://",
            "http://",
            "https://exa mple.id/",
            "contoh.id/belum-enter",
        ] {
            assert_eq!(view_source_target(url), None, "{url}");
        }
    }

    #[test]
    fn lihat_sumber_diketik_manual_di_address_bar() {
        // view-source:http/https diteruskan sebagai alamat
        assert_eq!(
            typed_view_source("view-source:https://contoh.id/a"),
            Some(ViewSourceInput::Open(
                "view-source:https://contoh.id/a".into()
            ))
        );
        assert_eq!(
            typed_view_source("  view-source:http://localhost:8080/x  "),
            Some(ViewSourceInput::Open(
                "view-source:http://localhost:8080/x".into()
            ))
        );
        // huruf besar boleh, awalan dinormalkan, isi persis
        assert_eq!(
            typed_view_source("VIEW-SOURCE:HTTPS://Contoh.ID/"),
            Some(ViewSourceInput::Open(
                "view-source:HTTPS://Contoh.ID/".into()
            ))
        );
        // view-source: skema lain ditolak, bukan pencarian
        for input in [
            "view-source:file:///C:/rahasia.txt",
            "view-source:javascript:alert(1)",
            "view-source:data:text/html,halo",
            "view-source:about:blank",
            "view-source:blob:https://contoh.id/abc",
            "view-source:view-source:https://contoh.id/",
            "view-source:",
            "view-source:https://",
            "view-source: https://contoh.id/",
        ] {
            assert_eq!(
                typed_view_source(input),
                Some(ViewSourceInput::Rejected),
                "{input}"
            );
            // klasifikasi address bar tidak mengubahnya jadi pencarian
            assert_eq!(normalize_input(input), HOME_URL, "{input}");
        }
        assert_eq!(
            normalize_input("view-source:https://contoh.id/a"),
            "view-source:https://contoh.id/a"
        );
        // bukan input view-source: bukan urusan fungsi ini
        assert_eq!(typed_view_source("https://contoh.id/"), None);
        assert_eq!(typed_view_source("kopi susu"), None);
        // gerbang navigasi WebView sama persis
        assert!(is_view_source_url("view-source:https://contoh.id/"));
        assert!(is_view_source_url("view-source:http://contoh.id/"));
        assert!(!is_view_source_url("view-source:file:///C:/x"));
        assert!(!is_view_source_url("https://contoh.id/"));
    }

    #[test]
    fn pin_masuk_ujung_grup_kiri() {
        // pindah tab seperti di main: keluarkan, sisipkan di tujuan
        let pindah = |nama: &[&'static str], asal: usize, tujuan: usize| -> Vec<&'static str> {
            let mut v: Vec<&str> = nama.to_vec();
            let tab = v.remove(asal);
            v.insert(tujuan, tab);
            v
        };
        // satu pin di kiri, pin tab terakhir: masuk ujung grup pin
        let pinned = [true, false, false, false];
        assert_eq!(pin_insert_index(&pinned, 3), 1);
        assert_eq!(
            pindah(&["pin", "a", "b", "c"], 3, pin_insert_index(&pinned, 3)),
            ["pin", "c", "a", "b"]
        );
        // belum ada pin: tab yang di-pin jadi paling kiri
        let pinned = [false, false, false];
        assert_eq!(pin_insert_index(&pinned, 1), 0);
        assert_eq!(
            pindah(&["a", "b", "c"], 1, pin_insert_index(&pinned, 1)),
            ["b", "a", "c"]
        );
        // pin tab biasa pertama sesudah grup pin: urutan tidak berubah
        let pinned = [true, true, false, false];
        assert_eq!(pin_insert_index(&pinned, 2), 2);
        // sudah ter-pin: tidak berpindah
        assert_eq!(pin_insert_index(&pinned, 0), 0);
        assert_eq!(pin_insert_index(&pinned, 1), 1);
    }

    #[test]
    fn lepas_pin_mendarat_sesudah_grup_pin() {
        let pindah = |nama: &[&'static str], asal: usize, tujuan: usize| -> Vec<&'static str> {
            let mut v: Vec<&str> = nama.to_vec();
            let tab = v.remove(asal);
            v.insert(tujuan, tab);
            v
        };
        // lepas pin pertama dari dua: mendarat sesudah pin tersisa
        let pinned = [true, true, false];
        assert_eq!(unpin_insert_index(&pinned, 0), 1);
        assert_eq!(
            pindah(&["p1", "p2", "a"], 0, unpin_insert_index(&pinned, 0)),
            ["p2", "p1", "a"]
        );
        // lepas pin terakhir grup: posisi tidak berubah
        assert_eq!(unpin_insert_index(&pinned, 1), 1);
        // satu-satunya pin: tetap paling kiri, sekarang tab biasa
        assert_eq!(unpin_insert_index(&[true, false], 0), 0);
        // tidak ter-pin: tidak berpindah
        assert_eq!(unpin_insert_index(&pinned, 2), 2);
    }

    #[test]
    fn hanya_tab_normal_bukan_beranda_yang_bisa_pin() {
        assert!(can_pin_tab("normal", "https://example.com"));
        assert!(!can_pin_tab("normal", HOME_URL));
        assert!(!can_pin_tab("private", "https://example.com"));
        assert!(!can_pin_tab("sekali-pakai", "https://example.com"));
    }

    #[test]
    fn reopen_hanya_normal_dan_posisi_asal() {
        assert!(can_reopen_tab("normal", "https://a.com"));
        assert!(!can_reopen_tab("private", "https://a.com"));
        assert!(!can_reopen_tab("sekali-pakai", "https://a.com"));
        assert!(!can_reopen_tab("normal", HOME_URL));
        let pinned = [true, true, false, false];
        assert_eq!(reopen_insert_index(3, 4, &pinned), 3);
        assert_eq!(reopen_insert_index(0, 4, &pinned), 2);
        assert_eq!(reopen_insert_index(9, 4, &pinned), 4);
        assert_eq!(reopen_insert_index(0, 0, &[]), 0);
        assert_eq!(MAX_CLOSED_TABS, 25);
    }

    #[test]
    fn tutup_massal_sejenis_tanpa_pin_urutan_menurun() {
        // pin, normal, privat, normal (jangkar), normal, sekali-pakai
        let kinds = ["normal", "normal", "private", "normal", "normal", "sekali-pakai"];
        let pinned = [true, false, false, false, false, false];
        // tutup lain: hanya normal bukan pin, kanan ke kiri;
        // privat dan sekali-pakai tidak menyeberang konteks
        assert_eq!(close_tab_targets(&kinds, &pinned, 3, false), vec![4, 1]);
        // tutup kanan dari jangkar: hanya normal di kanan
        assert_eq!(close_tab_targets(&kinds, &pinned, 3, true), vec![4]);
        // jangkar privat: hanya privat lain yang jadi target
        let kinds2 = ["normal", "private", "private", "normal"];
        let pinned2 = [false; 4];
        assert_eq!(close_tab_targets(&kinds2, &pinned2, 1, false), vec![2]);
        assert_eq!(close_tab_targets(&kinds2, &pinned2, 2, true), Vec::<usize>::new());
        // jangkar di luar daftar dan daftar kosong: tidak ada target
        assert_eq!(close_tab_targets(&kinds, &pinned, 9, false), Vec::<usize>::new());
        assert_eq!(close_tab_targets(&[], &[], 0, false), Vec::<usize>::new());
        // pin di kanan jangkar tetap tidak ikut tutup kanan
        let pinned3 = [false, false, true];
        assert_eq!(
            close_tab_targets(&["normal", "normal", "normal"], &pinned3, 0, true),
            vec![1]
        );
    }

    #[test]
    fn partisi_pin_stabil_dan_aktif_tetap_sama() {
        // sesi campur: pin dulu, urutan relatif tiap grup utuh
        let pinned = [false, true, false, true, false];
        let order = pinned_partition_order(&pinned);
        assert_eq!(order, [1, 3, 0, 2, 4]);
        // tab aktif lama (indeks 3) ketemu lagi di posisi barunya
        assert_eq!(order.iter().position(|i| *i == 3), Some(1));
        assert_eq!(order.iter().position(|i| *i == 0), Some(2));
        // sudah rapi / kosong / semua pin: urutan apa adanya
        assert_eq!(pinned_partition_order(&[true, true, false]), [0, 1, 2]);
        assert_eq!(pinned_partition_order(&[]), Vec::<usize>::new());
        assert_eq!(pinned_partition_order(&[true, true]), [0, 1]);
    }

    #[test]
    fn ram_ratio_bar() {
        assert!((ram_ratio(768, 1536) - 0.5).abs() < 0.001);
        assert_eq!(ram_ratio(99999, 1536), 1.0);
        assert_eq!(ram_ratio(100, 0), 0.0);
    }

    #[test]
    fn impor_bookmark_chrome_firefox() {
        let html = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
        <DL><p><DT><H3>Folder</H3><DL><p>
        <DT><A HREF="https://example.com/" ADD_DATE="1700000000">Contoh &amp; Kawan</A>
        <DT><A href='https://rust-lang.org'>Rust</A>
        <DT><A HREF="javascript:alert(1)">Jahat</A>
        <DT><A HREF="data:text/html,halo">Data</A>
        <DT><A HREF="file:///etc/passwd">File</A>
        <DT><A HREF="https://example.com">Duplikat slash</A>
        <DT><A HREF=https://tanpa-kutip.example>Tanpa Kutip</A>
        <DT><A HREF="https://kosong.example"></A>
        </DL></DL>"#;
        let got = parse_bookmark_import(html);
        assert_eq!(got.len(), 4);
        assert_eq!(got[0], ("Contoh & Kawan".into(), "https://example.com/".into()));
        assert_eq!(got[1].0, "Rust");
        assert_eq!(got[2].0, "Tanpa Kutip");
        assert_eq!(got[3].0, "kosong.example");
    }

    #[test]
    fn impor_bookmark_dibatasi() {
        let mut html = String::new();
        for i in 0..1005 {
            html.push_str(&format!(r#"<A HREF="https://example.com/{i}">t{i}</A>"#));
        }
        assert_eq!(parse_bookmark_import(&html).len(), MAX_BOOKMARK_IMPORT);
        assert!(parse_bookmark_import("bukan html").is_empty());
    }

    #[test]
    fn ekspor_bookmark_round_trip() {
        let store = vec![
            ("Tom & Jerry".to_string(), "https://example.com/?a=1&b=2".to_string()),
            ("".to_string(), "https://rust-lang.org".to_string()),
            ("Ketiga <bukan tag> \"kutip\"".to_string(), "https://example.com/ketiga".to_string()),
            ("Baris\nbaru \u{1f600}".to_string(), "https://example.com/emoji".to_string()),
        ];
        let html = export_bookmarks_html(&store, 1_700_000_000);
        assert!(html.starts_with("<!DOCTYPE NETSCAPE-Bookmark-file-1>"));
        let back = parse_bookmark_import(&html);
        assert_eq!(back.len(), store.len());
        assert_eq!(back[0], store[0]);
        // judul kosong diekspor sebagai url, impor balik judulnya url
        assert_eq!(back[1].0, "https://rust-lang.org");
        assert_eq!(back[1].1, store[1].1);
        assert_eq!(back[2], store[2]);
        // newline diratakan, emoji utuh
        assert_eq!(back[3].0, "Baris baru \u{1f600}");
    }

    #[test]
    fn ekspor_bookmark_kosong_tetap_valid() {
        let html = export_bookmarks_html(&[], 1);
        assert!(html.contains("<DL><p>"));
        assert!(parse_bookmark_import(&html).is_empty());
    }

    #[test]
    fn ekspor_riwayat_escape_judul_kosong_dan_urutan() {
        // Urutan masukan lama ke baru dipertahankan,
        // alamat sama di waktu berbeda tetap dua baris
        // dengan ADD_DATE masing-masing (masukan Urd),
        // judul kosong jadi url-nya, entitas di judul
        // dan alamat di-escape.
        let entries = [
            ("Tom & Jerry <bukan tag>", "https://example.com/?a=1&b=2", 1_700_000_000),
            ("", "https://rust-lang.org", 1_700_000_100),
            ("Tom & Jerry <bukan tag>", "https://example.com/?a=1&b=2", 1_700_000_200),
            ("Kutip \"ganda\" 'tunggal'", "https://example.com/\"x\"", 1_700_000_300),
        ];
        let html = export_history_html(&entries);
        assert!(html.starts_with("<!DOCTYPE NETSCAPE-Bookmark-file-1>"));
        assert!(html.contains("<TITLE>History</TITLE>"));
        assert!(html.contains(
            "<DT><A HREF=\"https://example.com/?a=1&amp;b=2\" ADD_DATE=\"1700000000\">Tom &amp; Jerry &lt;bukan tag&gt;</A>"
        ));
        assert!(html.contains(
            "<DT><A HREF=\"https://rust-lang.org\" ADD_DATE=\"1700000100\">https://rust-lang.org</A>"
        ));
        assert!(html.contains("ADD_DATE=\"1700000200\""));
        assert!(html.contains(
            "HREF=\"https://example.com/&quot;x&quot;\" ADD_DATE=\"1700000300\">Kutip &quot;ganda&quot; &#39;tunggal&#39;</A>"
        ));
        // Urutan baris persis urutan masukan.
        let pos: Vec<usize> = ["1700000000", "1700000100", "1700000200", "1700000300"]
            .iter()
            .map(|d| html.find(d).unwrap())
            .collect();
        assert!(pos.windows(2).all(|w| w[0] < w[1]));
        // Bisa diimpor balik sebagai bookmark: duplikat
        // alamat memang digabung jalur impor bookmark,
        // itu urusan impor, bukan ekspor.
        let back = parse_bookmark_import(&html);
        assert_eq!(back.len(), 3);
        assert_eq!(back[0].1, "https://example.com/?a=1&b=2");
    }

    #[test]
    fn ekspor_riwayat_kosong_dan_karakter_kontrol() {
        let html = export_history_html(&[]);
        assert!(html.contains("<DL><p>"));
        assert!(html.contains("</DL><p>"));
        assert!(!html.contains("<DT>"));
        assert!(parse_bookmark_import(&html).is_empty());
        // Kontrol, newline, dan bidi override di judul
        // maupun alamat diratakan jadi spasi: satu entri
        // tetap satu baris dan tidak ada byte kontrol
        // yang lolos ke berkas.
        let entries = [(
            "Baris\nbaru\t\u{7}bel\u{202e}terbalik",
            "https://example.com/a\u{1}b",
            42,
        )];
        let html = export_history_html(&entries);
        assert!(html.contains(">Baris baru  bel terbalik</A>"));
        assert!(html.contains("HREF=\"https://example.com/a b\""));
        assert!(!html.chars().any(|c| c.is_control() && c != '\n'));
        assert_eq!(html.matches("<DT>").count(), 1);
    }

    #[test]
    fn nama_berkas_ekspor_riwayat_waktu_lokal() {
        assert_eq!(
            history_export_filename(2026, 12, 28, 15, 1, 35),
            "hampa-riwayat-20261228-150135.html"
        );
        // Bidang satu digit tetap dua digit.
        assert_eq!(
            history_export_filename(2027, 1, 5, 3, 4, 9),
            "hampa-riwayat-20270105-030409.html"
        );
    }

    #[test]
    fn edit_bookmark_sukses_judul_dan_alamat() {
        let existing = [
            ("Lama", "https://lama.example/"),
            ("Lain", "https://lain.example/"),
        ];
        // Judul emoji + alamat intranet http berport + query
        // biasa diterima; spasi tepi dibuang, skema jadi
        // huruf kecil, sisanya persis.
        let got = validate_bookmark_edit(
            &existing,
            0,
            "  Baru \u{1f600}  ",
            " HTTP://intranet:8080/cari?q=kopi&hal=2 ",
        )
        .unwrap();
        assert_eq!(
            got,
            (
                "Baru \u{1f600}".to_string(),
                "http://intranet:8080/cari?q=kopi&hal=2".to_string()
            )
        );
        // Edit judul saja pada alamat yang sama tetap boleh,
        // termasuk beda garis miring ekor dari dirinya.
        let got = validate_bookmark_edit(&existing, 0, "Judul saja", "https://lama.example")
            .unwrap();
        assert_eq!(got.0, "Judul saja");
        // Indeks basi ditolak, bukan panik.
        assert_eq!(
            validate_bookmark_edit(&existing, 9, "X", "https://x.example/"),
            Err(BookmarkEditError::NotFound)
        );
    }

    #[test]
    fn edit_bookmark_tabrakan_termasuk_garis_miring_ekor() {
        let existing = [
            ("Satu", "https://satu.example/"),
            ("Dua", "https://dua.example/halaman"),
        ];
        // Persis sama dengan bookmark lain: tabrakan.
        assert_eq!(
            validate_bookmark_edit(&existing, 0, "Satu", "https://dua.example/halaman"),
            Err(BookmarkEditError::UrlDuplicate)
        );
        // Cuma beda garis miring ekor (dan huruf besar):
        // tetap tabrakan menurut dedupe impor.
        assert_eq!(
            validate_bookmark_edit(&existing, 0, "Satu", "HTTPS://DUA.example/halaman/"),
            Err(BookmarkEditError::UrlDuplicate)
        );
    }

    #[test]
    fn edit_bookmark_skema_terlarang_dan_userinfo_ditolak() {
        let existing = [("Satu", "https://satu.example/")];
        for url in [
            "javascript:alert(1)",
            "data:text/html,halo",
            "file:///C:/rahasia.txt",
            "blob:https://satu.example/abc",
            "about:blank",
            "view-source:https://satu.example/",
            "hampa://beranda",
            "chrome://settings",
            // Teks pencarian / tanpa skema bukan alamat.
            "kucing lucu",
            "satu.example/halaman",
            // Userinfo/kredensial tidak pernah disimpan.
            "https://user:pass@satu.example/",
            "https://user@satu.example/",
            // Spasi, backslash, host tidak sah, port rusak.
            "https://satu.example/a b",
            "https://satu.example\\@jahat.example/",
            "https://999.1.1.1/",
            "https://satu.example:99999/",
            "",
            "   ",
        ] {
            assert_eq!(
                validate_bookmark_edit(&existing, 0, "Satu", url),
                Err(BookmarkEditError::UrlInvalid),
                "{url}"
            );
        }
        // Lewat 2.048 karakter ditolak walau bentuknya sah.
        let panjang = format!("https://satu.example/{}", "a".repeat(2048));
        assert_eq!(
            validate_bookmark_edit(&existing, 0, "Satu", &panjang),
            Err(BookmarkEditError::UrlInvalid)
        );
    }

    #[test]
    fn edit_bookmark_judul_kosong_panjang_kontrol() {
        let existing = [("Satu", "https://satu.example/")];
        for judul in ["", "   ", "\u{1}\u{2}"] {
            assert_eq!(
                validate_bookmark_edit(&existing, 0, judul, "https://satu.example/"),
                Err(BookmarkEditError::TitleEmpty),
                "{judul:?}"
            );
        }
        // 300 pas diterima, 301 ditolak tanpa dipotong.
        assert!(validate_bookmark_title(&"x".repeat(300)).is_ok());
        assert_eq!(
            validate_bookmark_title(&"x".repeat(301)),
            Err(BookmarkEditError::TitleTooLong)
        );
        // Karakter kontrol diratakan aman, emoji utuh.
        assert_eq!(
            validate_bookmark_title("Baris\nbaru\t\u{1f600}").unwrap(),
            "Baris baru \u{1f600}"
        );
    }

    #[test]
    fn saring_bookmark_kapital_dan_diakritik() {
        let bookmarks = [
            ("Café Pagi", "https://kopi.example/menu"),
            ("Cafe\u{301} Terurai", "https://terurai.example/"),
            ("Resep Rendang", "https://dapur.example/rendang"),
        ];
        // cafe, CAFE, dan café semuanya cocok dengan judul
        // berdiakritik gabungan maupun terurai.
        for query in ["cafe", "CAFE", "café", "Café", "cafe\u{301}"] {
            assert_eq!(filter_bookmarks(&bookmarks, query), vec![0, 1], "{query}");
        }
        // Diakritik di kata kunci tidak menghalangi judul
        // tanpa diakritik.
        assert_eq!(filter_bookmarks(&bookmarks, "rèndang"), vec![2]);
    }

    #[test]
    fn saring_bookmark_banyak_kata_semua_harus_cocok() {
        let bookmarks = [
            ("Resep Kopi", "https://dapur.example/kopi"),
            ("Resep Teh", "https://dapur.example/teh"),
            ("Berita Kopi", "https://kabar.example/kopi"),
        ];
        // Satu kata di judul, kata lain di host/alamat
        // bookmark yang sama: cocok. Kata yang hanya ada
        // di bookmark lain tidak ikut menggenapkan.
        assert_eq!(filter_bookmarks(&bookmarks, "resep dapur"), vec![0, 1]);
        assert_eq!(filter_bookmarks(&bookmarks, "kopi kabar.example"), vec![2]);
        assert!(filter_bookmarks(&bookmarks, "resep kabar").is_empty());
        assert!(filter_bookmarks(&bookmarks, "kopi tidakada").is_empty());
    }

    #[test]
    fn saring_bookmark_host_judul_dan_alamat() {
        let bookmarks = [
            ("Judul Biasa", "https://toko-kopi.example/katalog?q=susu"),
            ("Toko Kopi", "https://lain.example/"),
        ];
        // Host saja cocok walau judul tidak mengandungnya.
        assert_eq!(filter_bookmarks(&bookmarks, "toko-kopi"), vec![0]);
        // Judul saja cocok walau host tidak mengandungnya.
        assert_eq!(filter_bookmarks(&bookmarks, "biasa"), vec![0]);
        // Potongan alamat (path/query) ikut dicari.
        assert_eq!(filter_bookmarks(&bookmarks, "katalog susu"), vec![0]);
        // Urutan tersimpan dipertahankan, tidak diurut ulang.
        assert_eq!(filter_bookmarks(&bookmarks, "kopi"), vec![0, 1]);
    }

    #[test]
    fn saring_bookmark_emoji_dan_kosong() {
        let bookmarks = [
            ("Kucing \u{1f431} Lucu", "https://hewan.example/kucing"),
            ("Sayang \u{2764}\u{fe0f}", "https://hati.example/"),
            ("Polos", "https://polos.example/"),
        ];
        // Judul emoji dicari kata maupun emojinya; hati
        // tanpa pemilih variasi tetap cocok.
        assert_eq!(filter_bookmarks(&bookmarks, "kucing"), vec![0]);
        assert_eq!(filter_bookmarks(&bookmarks, "\u{1f431}"), vec![0]);
        assert_eq!(filter_bookmarks(&bookmarks, "\u{2764}"), vec![1]);
        assert_eq!(filter_bookmarks(&bookmarks, "\u{2764}\u{fe0f} sayang"), vec![1]);
        // Kosong/spasi saja tampil semua, urutan tersimpan.
        assert_eq!(filter_bookmarks(&bookmarks, ""), vec![0, 1, 2]);
        assert_eq!(filter_bookmarks(&bookmarks, "   \t "), vec![0, 1, 2]);
        // Tidak cocok sama sekali: hasil kosong.
        assert!(filter_bookmarks(&bookmarks, "zebra").is_empty());
        // Kata kunci lewat 200 karakter dipotong, bukan
        // membuat saringan gagal total.
        let panjang = format!("kucing{}", " ".repeat(300));
        assert_eq!(filter_bookmarks(&bookmarks, &panjang), vec![0]);
    }

    #[test]
    fn baris_panel_bookmark_dengan_baris_cari() {
        // Tanpa saringan, pilihan urutan tertutup: cari,
        // urutkan, lalu buka/Edit/Hapus per bookmark.
        assert_eq!(
            bookmark_panel_row(0, 2, false, false),
            Some(BookmarkPanelRow::Search)
        );
        assert_eq!(
            bookmark_panel_row(1, 2, false, false),
            Some(BookmarkPanelRow::SortToggle)
        );
        assert_eq!(
            bookmark_panel_row(2, 2, false, false),
            Some(BookmarkPanelRow::Open(0))
        );
        assert_eq!(
            bookmark_panel_row(3, 2, false, false),
            Some(BookmarkPanelRow::Edit(0))
        );
        assert_eq!(
            bookmark_panel_row(4, 2, false, false),
            Some(BookmarkPanelRow::Delete(0))
        );
        assert_eq!(
            bookmark_panel_row(5, 2, false, false),
            Some(BookmarkPanelRow::Open(1))
        );
        assert_eq!(
            bookmark_panel_row(7, 2, false, false),
            Some(BookmarkPanelRow::Delete(1))
        );
        assert_eq!(bookmark_panel_row(8, 2, false, false), None);
        // Saringan aktif: baris Hapus saringan menggeser
        // semua baris hasil satu ke bawah.
        assert_eq!(
            bookmark_panel_row(2, 1, true, false),
            Some(BookmarkPanelRow::ClearFilter)
        );
        assert_eq!(
            bookmark_panel_row(3, 1, true, false),
            Some(BookmarkPanelRow::Open(0))
        );
        assert_eq!(
            bookmark_panel_row(4, 1, true, false),
            Some(BookmarkPanelRow::Edit(0))
        );
        assert_eq!(
            bookmark_panel_row(5, 1, true, false),
            Some(BookmarkPanelRow::Delete(0))
        );
        assert_eq!(bookmark_panel_row(6, 1, true, false), None);
        // Hasil kosong satu baris info, klik berikutnya diam.
        assert_eq!(
            bookmark_panel_row(3, 0, true, false),
            Some(BookmarkPanelRow::Empty)
        );
        assert_eq!(bookmark_panel_row(4, 0, true, false), None);
        assert_eq!(
            bookmark_panel_row(2, 0, false, false),
            Some(BookmarkPanelRow::Empty)
        );
    }

    #[test]
    fn baris_panel_bookmark_pilihan_urutan_dibuka() {
        // Pilihan dibuka: lima pilihan persis urutan
        // panel, lalu keterangan, baru Hapus saringan
        // dan hasil. Saringan tetap menggeser hasil.
        for (i, sort) in BookmarkSort::ALL.iter().enumerate() {
            assert_eq!(
                bookmark_panel_row(2 + i, 1, true, true),
                Some(BookmarkPanelRow::SortOption(*sort))
            );
        }
        assert_eq!(
            bookmark_panel_row(7, 1, true, true),
            Some(BookmarkPanelRow::SortNote)
        );
        assert_eq!(
            bookmark_panel_row(8, 1, true, true),
            Some(BookmarkPanelRow::ClearFilter)
        );
        assert_eq!(
            bookmark_panel_row(9, 1, true, true),
            Some(BookmarkPanelRow::Open(0))
        );
        assert_eq!(
            bookmark_panel_row(10, 1, true, true),
            Some(BookmarkPanelRow::Edit(0))
        );
        assert_eq!(
            bookmark_panel_row(11, 1, true, true),
            Some(BookmarkPanelRow::Delete(0))
        );
        assert_eq!(bookmark_panel_row(12, 1, true, true), None);
        // Tanpa saringan dan hasil kosong pun pilihan
        // tetap di tempat yang sama.
        assert_eq!(
            bookmark_panel_row(8, 0, false, true),
            Some(BookmarkPanelRow::Empty)
        );
        assert_eq!(bookmark_panel_row(9, 0, false, true), None);
        // Label pilihan persis seperti di panel.
        let label: Vec<&str> = BookmarkSort::ALL.iter().map(|s| s.label(false)).collect();
        assert_eq!(
            label,
            [
                "Urutan tersimpan",
                "Nama A\u{2013}Z",
                "Nama Z\u{2013}A",
                "Terbaru ditambahkan",
                "Terlama ditambahkan",
            ]
        );
    }

    #[test]
    fn urut_bookmark_nama_kapital_dan_diakritik() {
        let bookmarks = [
            ("Zebra", "https://zebra.example/"),
            ("\u{c9}clair", "https://eclair.example/"),
            ("caf\u{e9}", "https://b.example/"),
            ("CAFE", "https://a.example/"),
            ("Banana", "https://banana.example/"),
            ("Cafe\u{301} Terurai", "https://terurai.example/"),
        ];
        let semua: Vec<usize> = (0..bookmarks.len()).collect();
        // Kapital dan diakritik Latin (gabungan maupun
        // terurai) dilipat seperti saringan cari; cafe
        // yang sama persis ditentukan alamatnya.
        assert_eq!(
            sort_bookmark_indices(&bookmarks, semua.clone(), BookmarkSort::NameAsc),
            vec![4, 3, 2, 5, 1, 0]
        );
        assert_eq!(
            sort_bookmark_indices(&bookmarks, semua, BookmarkSort::NameDesc),
            vec![0, 1, 5, 3, 2, 4]
        );
    }

    #[test]
    fn urut_bookmark_kosong_host_emoji_dan_simbol() {
        let bookmarks = [
            ("\u{1f431}", "https://zeta.example/"),
            ("", "https://melon.example/"),
            ("\u{1f34e}\u{1f34f}", "https://apel.example/"),
            ("\u{1f436} Anjing", "https://anjing.example/"),
            ("#Tagar", "https://tagar.example/"),
            ("123 Angka", "https://angka.example/"),
            ("Zebra", "https://zebra.example/"),
            ("   ", "https://buku.example/"),
        ];
        let semua: Vec<usize> = (0..bookmarks.len()).collect();
        // Judul kosong memakai host (buku, melon);
        // awalan emoji/simbol sesudah huruf+angka dan
        // dibandingkan dari katanya (anjing, tagar);
        // emoji saja paling belakang menurut alamat
        // (apel sebelum zeta).
        assert_eq!(
            sort_bookmark_indices(&bookmarks, semua.clone(), BookmarkSort::NameAsc),
            vec![5, 7, 1, 6, 3, 4, 2, 0]
        );
        // Z-A membalik nama di dalam kelompoknya, tapi
        // kelompok emoji/simbol tetap sesudah huruf+angka.
        assert_eq!(
            sort_bookmark_indices(&bookmarks, semua, BookmarkSort::NameDesc),
            vec![6, 1, 7, 5, 4, 3, 0, 2]
        );
    }

    #[test]
    fn urut_bookmark_judul_sama_stabil_lalu_alamat() {
        let bookmarks = [
            ("Sama", "https://zeta.example/"),
            ("Sama", "https://alfa.example/"),
            ("Sama", "https://alfa.example/"),
            ("Sama", "https://beta.example/"),
        ];
        let semua: Vec<usize> = (0..bookmarks.len()).collect();
        // Judul sama ditentukan alamat; alamat pun sama
        // mempertahankan urutan tersimpan (1 sebelum 2),
        // di kedua arah.
        assert_eq!(
            sort_bookmark_indices(&bookmarks, semua.clone(), BookmarkSort::NameAsc),
            vec![1, 2, 3, 0]
        );
        assert_eq!(
            sort_bookmark_indices(&bookmarks, semua, BookmarkSort::NameDesc),
            vec![1, 2, 3, 0]
        );
    }

    #[test]
    fn urut_bookmark_terbaru_terlama_urutan_tersimpan() {
        let bookmarks = [
            ("Satu", "https://satu.example/"),
            ("Dua", "https://dua.example/"),
            ("Tiga", "https://tiga.example/"),
            ("Empat", "https://empat.example/"),
        ];
        // Tanpa cap waktu: terlama = urutan tersimpan,
        // terbaru = urutan tersimpan terbalik, termasuk
        // buat subset hasil saringan.
        assert_eq!(
            sort_bookmark_indices(&bookmarks, vec![2, 0, 3, 1], BookmarkSort::Stored),
            vec![0, 1, 2, 3]
        );
        assert_eq!(
            sort_bookmark_indices(&bookmarks, vec![3, 1], BookmarkSort::Oldest),
            vec![1, 3]
        );
        assert_eq!(
            sort_bookmark_indices(&bookmarks, vec![1, 3], BookmarkSort::Newest),
            vec![3, 1]
        );
        assert_eq!(
            sort_bookmark_indices(&bookmarks, vec![0, 1, 2, 3], BookmarkSort::Newest),
            vec![3, 2, 1, 0]
        );
    }

    #[test]
    fn urut_bookmark_saringan_hasil_sama_menunjuk_asli() {
        let bookmarks = [
            ("Kopi Zebra", "https://zebra.example/kopi"),
            ("Teh", "https://teh.example/"),
            ("Kopi Alfa", "https://alfa.example/kopi"),
            ("Kopi Melon", "https://melon.example/kopi"),
        ];
        let matched = filter_bookmarks(&bookmarks, "kopi");
        assert_eq!(matched, vec![0, 2, 3]);
        // Mengganti urutan tidak mengubah saringan:
        // hitungan dan isi hasil sama, hanya urutan
        // tampilnya beda, dan indeksnya tetap menunjuk
        // bookmark asli yang terlihat.
        for sort in BookmarkSort::ALL {
            let terurut = sort_bookmark_indices(&bookmarks, matched.clone(), sort);
            assert_eq!(terurut.len(), matched.len(), "{sort:?}");
            let mut isi = terurut.clone();
            isi.sort_unstable();
            assert_eq!(isi, matched, "{sort:?}");
        }
        let nama = sort_bookmark_indices(&bookmarks, matched.clone(), BookmarkSort::NameAsc);
        assert_eq!(nama, vec![2, 3, 0]);
        assert_eq!(bookmarks[nama[0]].0, "Kopi Alfa");
        let terbaru = sort_bookmark_indices(&bookmarks, matched, BookmarkSort::Newest);
        assert_eq!(terbaru, vec![3, 2, 0]);
        assert_eq!(bookmarks[terbaru[0]].0, "Kopi Melon");
        // Daftar tersimpan sendiri tidak berubah.
        assert_eq!(bookmarks[0].0, "Kopi Zebra");
        assert_eq!(bookmarks[2].0, "Kopi Alfa");
    }

    #[test]
    fn pilihan_urut_bookmark_settings_lama_dan_rusak() {
        // Settings lama tanpa pilihan: Urutan tersimpan.
        assert_eq!(parse_settings("{}").bookmark_sort, BookmarkSort::Stored);
        assert_eq!(
            parse_settings(r#"{"lang":"en"}"#).bookmark_sort,
            BookmarkSort::Stored
        );
        // Pilihan sah terbaca, pengaturan lain utuh.
        let s = parse_settings(r#"{"lang":"en","bookmark_sort":"name-desc"}"#);
        assert_eq!(s.bookmark_sort, BookmarkSort::NameDesc);
        assert_eq!(s.lang, "en");
        // Nilai tidak dikenal/bukan string/null: jatuh ke
        // Urutan tersimpan saja, settings lain tidak ikut
        // jatuh ke default.
        for json in [
            r#"{"lang":"en","bookmark_sort":"acak"}"#,
            r#"{"lang":"en","bookmark_sort":42}"#,
            r#"{"lang":"en","bookmark_sort":null}"#,
        ] {
            let s = parse_settings(json);
            assert_eq!(s.bookmark_sort, BookmarkSort::Stored, "{json}");
            assert_eq!(s.lang, "en", "{json}");
        }
        // Tersimpan sebagai enum string yang terbaca balik.
        let mut s = Settings::default();
        s.bookmark_sort = BookmarkSort::Newest;
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains(r#""bookmark_sort":"newest""#));
        assert_eq!(parse_settings(&json).bookmark_sort, BookmarkSort::Newest);
    }

    #[test]
    fn hasil_saring_menunjuk_bookmark_asli() {
        let bookmarks = [
            ("Satu", "https://satu.example/"),
            ("Dua Kopi", "https://dua.example/"),
            ("Tiga", "https://tiga.example/"),
            ("Empat Kopi", "https://empat.example/"),
        ];
        // Hasil tersaring membawa indeks asli, bukan nomor
        // urut hasil: hasil pertama adalah bookmark ke-2.
        let matched = filter_bookmarks(&bookmarks, "kopi");
        assert_eq!(matched, vec![1, 3]);
        let (title, url) = bookmarks[matched[0]];
        assert_eq!(
            resolve_bookmark_index(&bookmarks, matched[0], title, url),
            Some(1)
        );
        // Daftar bergeser sesudah render: pasangan persis
        // yang tunggal tetap ketemu di posisi barunya.
        let bergeser = [
            ("Baru", "https://baru.example/"),
            ("Satu", "https://satu.example/"),
            ("Dua Kopi", "https://dua.example/"),
        ];
        assert_eq!(
            resolve_bookmark_index(&bergeser, 1, "Dua Kopi", "https://dua.example/"),
            Some(2)
        );
        // Hilang atau ganda persis: tidak menebak.
        assert_eq!(
            resolve_bookmark_index(&bergeser, 0, "Hilang", "https://hilang.example/"),
            None
        );
        let ganda = [
            ("Sama", "https://sama.example/"),
            ("Sama", "https://sama.example/"),
        ];
        assert_eq!(
            resolve_bookmark_index(&ganda, 5, "Sama", "https://sama.example/"),
            None
        );
    }

    #[test]
    fn hapus_bookmark_identitas_saring_urut_duplikat_berubah() {
        // Duplikat alamat sama judul beda, plus hasil
        // saringan yang diurutkan nama Z-A: baris hapus
        // hasil pertama menunjuk bookmark asli hasil
        // itu, bukan posisi tampilnya.
        let bookmarks = [
            ("Kopi Pagi", "https://sama.example/"),
            ("Kopi Senja", "https://sama.example/"),
            ("Teh Melati", "https://teh.example/"),
            ("Kopi Malam", "https://malam.example/"),
        ];
        let tampil = sort_bookmark_indices(
            &bookmarks,
            filter_bookmarks(&bookmarks, "kopi"),
            BookmarkSort::NameDesc,
        );
        assert_eq!(tampil, vec![1, 0, 3]);
        let (title, url) = bookmarks[tampil[0]];
        assert_eq!(
            resolve_bookmark_index(&bookmarks, tampil[0], title, url),
            Some(1),
            "yang dihapus Kopi Senja, Kopi Pagi alamat sama utuh"
        );
        // Entri berubah sesudah render (judul atau alamat
        // diganti): identitas lama tidak menunjuk entri
        // baru itu, hapus tidak melakukan apa-apa.
        let berubah = [
            ("Kopi Pagi", "https://sama.example/"),
            ("Judul Baru", "https://sama.example/"),
            ("Teh Melati", "https://teh.example/"),
            ("Kopi Malam", "https://malam.example/"),
        ];
        assert_eq!(
            resolve_bookmark_index(&berubah, 1, "Kopi Senja", "https://sama.example/"),
            None
        );
        let berubah_url = [
            ("Kopi Pagi", "https://sama.example/"),
            ("Kopi Senja", "https://lain.example/"),
        ];
        assert_eq!(
            resolve_bookmark_index(
                &berubah_url,
                1,
                "Kopi Senja",
                "https://sama.example/"
            ),
            None,
            "alamat berubah: identitas lama hilang, tidak menebak"
        );
        // Konfirmasi dua klik kedaluwarsa beberapa detik.
        assert!(bookmark_delete_confirm_active(0));
        assert!(bookmark_delete_confirm_active(
            BOOKMARK_DELETE_CONFIRM_SECS - 1
        ));
        assert!(!bookmark_delete_confirm_active(
            BOOKMARK_DELETE_CONFIRM_SECS
        ));
        assert!(!bookmark_delete_confirm_active(60));
    }

    #[test]
    fn saring_riwayat_diakritik_dan_banyak_kata() {
        // Urutan tersimpan lama ke baru.
        let entries = [
            ("Café Pagi", "https://kopi.example/menu"),
            ("Resep Rendang", "https://dapur.example/rendang"),
            ("Cafe\u{301} Senja", "https://senja.example/"),
            ("Berita Kopi", "https://kabar.example/kopi"),
        ];
        // cafe, CAFE, dan café cocok dengan judul
        // berdiakritik gabungan maupun terurai; hasil
        // kronologis terbaru dulu, bukan relevansi.
        for query in ["cafe", "CAFE", "café", "Cafe\u{301}"] {
            let hasil = filter_history(&entries, query);
            assert_eq!(hasil.indices, vec![2, 0], "{query}");
            assert_eq!(hasil.total, 2, "{query}");
        }
        // Semua kata harus cocok di entri yang sama, kata
        // boleh di bidang berbeda (judul + host/alamat).
        assert_eq!(filter_history(&entries, "berita kabar").indices, vec![3]);
        assert_eq!(filter_history(&entries, "kopi menu").indices, vec![0]);
        assert!(filter_history(&entries, "resep kabar").indices.is_empty());
        assert!(filter_history(&entries, "kopi tidakada").indices.is_empty());
        // Host saja cocok walau judul tidak mengandungnya.
        assert_eq!(filter_history(&entries, "dapur.example").indices, vec![1]);
        // Daftar tersimpan tidak berubah karena pencarian.
        assert_eq!(entries[0].0, "Café Pagi");
    }

    #[test]
    fn saring_riwayat_judul_kosong_dan_kueri_spasi() {
        let entries = [
            ("", "https://contoh.id/artikel/kopi?x=1"),
            ("   ", "https://lain.example/"),
            ("Judul Ada", "https://ada.example/"),
        ];
        // Judul kosong dicari lewat host/path alamatnya.
        assert_eq!(filter_history(&entries, "contoh artikel").indices, vec![0]);
        assert_eq!(filter_history(&entries, "lain").indices, vec![1]);
        // Tampil host+path tanpa skema/query/kredensial.
        assert_eq!(
            history_display_title("", "https://contoh.id/artikel/kopi?x=1"),
            "contoh.id/artikel/kopi"
        );
        assert_eq!(
            history_display_title("  ", "https://user:rahasia@contoh.id:8080/a#frag"),
            "contoh.id:8080/a"
        );
        assert_eq!(
            history_display_title("Judul Ada", "https://ada.example/"),
            "Judul Ada"
        );
        // Kueri kosong/spasi saja tampil semua, terbaru dulu.
        for query in ["", "   \t "] {
            let hasil = filter_history(&entries, query);
            assert_eq!(hasil.indices, vec![2, 1, 0], "{query:?}");
            assert_eq!(hasil.total, 3, "{query:?}");
        }
        // Kata kunci lewat 200 karakter dipotong, bukan
        // membuat saringan gagal total.
        let panjang = format!("judul{}", " ".repeat(300));
        assert_eq!(filter_history(&entries, &panjang).indices, vec![2]);
    }

    #[test]
    fn saring_riwayat_batas_200_hitungan_jujur() {
        // 250 entri cocok semua: tampil 200 terbaru,
        // total tetap 250 buat hitungan jujur.
        let owned: Vec<(String, String)> = (0..250)
            .map(|i| {
                (
                    format!("Kopi nomor {i}"),
                    format!("https://kopi.example/{i}"),
                )
            })
            .collect();
        let entries: Vec<(&str, &str)> = owned
            .iter()
            .map(|(t, u)| (t.as_str(), u.as_str()))
            .collect();
        let hasil = filter_history(&entries, "kopi");
        assert_eq!(hasil.total, 250);
        assert_eq!(hasil.indices.len(), MAX_HISTORY_SEARCH_RESULTS);
        assert_eq!(hasil.indices[0], 249);
        assert_eq!(hasil.indices[199], 50);
        // Tanpa saringan daftar penuh tampil apa adanya.
        let penuh = filter_history(&entries, "");
        assert_eq!(penuh.total, 250);
        assert_eq!(penuh.indices.len(), 250);
        // Pemisah ribuan hitungan dua bahasa.
        assert_eq!(format_grouped_count(1483, false), "1.483");
        assert_eq!(format_grouped_count(1483, true), "1,483");
        assert_eq!(format_grouped_count(200, false), "200");
        assert_eq!(format_grouped_count(1000000, false), "1.000.000");
    }

    #[test]
    fn baris_panel_riwayat_dengan_baris_cari() {
        // Tanpa saringan: cari, lalu dua baris per hasil
        // (buka, hapus entri ini).
        assert_eq!(
            history_panel_row(0, 2, 0, false),
            Some(HistoryPanelRow::Search)
        );
        assert_eq!(
            history_panel_row(1, 2, 0, false),
            Some(HistoryPanelRow::Open(0))
        );
        assert_eq!(
            history_panel_row(2, 2, 0, false),
            Some(HistoryPanelRow::Delete(0))
        );
        assert_eq!(
            history_panel_row(3, 2, 0, false),
            Some(HistoryPanelRow::Open(1))
        );
        assert_eq!(
            history_panel_row(4, 2, 0, false),
            Some(HistoryPanelRow::Delete(1))
        );
        assert_eq!(history_panel_row(5, 2, 0, false), None);
        // Saringan aktif: Hapus saringan menggeser hasil.
        assert_eq!(
            history_panel_row(1, 2, 0, true),
            Some(HistoryPanelRow::ClearFilter)
        );
        assert_eq!(
            history_panel_row(2, 2, 0, true),
            Some(HistoryPanelRow::Open(0))
        );
        assert_eq!(
            history_panel_row(3, 2, 0, true),
            Some(HistoryPanelRow::Delete(0))
        );
        assert_eq!(
            history_panel_row(5, 2, 0, true),
            Some(HistoryPanelRow::Delete(1))
        );
        assert_eq!(history_panel_row(6, 2, 0, true), None);
        // Kosong: satu baris kosong sesudah baris cari
        // (dan Hapus saringan bila saringan aktif).
        assert_eq!(
            history_panel_row(1, 0, 0, false),
            Some(HistoryPanelRow::Empty)
        );
        assert_eq!(history_panel_row(2, 0, 0, false), None);
        assert_eq!(
            history_panel_row(2, 0, 0, true),
            Some(HistoryPanelRow::Empty)
        );
        assert_eq!(history_panel_row(3, 0, 0, true), None);
    }

    #[test]
    fn saring_daftar_bacaan_kata_dan_status() {
        // Urutan tersimpan terbaru dulu; status campuran.
        let entries = [
            ("Café Pagi", "https://kopi.example/menu", false),
            ("Resep Rendang", "https://dapur.example/rendang", true),
            ("Cafe\u{301} Senja", "https://senja.example/", true),
            ("Berita Kopi", "https://kabar.example/kopi", false),
        ];
        use ReadingStatusFilter::{All, Read, Unread};
        // Kapital dan diakritik Latin diabaikan, gabungan
        // maupun terurai, urutan tersimpan dipertahankan.
        for query in ["cafe", "CAFE", "café", "Cafe\u{301}"] {
            assert_eq!(filter_reading_list(&entries, query, All), vec![0, 2], "{query}");
        }
        // Status menyaring hasil kata yang sama.
        assert_eq!(filter_reading_list(&entries, "cafe", Unread), vec![0]);
        assert_eq!(filter_reading_list(&entries, "cafe", Read), vec![2]);
        // Kata kosong/spasi saja tampil semua sesuai status.
        for query in ["", "   \t "] {
            assert_eq!(filter_reading_list(&entries, query, All), vec![0, 1, 2, 3]);
            assert_eq!(filter_reading_list(&entries, query, Unread), vec![0, 3]);
            assert_eq!(filter_reading_list(&entries, query, Read), vec![1, 2]);
        }
        // Semua kata harus cocok di entri yang sama, kata
        // boleh di bidang berbeda (judul + host/alamat).
        assert_eq!(filter_reading_list(&entries, "berita kabar", All), vec![3]);
        assert_eq!(filter_reading_list(&entries, "kopi menu", All), vec![0]);
        assert!(filter_reading_list(&entries, "resep kabar", All).is_empty());
        assert!(filter_reading_list(&entries, "kopi tidakada", All).is_empty());
        // Host saja cocok walau judul tidak mengandungnya,
        // tapi status tetap berlaku di atasnya.
        assert_eq!(filter_reading_list(&entries, "dapur.example", All), vec![1]);
        assert!(filter_reading_list(&entries, "dapur.example", Unread).is_empty());
        // Label pilihan status dua bahasa, urutan tampil.
        assert_eq!(ReadingStatusFilter::ALL, [All, Unread, Read]);
        assert_eq!(All.label(false), "Semua");
        assert_eq!(Unread.label(false), "Belum dibaca");
        assert_eq!(Read.label(false), "Sudah dibaca");
        assert_eq!(All.label(true), "All");
        assert_eq!(Unread.label(true), "Unread");
        assert_eq!(Read.label(true), "Read");
        // Kata kunci lewat 200 karakter dipotong, bukan
        // membuat saringan gagal total.
        let panjang = format!("berita{}", " ".repeat(300));
        assert_eq!(filter_reading_list(&entries, &panjang, All), vec![3]);
    }

    #[test]
    fn saring_daftar_bacaan_judul_kosong() {
        let entries = [
            ("", "https://contoh.id/artikel/kopi?x=1", false),
            ("   ", "https://lain.example/", true),
            ("Judul Ada", "https://ada.example/", false),
        ];
        use ReadingStatusFilter::{All, Read, Unread};
        // Judul kosong dicari lewat host/path alamatnya
        // dan tampil host+path tanpa skema/query.
        assert_eq!(filter_reading_list(&entries, "contoh artikel", All), vec![0]);
        assert_eq!(filter_reading_list(&entries, "lain", Read), vec![1]);
        assert!(filter_reading_list(&entries, "lain", Unread).is_empty());
        assert_eq!(
            history_display_title("", "https://contoh.id/artikel/kopi?x=1"),
            "contoh.id/artikel/kopi"
        );
        // Daftar kosong tetap kosong apa pun saringannya.
        assert!(filter_reading_list(&[], "kopi", All).is_empty());
        assert!(filter_reading_list(&[], "", Unread).is_empty());
    }

    #[test]
    fn baris_panel_daftar_bacaan_dengan_cari_dan_status() {
        use ReadingStatusFilter::{All, Read, Unread};
        // Tanpa saringan: cari, tiga pilihan status, lalu
        // buka/tandai/hapus per hasil.
        assert_eq!(
            reading_panel_row(0, 2, false),
            Some(ReadingPanelRow::Search)
        );
        assert_eq!(
            reading_panel_row(1, 2, false),
            Some(ReadingPanelRow::StatusOption(All))
        );
        assert_eq!(
            reading_panel_row(2, 2, false),
            Some(ReadingPanelRow::StatusOption(Unread))
        );
        assert_eq!(
            reading_panel_row(3, 2, false),
            Some(ReadingPanelRow::StatusOption(Read))
        );
        assert_eq!(
            reading_panel_row(4, 2, false),
            Some(ReadingPanelRow::Open(0))
        );
        assert_eq!(
            reading_panel_row(5, 2, false),
            Some(ReadingPanelRow::Mark(0))
        );
        assert_eq!(
            reading_panel_row(6, 2, false),
            Some(ReadingPanelRow::Remove(0))
        );
        assert_eq!(
            reading_panel_row(9, 2, false),
            Some(ReadingPanelRow::Remove(1))
        );
        assert_eq!(reading_panel_row(10, 2, false), None);
        // Saringan aktif: Hapus saringan menggeser hasil.
        assert_eq!(
            reading_panel_row(4, 2, true),
            Some(ReadingPanelRow::ClearFilter)
        );
        assert_eq!(
            reading_panel_row(5, 2, true),
            Some(ReadingPanelRow::Open(0))
        );
        assert_eq!(
            reading_panel_row(10, 2, true),
            Some(ReadingPanelRow::Remove(1))
        );
        assert_eq!(reading_panel_row(11, 2, true), None);
        // Kosong: satu baris kosong sesudah pilihan status
        // (dan Hapus saringan bila saringan aktif), pilihan
        // status tetap bisa diklik buat keluar dari kosong.
        assert_eq!(
            reading_panel_row(4, 0, false),
            Some(ReadingPanelRow::Empty)
        );
        assert_eq!(reading_panel_row(5, 0, false), None);
        assert_eq!(
            reading_panel_row(5, 0, true),
            Some(ReadingPanelRow::Empty)
        );
        assert_eq!(reading_panel_row(6, 0, true), None);
    }

    #[test]
    fn hasil_saring_menunjuk_daftar_bacaan_asli() {
        let entries = [
            ("Satu", "https://satu.example/", 10, false),
            ("Dua Kopi", "https://dua.example/", 20, true),
            ("Tiga", "https://tiga.example/", 30, false),
        ];
        // Indeks render yang masih persis dipakai apa adanya.
        assert_eq!(
            resolve_reading_index(&entries, 1, "Dua Kopi", "https://dua.example/", 20, true),
            Some(1)
        );
        // Daftar bergeser sesudah render: empatan persis
        // judul/alamat/waktu/status tetap ketemu di tempat
        // barunya; indeks lama yang menunjuk entri lain
        // tidak dipakai.
        let bergeser = [
            ("Baru", "https://baru.example/", 40, false),
            ("Satu", "https://satu.example/", 10, false),
            ("Dua Kopi", "https://dua.example/", 20, true),
        ];
        assert_eq!(
            resolve_reading_index(&bergeser, 0, "Satu", "https://satu.example/", 10, false),
            Some(1)
        );
        // Status berubah sesudah render adalah entri yang
        // tidak lagi persis yang terlihat: tidak menebak.
        assert_eq!(
            resolve_reading_index(&bergeser, 2, "Dua Kopi", "https://dua.example/", 20, false),
            None
        );
        // Waktu tambah beda juga bukan entri yang sama.
        assert_eq!(
            resolve_reading_index(&bergeser, 1, "Satu", "https://satu.example/", 99, false),
            None
        );
        // Empatan persis yang ganda dan sudah bergeser
        // ditolak, bukan ditebak salah satu.
        let ganda = [
            ("Sama", "https://sama.example/", 50, false),
            ("Sama", "https://sama.example/", 50, false),
        ];
        assert_eq!(
            resolve_reading_index(&ganda, 5, "Sama", "https://sama.example/", 50, false),
            None
        );
        // Tapi indeks render yang masih menunjuk salah
        // satunya persis tetap sah.
        assert_eq!(
            resolve_reading_index(&ganda, 1, "Sama", "https://sama.example/", 50, false),
            Some(1)
        );
    }

    #[test]
    fn lanjut_baca_dedupe_persis_terbaru_dulu() {
        // Urutan tersimpan lama ke baru. Alamat yang
        // dikunjungi lagi hanya muncul sekali, di
        // posisi kunjungan terakhirnya.
        let entries = [
            ("Satu", "https://satu.example/"),
            ("Dua", "https://dua.example/"),
            ("Satu Lagi", "https://satu.example/"),
            ("Tiga", "https://tiga.example/"),
            ("Dua Lagi", "https://dua.example/"),
        ];
        assert_eq!(continue_reading_indices(&entries), vec![4, 3, 2]);
        // Dedupe persis per alamat: query beda, huruf
        // besar beda, dan garis miring akhir beda
        // adalah halaman berbeda, bukan digabung.
        let beda = [
            ("A", "https://a.example/artikel"),
            ("B", "https://a.example/artikel?x=1"),
            ("C", "https://A.example/artikel"),
            ("D", "https://a.example/artikel/"),
        ];
        assert_eq!(continue_reading_indices(&beda), vec![3, 2, 1, 0]);
        // Semua alamat sama: satu baris saja, yang
        // terakhir.
        let sama = [
            ("A", "https://sama.example/"),
            ("B", "https://sama.example/"),
            ("C", "https://sama.example/"),
        ];
        assert_eq!(continue_reading_indices(&sama), vec![2]);
    }

    #[test]
    fn lanjut_baca_batas_lima_dan_kosong() {
        // Kosong jujur kosong: tidak ada bagian yang
        // ditampilkan pemanggil.
        assert!(continue_reading_indices(&[]).is_empty());
        // Kurang dari lima tampil semua, terbaru dulu.
        let sedikit = [
            ("A", "https://a.example/"),
            ("B", "https://b.example/"),
        ];
        assert_eq!(continue_reading_indices(&sedikit), vec![1, 0]);
        // Lebih dari lima berbeda: tepat lima terbaru,
        // urutan kronologis terbalik.
        let owned: Vec<(String, String)> = (0..9)
            .map(|i| (format!("Judul {i}"), format!("https://h{i}.example/")))
            .collect();
        let entries: Vec<(&str, &str)> = owned
            .iter()
            .map(|(t, u)| (t.as_str(), u.as_str()))
            .collect();
        let hasil = continue_reading_indices(&entries);
        assert_eq!(hasil, vec![8, 7, 6, 5, 4]);
        assert_eq!(hasil.len(), MAX_CONTINUE_READING);
        // Duplikat di ekor tidak memakan jatah lima:
        // halaman berbeda yang lebih lama tetap masuk.
        let mut ekor = entries.clone();
        ekor.push(("Ulang", "https://h8.example/"));
        ekor.push(("Ulang Lagi", "https://h8.example/"));
        assert_eq!(continue_reading_indices(&ekor), vec![10, 7, 6, 5, 4]);
    }

    #[test]
    fn baris_panel_riwayat_bagian_lanjut_baca() {
        // Tanpa saringan, 3 halaman Lanjut baca, 4
        // hasil: cari, judul bagian, 3 baris Lanjut
        // baca, lalu dua baris per hasil.
        assert_eq!(
            history_panel_row(1, 4, 3, false),
            Some(HistoryPanelRow::ContinueHeader)
        );
        assert_eq!(
            history_panel_row(2, 4, 3, false),
            Some(HistoryPanelRow::Continue(0))
        );
        assert_eq!(
            history_panel_row(4, 4, 3, false),
            Some(HistoryPanelRow::Continue(2))
        );
        assert_eq!(
            history_panel_row(5, 4, 3, false),
            Some(HistoryPanelRow::Open(0))
        );
        assert_eq!(
            history_panel_row(6, 4, 3, false),
            Some(HistoryPanelRow::Delete(0))
        );
        assert_eq!(
            history_panel_row(12, 4, 3, false),
            Some(HistoryPanelRow::Delete(3))
        );
        assert_eq!(history_panel_row(13, 4, 3, false), None);
        // Saringan aktif: bagian Lanjut baca tidak
        // tampil walau continue_count terisi, hasil
        // langsung sesudah Hapus saringan.
        assert_eq!(
            history_panel_row(1, 2, 3, true),
            Some(HistoryPanelRow::ClearFilter)
        );
        assert_eq!(
            history_panel_row(2, 2, 3, true),
            Some(HistoryPanelRow::Open(0))
        );
        // Riwayat kosong: tidak ada judul bagian yang
        // membingungkan, langsung baris kosong jujur.
        assert_eq!(
            history_panel_row(1, 0, 0, false),
            Some(HistoryPanelRow::Empty)
        );
        assert_eq!(history_panel_row(2, 0, 0, false), None);
    }

    #[test]
    fn hasil_saring_menunjuk_riwayat_asli() {
        let entries = [
            ("Satu", "https://satu.example/"),
            ("Dua Kopi", "https://dua.example/"),
            ("Tiga", "https://tiga.example/"),
            ("Empat Kopi", "https://empat.example/"),
        ];
        // Hasil membawa indeks asli terbaru dulu: hasil
        // pertama adalah entri ke-4.
        let hasil = filter_history(&entries, "kopi");
        assert_eq!(hasil.indices, vec![3, 1]);
        // Resolusi klik memakai tigaan judul/alamat/waktu.
        let timed: Vec<(&str, &str, u64)> = entries
            .iter()
            .enumerate()
            .map(|(i, (t, u))| (*t, *u, 100 + i as u64))
            .collect();
        let (title, url, at) = timed[hasil.indices[0]];
        assert_eq!(
            resolve_history_index(&timed, hasil.indices[0], title, url, at),
            Some(3)
        );
        // Daftar bergeser sesudah render: tigaan persis
        // tetap ketemu di tempat barunya; indeks lama yang
        // sekarang menunjuk entri lain tidak dipakai.
        let bergeser = [
            ("Baru", "https://baru.example/", 200),
            ("Empat Kopi", "https://empat.example/", 103),
            ("Lain", "https://lain.example/", 201),
        ];
        assert_eq!(
            resolve_history_index(&bergeser, 3, "Empat Kopi", "https://empat.example/", 103),
            Some(1)
        );
        // Judul/alamat sama tapi waktu beda adalah entri
        // lain: tidak ketemu, tidak menebak.
        assert_eq!(
            resolve_history_index(&bergeser, 1, "Empat Kopi", "https://empat.example/", 999),
            None
        );
        // Duplikat tigaan persis: satu indeks saja yang
        // ditunjuk, jadi hapus hanya menghilangkan satu.
        let ganda = [
            ("Sama", "https://sama.example/", 50),
            ("Sama", "https://sama.example/", 50),
        ];
        assert_eq!(
            resolve_history_index(&ganda, 1, "Sama", "https://sama.example/", 50),
            Some(1)
        );
        assert_eq!(
            resolve_history_index(&ganda, 9, "Sama", "https://sama.example/", 50),
            Some(0)
        );
        assert_eq!(
            resolve_history_index(&bergeser, 0, "Hilang", "https://hilang.example/", 1),
            None
        );
    }

    #[test]
    fn manifest_ekstensi_valid_dan_izin() {
        let info = parse_extension_manifest("contoh", r#"{"manifest_version":3,"name":"Contoh","version":"1.2","permissions":["storage","tabs"],"host_permissions":["https://*.example.com/*"],"content_scripts":[{"matches":["<all_urls>"]}]}"#);
        assert!(info.valid);
        assert_eq!(info.name, "Contoh");
        assert!(info.permissions.contains(&"storage".to_string()));
        assert!(info.permissions.contains(&"content: <all_urls>".to_string()));
        assert!(extension_enabled(&info, &[]));
        assert!(!extension_enabled(&info, &["contoh".to_string()]));
    }

    #[test]
    fn manifest_rusak_tidak_dimuat() {
        assert!(!parse_extension_manifest("x", "bukan json").valid);
        assert!(!parse_extension_manifest("x", r#"{"manifest_version":9,"name":"X"}"#).valid);
        let i18n = parse_extension_manifest("folderku", r#"{"manifest_version":2,"name":"__MSG_appName__","version":"0.1"}"#);
        assert!(i18n.valid);
        assert_eq!(i18n.name, "folderku");
    }

    #[test]
    fn url_awal_dari_argumen() {
        let a = vec!["hampa.exe".to_string(), "--flag".to_string(), "https://example.com/x".to_string()];
        assert_eq!(startup_url(a.into_iter()).as_deref(), Some("https://example.com/x"));
        let b = vec!["hampa.exe".to_string(), "file:///etc/passwd".to_string()];
        assert_eq!(startup_url(b.into_iter()), None);
    }

    #[test]
    fn origin_zoom_persis() {
        // skema+host huruf kecil, path/query/fragment bukan origin
        assert_eq!(site_origin("HTTPS://Example.COM/a?b=1#c").as_deref(), Some("https://example.com"));
        // subdomain beda entri, http lawan https beda entri
        assert_ne!(site_origin("https://www.example.com/"), site_origin("https://example.com/"));
        assert_ne!(site_origin("http://example.com/"), site_origin("https://example.com/"));
        // port beda entri, port bawaan sama dengan tanpa port
        assert_eq!(site_origin("https://example.com:8443/x").as_deref(), Some("https://example.com:8443"));
        assert_eq!(site_origin("https://example.com:443/x").as_deref(), Some("https://example.com"));
        assert_eq!(site_origin("http://example.com:080/x").as_deref(), Some("http://example.com"));
        assert_eq!(site_origin("http://example.com:8080").as_deref(), Some("http://example.com:8080"));
        // userinfo dibuang, termasuk yang mengandung titik dua
        assert_eq!(site_origin("https://user:pass@example.com/x").as_deref(), Some("https://example.com"));
        assert_eq!(site_origin("https://user@example.com:8443/").as_deref(), Some("https://example.com:8443"));
        // IPv6 berkurung, huruf kecil, port terpisah
        assert_eq!(site_origin("http://[2001:DB8::1]:8080/x").as_deref(), Some("http://[2001:db8::1]:8080"));
        assert_eq!(site_origin("http://[::1]/").as_deref(), Some("http://[::1]"));
        assert_eq!(site_origin("http://127.0.0.1:3000/").as_deref(), Some("http://127.0.0.1:3000"));
        assert_eq!(site_origin("http://localhost:8080/").as_deref(), Some("http://localhost:8080"));
        // bukan http/https tidak pernah jadi entri
        for u in ["hampa://beranda", "about:blank", "data:text/html,x", "file:///c:/x.html", "javascript:1", "", "example.com", "https://", "https:///path"] {
            assert_eq!(site_origin(u), None, "{u}");
        }
        // authority rusak ditolak
        for u in ["https://example.com:0/", "https://example.com:99999/", "https://example.com:abc/", "http://::1/", "https://exa mple.com/", "https://999.1.1.1/"] {
            assert_eq!(site_origin(u), None, "{u}");
        }
    }

    #[test]
    fn zoom_per_situs_set_get_reset() {
        let mut s = Settings::default();
        assert_eq!(s.site_zoom_for("https://example.com/"), None);
        assert!(s.set_site_zoom("https://example.com/a", 1.5));
        assert!(s.set_site_zoom("https://www.example.com/", 0.8));
        assert!(s.set_site_zoom("http://example.com/", 2.0));
        // path lain origin sama ikut, subdomain/skema lain tidak
        assert_eq!(s.site_zoom_for("https://example.com/lain"), Some(1.5));
        assert_eq!(s.site_zoom_peek("https://www.example.com/x"), Some(0.8));
        assert_eq!(s.site_zoom_peek("http://example.com/"), Some(2.0));
        // userinfo tidak membuat entri baru
        assert_eq!(s.site_zoom_peek("https://u:p@example.com/"), Some(1.5));
        // reset 100% menghapus entri origin itu saja
        assert!(s.set_site_zoom("https://example.com/", 1.0));
        assert_eq!(s.site_zoom_for("https://example.com/"), None);
        assert_eq!(s.site_zoom_peek("https://www.example.com/"), Some(0.8));
        // bukan http/https dan zoom rusak ditolak tanpa mengubah apa pun
        let sebelum = s.site_zoom.clone();
        assert!(!s.set_site_zoom("hampa://beranda", 1.5));
        assert!(!s.set_site_zoom("file:///x", 1.5));
        assert!(!s.set_site_zoom("https://a.com/", f64::NAN));
        assert!(!s.set_site_zoom("https://a.com/", f64::INFINITY));
        assert!(!s.set_site_zoom("https://a.com/", 0.2));
        assert!(!s.set_site_zoom("https://a.com/", 3.1));
        assert_eq!(s.site_zoom, sebelum);
        // batas rentang diterima
        assert!(s.set_site_zoom("https://a.com/", 0.3));
        assert!(s.set_site_zoom("https://b.com/", 3.0));
    }

    #[test]
    fn zoom_per_situs_batas_200_lru() {
        let mut s = Settings::default();
        for i in 0..200 {
            assert!(s.set_site_zoom(&format!("https://s{i}.example.com/"), 1.5));
        }
        assert_eq!(s.site_zoom.len(), 200);
        // s0 dipakai lagi -> jadi paling baru, s1 sekarang tertua
        assert_eq!(s.site_zoom_for("https://s0.example.com/"), Some(1.5));
        // peek tidak mengubah urutan
        assert_eq!(s.site_zoom_peek("https://s1.example.com/"), Some(1.5));
        // entri ke-201 membuang yang paling lama tidak dipakai (s1)
        assert!(s.set_site_zoom("https://baru.example.com/", 2.0));
        assert_eq!(s.site_zoom.len(), 200);
        assert_eq!(s.site_zoom_peek("https://s1.example.com/"), None);
        assert_eq!(s.site_zoom_peek("https://s0.example.com/"), Some(1.5));
        assert_eq!(s.site_zoom_peek("https://baru.example.com/"), Some(2.0));
        // menulis ulang origin lama juga menyegarkan urutannya
        assert!(s.set_site_zoom("https://s2.example.com/", 1.2));
        assert!(s.set_site_zoom("https://baru2.example.com/", 2.0));
        assert_eq!(s.site_zoom_peek("https://s3.example.com/"), None);
        assert_eq!(s.site_zoom_peek("https://s2.example.com/"), Some(1.2));
    }

    #[test]
    fn zoom_per_situs_sanitized_nilai_rusak_campuran() {
        // Entri rusak dilewati satu-satu, yang sah tetap dipakai,
        // pengaturan lain tidak ikut gugur.
        let json = r#"{"lang":"en","dns_custom":"https://NaN.example/dns","site_zoom":[
            ["https://a.com",1.5],
            ["https://b.com","besar"],
            ["https://c.com",null],
            ["https://d.com",1e400],
            ["https://d2.com",NaN],
            ["https://d3.com",Infinity],
            ["https://e.com",0.1],
            ["https://f.com",9.9],
            ["https://g.com",1.0],
            ["bukan-origin",1.5],
            ["https://H.com",1.5],
            ["https://i.com/path",1.5],
            ["file:///x",1.5],
            "rusak",
            42,
            ["https://j.com"],
            ["https://k.com",1.5,"ekstra"],
            [123,1.5],
            ["https://a.com",2.0],
            ["https://l.com:8443",0.8]
        ]}"#;
        // Lewat parse_settings seperti jalur baca settings.json
        // asli: token NaN/Infinity literal tidak menggugurkan file.
        let s = parse_settings(json);
        assert_eq!(s.lang, "en");
        assert_eq!(s.dns_custom, "https://NaN.example/dns");
        // a.com dobel: yang terakhir menang
        assert_eq!(s.site_zoom_peek("https://a.com/"), Some(2.0));
        assert_eq!(s.site_zoom_peek("https://l.com:8443/"), Some(0.8));
        assert_eq!(s.site_zoom.len(), 2);
        // bentuk site_zoom bukan daftar: kosong, settings lain utuh
        let s2: Settings = serde_json::from_str(r#"{"lang":"en","site_zoom":{"https://a.com":1.5}}"#).unwrap();
        let s2 = s2.sanitized();
        assert_eq!(s2.lang, "en");
        assert!(s2.site_zoom.is_empty());
        let s3: Settings = serde_json::from_str(r#"{"site_zoom":"rusak"}"#).unwrap();
        assert!(s3.sanitized().site_zoom.is_empty());
        // settings lama tanpa field: kosong
        let lama: Settings = serde_json::from_str("{}").unwrap();
        assert!(lama.sanitized().site_zoom.is_empty());
        // hasil bersih bisa ditulis dan dibaca lagi apa adanya
        let mut s4 = Settings::default();
        assert!(s4.set_site_zoom("https://a.com/x", 1.5));
        let teks = serde_json::to_string(&s4).unwrap();
        let balik: Settings = serde_json::from_str(&teks).unwrap();
        assert_eq!(balik.sanitized().site_zoom_peek("https://a.com/"), Some(1.5));
    }

    #[test]
    fn ekstensi_dimatikan_dibersihkan() {
        let s = Settings { disabled_extensions: vec!["b".into(), "a".into(), "a".into(), "../jahat".into(), "".into()], ..Default::default() }.sanitized();
        assert_eq!(s.disabled_extensions, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn lompat_tab_ctrl_angka() {
        assert_eq!(tab_index_for_digit(1, 5), Some(0));
        assert_eq!(tab_index_for_digit(5, 5), Some(4));
        assert_eq!(tab_index_for_digit(8, 5), None);
        assert_eq!(tab_index_for_digit(9, 5), Some(4));
        assert_eq!(tab_index_for_digit(9, 1), Some(0));
        assert_eq!(tab_index_for_digit(9, 20), Some(19));
        assert_eq!(tab_index_for_digit(1, 0), None);
        assert_eq!(tab_index_for_digit(0, 5), None);
        assert_eq!(tab_index_for_digit(10, 20), None);
    }

    #[test]
    fn lipat_grup_tab_aturan() {
        let g = |n: Option<&str>| n.map(|x| x.to_string());
        let groups = vec![g(None), g(Some("Grup 1")), g(Some("Grup 1")), g(Some("Grup 1")), g(None), g(Some("Grup 2")), g(Some("Grup 2"))];
        // tanpa lipat semua tampil; Grup 1 dilipat: label di
        // anggota pertama, dua anggota lain tersembunyi
        assert_eq!(visible_tab_indices(&groups, &[]), vec![0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(
            visible_tab_indices(&groups, &["Grup 1".to_string()]),
            vec![0, 1, 4, 5, 6]
        );
        assert_eq!(group_member_count(&groups, "Grup 1"), 3);
        // sesi rusak: nama tidak ada/duplikat/kontrol dibuang
        assert_eq!(
            sanitize_collapsed_groups(
                &["Grup 1".into(), "Grup 1".into(), "Hantu".into(), "a\nb".into()],
                &groups,
            ),
            vec!["Grup 1".to_string()]
        );
        // Ctrl+Tab melewati tersembunyi dua arah
        let lipat = vec!["Grup 1".to_string()];
        assert_eq!(next_visible_index(&groups, &lipat, 1, 1), Some(4));
        assert_eq!(next_visible_index(&groups, &lipat, 4, -1), Some(1));
        assert_eq!(next_visible_index(&groups, &lipat, 6, 1), Some(0));
        // Ctrl+PageUp/PageDown (Athena 27 Des 16.01): memutar
        // dua arah di ujung, tab tunggal diam di tempat.
        assert_eq!(next_visible_index(&groups, &lipat, 0, -1), Some(6));
        assert_eq!(next_visible_index(&[None], &[], 0, 1), Some(0));
        assert_eq!(next_visible_index(&[None], &[], 0, -1), Some(0));
        assert_eq!(next_visible_index(&[], &lipat, 0, 1), None);
    }


    #[test]
    fn geser_tab_aturan() {
        let g = |n: Option<&str>| n.map(|x| x.to_string());
        // normal bertukar tetangga, tepi diam tidak memutar
        let p = vec![false, false, false];
        let gr = vec![g(None), g(None), g(None)];
        assert_eq!(move_tab_target(&p, &gr, 1, -1), Some(0));
        assert_eq!(move_tab_target(&p, &gr, 1, 1), Some(2));
        assert_eq!(move_tab_target(&p, &gr, 0, -1), None);
        assert_eq!(move_tab_target(&p, &gr, 2, 1), None);
        assert_eq!(move_tab_target(&p, &gr, 5, 1), None);
        assert_eq!(move_tab_target(&p, &gr, 1, 0), None);
        // tersemat hanya di dalam kelompok pin, tab biasa
        // tidak bisa masuk kelompok pin
        let p = vec![true, true, false, false];
        let gr = vec![g(None), g(None), g(None), g(None)];
        assert_eq!(move_tab_target(&p, &gr, 0, 1), Some(1));
        assert_eq!(move_tab_target(&p, &gr, 1, 1), None);
        assert_eq!(move_tab_target(&p, &gr, 2, -1), None);
        assert_eq!(move_tab_target(&p, &gr, 2, 1), Some(3));
        // bergrup hanya di dalam grupnya
        let p = vec![false; 5];
        let gr = vec![g(None), g(Some("Grup 1")), g(Some("Grup 1")), g(Some("Grup 1")), g(None)];
        assert_eq!(move_tab_target(&p, &gr, 2, -1), Some(1));
        assert_eq!(move_tab_target(&p, &gr, 2, 1), Some(3));
        assert_eq!(move_tab_target(&p, &gr, 1, -1), None);
        assert_eq!(move_tab_target(&p, &gr, 3, 1), None);
        // tab biasa melompati blok grup utuh dua arah tanpa
        // bergabung; indeks akhir di seberang blok
        assert_eq!(move_tab_target(&p, &gr, 0, 1), Some(3));
        assert_eq!(move_tab_target(&p, &gr, 4, -1), Some(1));
    }

    #[test]
    fn grup_tab_aturan() {
        assert!(can_group_tab("normal", "https://a.com", false));
        assert!(!can_group_tab("normal", HOME_URL, false));
        assert!(!can_group_tab("normal", "https://a.com", true));
        assert!(!can_group_tab("private", "https://a.com", false));
        assert!(!can_group_tab("sekali-pakai", "https://a.com", false));
        assert_eq!(sanitize_group_name(None), None);
        assert_eq!(sanitize_group_name(Some("   ")), None);
        assert_eq!(sanitize_group_name(Some("a\nb")), None);
        assert_eq!(
            sanitize_group_name(Some("  Kerja  ")),
            Some("Kerja".to_string())
        );
        assert_eq!(
            sanitize_group_name(Some(&"x".repeat(40))).unwrap().chars().count(),
            MAX_GROUP_NAME_CHARS
        );
        let ada = vec![
            Some("Grup 1".to_string()),
            None,
            Some("Grup 3".to_string()),
            Some("Grup 1".to_string()),
        ];
        assert_eq!(new_group_name(&ada), Some("Grup 2".to_string()));
        let penuh: Vec<Option<String>> = (1..=MAX_TAB_GROUPS)
            .map(|n| Some(format!("Grup {n}")))
            .collect();
        assert_eq!(new_group_name(&penuh), None);
        // masuk grup: mendarat sesudah anggota terakhir,
        // anggota bersebelahan dari kiri maupun kanan
        let groups = vec![
            Some("Grup 1".to_string()),
            None,
            Some("Grup 1".to_string()),
            None,
        ];
        assert_eq!(group_join_index(&groups, 3, "Grup 1"), 3);
        assert_eq!(group_join_index(&groups, 1, "Grup 1"), 2);
        assert_eq!(group_join_index(&groups, 1, "Grup 9"), 1);
        assert_eq!(group_join_index(&groups, 2, "Grup 1"), 2);
        // pulihkan grup tertutup: nama asal, bentrok akhiran
        assert_eq!(restored_group_name(&[], "Kerja", false), "Kerja");
        assert_eq!(
            restored_group_name(&["Kerja".into()], "Kerja", false),
            "Kerja (pulihan)"
        );
        assert_eq!(
            restored_group_name(
                &["Kerja".into(), "Kerja (pulihan)".into()],
                "Kerja",
                false
            ),
            "Kerja (pulihan) (pulihan)"
        );
        assert_eq!(
            restored_group_name(&["Work".into()], "Work", true),
            "Work (restored)"
        );
        assert!(restore_closed_group_label("", 0, false).contains("tidak ada"));
        assert!(restore_closed_group_label("Kerja", 3, false).contains("3 tab"));
        assert!(restored_group_toast("Kerja", 3, true).contains("3 tab(s)"));
        assert_eq!(MAX_CLOSED_GROUPS, 10);
    }

    #[test]
    fn ganti_nama_grup_tab_aturan() {
        let g = |n: Option<&str>| n.map(|x| x.to_string());
        let groups = vec![g(Some("Grup 1")), g(Some("Grup 1")), g(None), g(Some("Grup 2"))];
        let lipat = vec!["Grup 1".to_string()];
        // ganti nama: anggota dan daftar lipat ikut, urutan sama
        let (baru, lipat_baru) =
            rename_tab_group(&groups, &lipat, "Grup 1", "  Kerja  ").unwrap();
        assert_eq!(baru, vec![g(Some("Kerja")), g(Some("Kerja")), g(None), g(Some("Grup 2"))]);
        assert_eq!(lipat_baru, vec!["Kerja".to_string()]);
        // bentrok grup lain ditolak, tidak menyatu diam-diam
        assert_eq!(rename_tab_group(&groups, &lipat, "Grup 1", "Grup 2"), None);
        // kosong/spasi/kontrol ditolak
        assert_eq!(rename_tab_group(&groups, &lipat, "Grup 1", "   "), None);
        assert_eq!(rename_tab_group(&groups, &lipat, "Grup 1", "a\nb"), None);
        // grup tidak ada ditolak
        assert_eq!(rename_tab_group(&groups, &lipat, "Hantu", "Kerja"), None);
        // nama sama sesudah trim: no-op sah
        let (sama, _) = rename_tab_group(&groups, &lipat, "Grup 1", " Grup 1 ").unwrap();
        assert_eq!(sama, groups);
        // kepanjangan dipotong batas nama grup
        let (panjang, _) =
            rename_tab_group(&groups, &lipat, "Grup 1", &"x".repeat(40)).unwrap();
        assert_eq!(panjang[0].as_ref().unwrap().chars().count(), MAX_GROUP_NAME_CHARS);
        // nama otomatis berikutnya bebas memakai nama lama yang
        // sudah ditinggalkan, dan tidak bentrok nama hasil rename
        assert_eq!(new_group_name(&baru), Some("Grup 1".to_string()));
        // tutup grup: target kanan ke kiri, fokus kanan lalu
        // kiri, aktif di luar grup tetap, semua anggota None
        let groups = vec![
            g(None),
            g(Some("Kerja")),
            g(Some("Kerja")),
            g(None),
            g(Some("Kuliah")),
        ];
        assert_eq!(
            close_group_plan(&groups, 1, "Kerja"),
            (vec![2, 1], Some(3))
        );
        assert_eq!(
            close_group_plan(&groups, 0, "Kerja"),
            (vec![2, 1], Some(0))
        );
        assert_eq!(
            close_group_plan(&groups, 4, "Kuliah"),
            (vec![4], Some(3))
        );
        let semua = vec![g(Some("Kerja")), g(Some("Kerja"))];
        assert_eq!(close_group_plan(&semua, 0, "Kerja"), (vec![1, 0], None));
        assert_eq!(close_group_plan(&groups, 0, "Hantu"), (vec![], Some(0)));
    }
    #[test]
    fn reload_hanya_tab_hidup_bukan_beranda() {
        assert!(can_reload_tab("https://contoh.id/", true));
        assert!(!can_reload_tab(HOME_URL, true));
        assert!(!can_reload_tab("https://contoh.id/", false));
        assert!(!can_reload_tab("", true));
        assert!(can_stop_tab("https://contoh.id/", true));
        assert!(!can_stop_tab(HOME_URL, true));
        assert!(!can_stop_tab("https://contoh.id/", false));
    }
    #[test]
    fn alt_panah_riwayat_modifier_persis_alt() {
        // Alt saja: mundur/maju
        assert_eq!(history_nav_shortcut("arrowleft", true, false, false, false, false), Some("back"));
        assert_eq!(history_nav_shortcut("arrowright", true, false, false, false, false), Some("forward"));
        // tanpa Alt, Ctrl+Alt (termasuk AltGr), Alt+Shift,
        // Alt+Meta: tidak menavigasi
        assert_eq!(history_nav_shortcut("arrowleft", false, false, false, false, false), None);
        assert_eq!(history_nav_shortcut("arrowleft", true, true, false, false, false), None);
        assert_eq!(history_nav_shortcut("arrowright", true, false, true, false, false), None);
        assert_eq!(history_nav_shortcut("arrowright", true, false, false, true, false), None);
        // di editor teks Alt+panah milik kursor, bukan riwayat
        assert_eq!(history_nav_shortcut("arrowleft", true, false, false, false, true), None);
        assert_eq!(history_nav_shortcut("arrowright", true, false, false, false, true), None);
        // tombol lain bukan pintasan riwayat
        assert_eq!(history_nav_shortcut("arrowup", true, false, false, false, false), None);
        assert_eq!(history_nav_shortcut("a", true, false, false, false, false), None);
    }
    #[test]
    fn riwayat_hanya_tab_hidup_bukan_beranda() {
        assert!(can_history_nav_tab("https://contoh.id/", true));
        assert!(!can_history_nav_tab(HOME_URL, true));
        assert!(!can_history_nav_tab(HOME_URL, false));
        // tab tidur (tanpa webview) tidak dibangunkan
        assert!(!can_history_nav_tab("https://contoh.id/", false));
        assert!(!can_history_nav_tab("", true));
    }
    #[test]
    fn salin_alamat_hanya_url_committed_nyata() {
        // URL nyata dikembalikan persis, termasuk query/fragment
        assert_eq!(
            copyable_address("https://contoh.id/a?b=1#c"),
            Some("https://contoh.id/a?b=1#c".to_string())
        );
        assert_eq!(copyable_address("http://localhost:8080/x"), Some("http://localhost:8080/x".to_string()));
        assert_eq!(copyable_address("file:///C:/dokumen/a.html"), Some("file:///C:/dokumen/a.html".to_string()));
        // beranda native dan URL internal tidak menyalin apa-apa,
        // clipboard lama tidak ditimpa
        assert_eq!(copyable_address(HOME_URL), None);
        assert_eq!(copyable_address("about:blank"), None);
        assert_eq!(copyable_address("about:config"), None);
        assert_eq!(copyable_address("data:text/html,halo"), None);
        assert_eq!(copyable_address("javascript:alert(1)"), None);
        assert_eq!(copyable_address("view-source:https://contoh.id/"), None);
        assert_eq!(copyable_address(""), None);
        assert_eq!(copyable_address("https://"), None);
        assert_eq!(copyable_address("file:"), None);
        // draft kolom alamat tanpa skema bukan alamat committed
        assert_eq!(copyable_address("contoh.id/belum-enter"), None);
    }
    #[test]
    fn salin_judul_dan_alamat_dua_baris() {
        // judul baris pertama, alamat persis baris kedua
        // termasuk query/fragment, tanpa label apa pun
        assert_eq!(
            copy_title_address_text("Halaman Contoh", "https://contoh.id/a?b=1#c"),
            Some("Halaman Contoh\nhttps://contoh.id/a?b=1#c".to_string())
        );
        assert_eq!(
            copy_title_address_text("Dokumen", "file:///C:/dokumen/a.html"),
            Some("Dokumen\nfile:///C:/dokumen/a.html".to_string())
        );
        // judul kosong/spasi saja: alamat saja satu baris,
        // tanpa teks pengganti
        assert_eq!(
            copy_title_address_text("", "https://contoh.id/"),
            Some("https://contoh.id/".to_string())
        );
        assert_eq!(
            copy_title_address_text("  \t \n ", "https://contoh.id/"),
            Some("https://contoh.id/".to_string())
        );
        // alamat tidak boleh disalin: tidak ada teks sama
        // sekali, clipboard lama tidak ditimpa
        for url in [HOME_URL, "about:blank", "data:text/html,halo", "javascript:alert(1)", ""] {
            assert_eq!(copy_title_address_text("Judul", url), None, "{url}");
        }
        // keadaan menu mengikuti alamat yang sama
        assert_eq!(copy_title_address_state("https://contoh.id/"), "ok");
        assert_eq!(copy_title_address_state("file:///C:/a.html"), "ok");
        assert_eq!(copy_title_address_state(HOME_URL), "home");
        assert_eq!(copy_title_address_state("about:blank"), "invalid");
        assert_eq!(copy_title_address_state("data:text/html,halo"), "invalid");
        assert_eq!(copy_title_address_state("javascript:alert(1)"), "invalid");
    }
    #[test]
    fn salin_alamat_bersih_buang_pelacak_saja() {
        // tanpa parameter: disalin apa adanya, tanpa '?'
        // tambahan, fragment rute dipertahankan persis
        assert_eq!(
            clean_address("https://contoh.id/artikel#/bab/2"),
            Some(("https://contoh.id/artikel#/bab/2".to_string(), 0))
        );
        // pelacak dikenal dibuang di host mana pun, parameter
        // lain + urutan dipertahankan, fragment tetap
        assert_eq!(
            clean_address(
                "https://contoh.id/a?utm_source=x&id=7&fbclid=abc&gclid=d&msclkid=e&mc_eid=f&igshid=g&utm_medium=sosial#komentar"
            ),
            Some(("https://contoh.id/a?id=7#komentar".to_string(), 7))
        );
        // semua parameter pelacak habis: tidak menyisakan '?'
        assert_eq!(
            clean_address("https://contoh.id/a?utm_campaign=promo&fbclid=abc"),
            Some(("https://contoh.id/a".to_string(), 2))
        );
        assert_eq!(
            clean_address("https://contoh.id/a?utm_campaign=promo#atas"),
            Some(("https://contoh.id/a#atas".to_string(), 1))
        );
        // nama pelacak huruf besar tetap dikenali
        assert_eq!(
            clean_address("https://contoh.id/a?UTM_SOURCE=x&Fbclid=y&b=1"),
            Some(("https://contoh.id/a?b=1".to_string(), 2))
        );
        // parameter kosong, tanpa '=', berulang, dan segmen
        // kosong dipertahankan persis; hanya pelacak yang pergi
        assert_eq!(
            clean_address("https://contoh.id/a?b=&c&b=2&&utm_term=x&d="),
            Some(("https://contoh.id/a?b=&c&b=2&&d=".to_string(), 1))
        );
        // encoding persen/plus mentah tidak di-decode-encode
        // ulang, termasuk '=' di dalam nilai dan nama ter-encode
        assert_eq!(
            clean_address("https://contoh.id/cari?q=kopi+susu%20gula&next=%2Fa%3Fb%3Dc&utm_source=x"),
            Some((
                "https://contoh.id/cari?q=kopi+susu%20gula&next=%2Fa%3Fb%3Dc".to_string(),
                1
            ))
        );
        // nama ter-encode persen dikenali sesudah decode
        // tepat satu kali khusus nama (urd, hermod)
        assert_eq!(
            clean_address("https://contoh.id/a?utm%5Fsource=x&b=1"),
            Some(("https://contoh.id/a?b=1".to_string(), 1))
        );
        // '?' dan '&' di dalam fragment rute SPA bukan query
        assert_eq!(
            clean_address("https://contoh.id/app#/rute?utm_source=x&b=1"),
            Some(("https://contoh.id/app#/rute?utm_source=x&b=1".to_string(), 0))
        );
    }
    #[test]
    fn salin_alamat_bersih_daftar_pelacak_diperluas() {
        // nama persis khas vendor (freya) dibuang semua host
        assert_eq!(
            clean_address(
                "https://contoh.id/a?dclid=1&twclid=2&yclid=3&ttclid=4&li_fat_id=5&mc_cid=6&gad_source=7&srsltid=8&mkt_tok=9&vero_id=10&wickedid=11&rb_clickid=12&pk_campaign=13&pk_kwd=14&id=7"
            ),
            Some(("https://contoh.id/a?id=7".to_string(), 14))
        );
        // hsa_/matomo_/piwik_ hanya sufiks vendor dikenal
        // (sif); di luar daftar itu dipertahankan
        assert_eq!(
            clean_address(
                "https://contoh.id/a?hsa_acc=1&hsa_cam=2&hsa_grp=3&hsa_ad=4&hsa_src=5&hsa_tgt=6&hsa_kw=7&hsa_mt=8&hsa_net=9&hsa_ver=10&matomo_campaign=11&matomo_kwd=12&matomo_source=13&matomo_medium=14&matomo_content=15&piwik_campaign=16&piwik_kwd=17&b=1"
            ),
            Some(("https://contoh.id/a?b=1".to_string(), 17))
        );
        // pk_ bukan awalan bebas; nama mirip/berisiko
        // fungsional dipertahankan persis (sif, freya, hermod)
        for url in [
            "https://contoh.id/a?pk_id=1&pk_token=2&pk_user=3",
            "https://contoh.id/a?hsa_custom=1&matomo_custom=2&piwik_custom=3&hsa=4&xhsa_acc=5",
            "https://contoh.id/a?_ga=1&_gl=2&igsh=3&s_cid=4&id=5&ref=6&si=7&feature=8",
            "https://contoh.id/a?utm_=1&utm=2",
        ] {
            assert_eq!(
                clean_address(url),
                Some((url.to_string(), 0)),
                "{url}"
            );
        }
        // pengulangan pelacak semua dibuang, termasuk nilai
        // kosong dan tanpa '='; tanpa '?' menggantung
        assert_eq!(
            clean_address("https://contoh.id/a?gclid=&gclid&gclid=x&dclid=y"),
            Some(("https://contoh.id/a".to_string(), 4))
        );
        // huruf besar/kecil nama tidak menghalangi (hermod)
        assert_eq!(
            clean_address("https://contoh.id/a?PK_CAMPAIGN=1&Hsa_Cam=2&b=3"),
            Some(("https://contoh.id/a?b=3".to_string(), 2))
        );
    }
    #[test]
    fn salin_alamat_bersih_decode_nama_satu_kali() {
        // decode persen tepat satu kali khusus nama, tidak
        // peka huruf; nilai/segmen sisa mentah persis (urd)
        assert_eq!(
            clean_address("https://contoh.id/a?UTM%5FSOURCE=x&b=%2F%3F"),
            Some(("https://contoh.id/a?b=%2F%3F".to_string(), 1))
        );
        assert_eq!(
            clean_address("https://contoh.id/a?hsa%5Fcam=x&matomo%5Fkwd=y&b=1"),
            Some(("https://contoh.id/a?b=1".to_string(), 2))
        );
        // nama ter-decode diawali pelacak + '=' ikut dibuang
        assert_eq!(
            clean_address("https://contoh.id/a?dclid%3Dabc&b=1"),
            Some(("https://contoh.id/a?b=1".to_string(), 1))
        );
        assert_eq!(
            clean_address("https://contoh.id/a?dclid%3D=abc&b=1"),
            Some(("https://contoh.id/a?b=1".to_string(), 1))
        );
        // decode ganda dilarang dan persen tidak valid utuh
        for url in [
            "https://contoh.id/a?utm%255Fsource=x&b=1",
            "https://contoh.id/a?utm%zzsource=x&b=1",
            "https://contoh.id/a?utm%5=x&b=1",
        ] {
            assert_eq!(
                clean_address(url),
                Some((url.to_string(), 0)),
                "{url}"
            );
        }
        // pelacak di awal/tengah/akhir query, segmen kosong
        // dan parameter lain berulang/kosong/tanpa '=' utuh
        assert_eq!(
            clean_address("https://contoh.id/a?utm_source=x&&b=&c&b=2&fbclid=y"),
            Some(("https://contoh.id/a?&b=&c&b=2".to_string(), 2))
        );
    }
    #[test]
    fn salin_alamat_bersih_fragment_query_like_saja() {
        // fragment query-like dibersihkan kunci pelacaknya
        // saja, urutan/encoding sisa persis (surtur)
        assert_eq!(
            clean_address("https://contoh.id/a#utm_source=x"),
            Some(("https://contoh.id/a".to_string(), 1))
        );
        assert_eq!(
            clean_address("https://contoh.id/a#utm_source=x&bagian=2"),
            Some(("https://contoh.id/a#bagian=2".to_string(), 1))
        );
        assert_eq!(
            clean_address("https://contoh.id/a?b=1#dclid=x&bagian=a%26b%3Dc"),
            Some(("https://contoh.id/a?b=1#bagian=a%26b%3Dc".to_string(), 1))
        );
        // query dan fragment query-like dibersihkan bersama,
        // jumlah dibuang dijumlahkan
        assert_eq!(
            clean_address("https://contoh.id/a?utm_source=x&id=7#fbclid=y&bagian=2"),
            Some(("https://contoh.id/a?id=7#bagian=2".to_string(), 2))
        );
        // fragment biasa, rute SPA, dan malformed utuh persis
        for url in [
            "https://contoh.id/a#bagian=2",
            "https://contoh.id/a#komentar",
            "https://contoh.id/app#/rute?utm_source=x",
            "https://contoh.id/app#/rute?bagian=2&utm_source=x",
            "https://contoh.id/app#rute?utm_source=x",
            "https://contoh.id/a#bab/2",
            "https://contoh.id/a#=utm_source",
        ] {
            assert_eq!(
                clean_address(url),
                Some((url.to_string(), 0)),
                "{url}"
            );
        }
    }
    #[test]
    fn salin_alamat_bersih_si_feature_hanya_host_dikenal() {
        // host video/sosial dikenal (termasuk subdomain dan
        // port/userinfo): si/feature dibuang, v dipertahankan
        assert_eq!(
            clean_address("https://www.youtube.com/watch?v=abc&si=xyz&feature=share"),
            Some(("https://www.youtube.com/watch?v=abc".to_string(), 2))
        );
        assert_eq!(
            clean_address("https://youtu.be/abc?si=xyz"),
            Some(("https://youtu.be/abc".to_string(), 1))
        );
        assert_eq!(
            // Salinan bersih membuang seluruh userinfo.
            clean_address("https://user@music.youtube.com:8443/watch?v=abc&si=xyz"),
            Some(("https://music.youtube.com:8443/watch?v=abc".to_string(), 1))
        );
        // host biasa: si/feature bisa isi sah, dipertahankan
        assert_eq!(
            clean_address("https://contoh.id/a?si=kelas&feature=baru"),
            Some(("https://contoh.id/a?si=kelas&feature=baru".to_string(), 0))
        );
        // host mirip tapi bukan subdomain dikenal: dipertahankan
        assert_eq!(
            clean_address("https://youtube.com.evil.example/watch?si=xyz"),
            Some(("https://youtube.com.evil.example/watch?si=xyz".to_string(), 0))
        );
        assert_eq!(
            clean_address("https://notyoutube.com/watch?si=xyz"),
            Some(("https://notyoutube.com/watch?si=xyz".to_string(), 0))
        );
    }
    #[test]
    fn salin_alamat_bersih_hanya_http_https() {
        for url in [
            HOME_URL,
            "about:blank",
            "file:///C:/dokumen/a.html?utm_source=x",
            "data:text/html,halo",
            "blob:https://contoh.id/abc",
            "mailto:halo@contoh.id",
            "javascript:alert(1)",
            "https://",
            "https:///tanpa-host",
            "",
        ] {
            assert_eq!(clean_address(url), None, "{url}");
        }
        assert_eq!(clean_address_state("https://contoh.id/"), "ok");
        assert_eq!(clean_address_state("http://localhost:8080/x"), "ok");
        assert_eq!(clean_address_state(HOME_URL), "home");
        assert_eq!(clean_address_state("file:///C:/a.html"), "invalid");
        assert_eq!(clean_address_state("about:blank"), "invalid");
        // toast menyebut jumlah yang dibuang, dua bahasa
        assert!(clean_address_toast(0, false).contains("tidak ada"));
        assert!(clean_address_toast(3, false).contains('3'));
        assert!(clean_address_toast(1, true).contains("1 tracking parameter removed"));
        assert!(clean_address_toast(2, true).contains("2 tracking parameters removed"));
    }
    #[test]
    fn salin_tautan_markdown_judul_dan_alamat_bersih() {
        // bentuk dasar: pelacak dikenal dibuang lewat inti
        // clean_address yang sama, parameter fungsional,
        // urutan, dan fragment dipertahankan
        assert_eq!(
            markdown_link_text(
                "Artikel Contoh",
                "https://contoh.id/a?utm_source=x&id=7&fbclid=abc#komentar"
            ),
            Some("[Artikel Contoh](https://contoh.id/a?id=7#komentar)".to_string())
        );
        // si/feature hanya dibuang di host dikenal, sama
        // persis menu salin alamat bersih
        assert_eq!(
            markdown_link_text(
                "Video",
                "https://www.youtube.com/watch?v=abc&si=xyz&feature=share"
            ),
            Some("[Video](https://www.youtube.com/watch?v=abc)".to_string())
        );
        assert_eq!(
            markdown_link_text("Kelas", "https://contoh.id/a?si=kelas&feature=baru"),
            Some("[Kelas](https://contoh.id/a?si=kelas&feature=baru)".to_string())
        );
        // fragment berisi pola pelacak bukan query, utuh
        assert_eq!(
            markdown_link_text("Aplikasi", "https://contoh.id/app#/rute?utm_source=x&b=1"),
            Some("[Aplikasi](https://contoh.id/app#/rute?utm_source=x&b=1)".to_string())
        );
        // kredensial userinfo tidak ikut terbagikan
        assert_eq!(
            markdown_link_text(
                "Rahasia",
                "https://pengguna:sandi@contoh.id:8443/a?utm_source=x&b=1"
            ),
            Some("[Rahasia](https://contoh.id:8443/a?b=1)".to_string())
        );
    }
    #[test]
    fn salin_tautan_markdown_escape_judul() {
        // backslash dulu, lalu kurung siku (sif)
        assert_eq!(
            markdown_link_text("A [penting] \\ selesai", "https://contoh.id/"),
            Some("[A \\[penting\\] \\\\ selesai](https://contoh.id/)".to_string())
        );
        // baris baru, tab, dan kontrol diratakan jadi satu
        // spasi, spasi beruntun dirapatkan, ujung dipangkas
        assert_eq!(
            markdown_link_text("Baris\nsatu\t  dua\u{7}  ", "https://contoh.id/"),
            Some("[Baris satu dua](https://contoh.id/)".to_string())
        );
        // kurung biasa di judul tidak merusak teks tautan
        assert_eq!(
            markdown_link_text("Judul (edisi 2)", "https://contoh.id/"),
            Some("[Judul (edisi 2)](https://contoh.id/)".to_string())
        );
        // judul kosong/spasi/kontrol saja: nama host jadi
        // teks tautan, bukan [] kosong dan bukan alamat penuh
        for title in ["", "  \t \n ", "\u{7}\u{1b}"] {
            assert_eq!(
                markdown_link_text(title, "https://www.contoh.id/artikel?utm_source=x"),
                Some("[www.contoh.id](https://www.contoh.id/artikel)".to_string()),
                "{title:?}"
            );
        }
        // host IPv6 berkung siku ikut di-escape sebagai teks
        assert_eq!(
            markdown_link_text("", "http://[::1]:8080/x"),
            Some("[\\[::1\\]](http://[::1]:8080/x)".to_string())
        );
    }
    #[test]
    fn salin_tautan_markdown_escape_alamat() {
        // kurung di alamat: tujuan dibungkus <...> (freya)
        assert_eq!(
            markdown_link_text("Wiki", "https://contoh.id/wiki/Rust_(bahasa)"),
            Some("[Wiki](<https://contoh.id/wiki/Rust_(bahasa)>)".to_string())
        );
        // spasi di alamat: bentuk sudut, persen sah utuh
        assert_eq!(
            markdown_link_text("Cari", "https://contoh.id/cari kopi?q=a%20b&utm_source=x"),
            Some("[Cari](<https://contoh.id/cari kopi?q=a%20b>)".to_string())
        );
        // kurung sudut dan backslash di dalam bentuk sudut
        // di-escape, backslash lebih dulu
        assert_eq!(
            markdown_link_text("Aneh", "https://contoh.id/a<b>\\c)"),
            Some("[Aneh](<https://contoh.id/a\\<b\\>\\\\c)>)".to_string())
        );
        // alamat biasa tanpa karakter perusak: bentuk polos,
        // encoding persen tidak di-escape ulang
        assert_eq!(
            markdown_link_text("Persen", "https://contoh.id/a%20b?next=%2Fa%3Fb"),
            Some("[Persen](https://contoh.id/a%20b?next=%2Fa%3Fb)".to_string())
        );
    }
    #[test]
    fn salin_tautan_markdown_hanya_http_https() {
        // beranda, internal, dan skema berbahaya/sensitif
        // tidak menghasilkan teks, clipboard lama utuh (urd)
        for url in [
            HOME_URL,
            "about:blank",
            "file:///C:/dokumen/a.html",
            "data:text/html,halo",
            "blob:https://contoh.id/abc",
            "javascript:alert(1)",
            "mailto:halo@contoh.id",
            "https://",
            "https:///tanpa-host",
            "",
        ] {
            assert_eq!(markdown_link_text("Judul", url), None, "{url}");
        }
        assert_eq!(markdown_link_state("https://contoh.id/"), "ok");
        assert_eq!(markdown_link_state("http://localhost:8080/x"), "ok");
        assert_eq!(markdown_link_state(HOME_URL), "home");
        assert_eq!(markdown_link_state("file:///C:/a.html"), "invalid");
        assert_eq!(markdown_link_state("data:text/html,halo"), "invalid");
        assert_eq!(markdown_link_state("javascript:alert(1)"), "invalid");
        // label dan toast persis kontrak dua bahasa (forseti),
        // toast tidak memuat judul/alamat aslinya
        assert_eq!(markdown_link_label("ok", false), "Salin tautan Markdown bersih");
        assert_eq!(markdown_link_label("ok", true), "Copy clean Markdown link");
        assert!(markdown_link_label("home", false).contains("beranda"));
        assert!(markdown_link_label("invalid", true).contains("only web addresses"));
        assert_eq!(
            markdown_link_toast(true, false),
            "Judul dan alamat bersih tersalin sebagai Markdown"
        );
        assert_eq!(
            markdown_link_toast(true, true),
            "Title and clean address copied as Markdown"
        );
        assert_eq!(
            markdown_link_toast(false, false),
            "Alamat bersih tersalin sebagai Markdown"
        );
        assert!(markdown_link_failure_toast(false).contains("Gagal"));
        assert!(markdown_link_failure_toast(true).contains("Failed"));
    }
    #[test]
    fn salin_tautan_markdown_bersih_url_persis_salin_bersih() {
        // URL di dalam Markdown persis hasil menu salin
        // alamat bersih (clean_address yang sama): userinfo
        // dan parameter pelacak dibuang, parameter lain,
        // urutan, encoding, port, dan fragment dipertahankan
        for url in [
            "https://pengguna:sandi@contoh.id:8443/a?utm_source=x&id=7&fbclid=abc#komentar",
            "https://www.youtube.com/watch?v=abc&si=xyz&feature=share",
            "https://contoh.id/a?b=%2F%3F&utm_medium=x#utm_source=y&bagian=2",
            "http://localhost:8080/x?gclid=abc&kelas=7",
        ] {
            let (clean, _) = clean_address(url).unwrap();
            assert_eq!(
                markdown_link_text("Judul", url),
                Some(format!("[Judul]({clean})")),
                "{url}"
            );
        }
        // karakter pengarah bidi tersembunyi dibuang dan
        // kontrol/baris baru diratakan: judul tetap satu
        // baris dan tidak bisa menipu arah bacaan
        assert_eq!(
            markdown_link_text(
                "Judul\u{202e}jahat\u{2066}\nbaris\u{7}dua",
                "https://contoh.id/"
            ),
            Some("[Juduljahat baris dua](https://contoh.id/)".to_string())
        );
        // label menu menyebut bersih di kedua bahasa,
        // termasuk varian nonaktif beralasan
        assert_eq!(
            markdown_link_label("ok", false),
            "Salin tautan Markdown bersih"
        );
        assert_eq!(
            markdown_link_label("ok", true),
            "Copy clean Markdown link"
        );
        assert!(markdown_link_label("home", false)
            .starts_with("Salin tautan Markdown bersih ("));
        assert!(markdown_link_label("invalid", true)
            .starts_with("Copy clean Markdown link ("));
    }
    #[test]
    fn salin_semua_tautan_markdown_urutan_dan_duplikat() {
        fn tab<'a>(kind: &'a str, title: &'a str, url: &'a str) -> MarkdownTabRef<'a> {
            MarkdownTabRef { kind, title, url }
        }
        // urutan masukan adalah urutan tampil (tersemat di
        // posisinya, grup terlipat di posisi grupnya, tidur
        // dari memori); hasil persis urutan itu, alamat
        // sama dipertahankan semua tanpa dedupe (baldur)
        let tabs = [
            tab("normal", "Tersemat", "https://contoh.id/tersemat"),
            tab("normal", "Artikel", "https://contoh.id/a?id=7"),
            tab("normal", "Artikel salinan", "https://contoh.id/a?id=7"),
            tab("normal", "Artikel", "https://contoh.id/a?id=7"),
            tab("normal", "Tidur", "https://contoh.id/tidur"),
        ];
        let hasil = all_tabs_markdown_text(&tabs).unwrap();
        assert_eq!(hasil.copied, 5);
        assert_eq!(hasil.skipped, 0);
        assert_eq!(
            hasil.text,
            "- [Tersemat](https://contoh.id/tersemat)\n\
             - [Artikel](https://contoh.id/a?id=7)\n\
             - [Artikel salinan](https://contoh.id/a?id=7)\n\
             - [Artikel](https://contoh.id/a?id=7)\n\
             - [Tidur](https://contoh.id/tidur)"
        );
        // satu tab web: toast tanpa bagian dilewati, EN
        // bentuk tunggal (fengbo)
        assert_eq!(all_tabs_markdown_toast(1, 0, false), "1 tautan tersalin");
        assert_eq!(all_tabs_markdown_toast(1, 0, true), "1 link copied");
        assert_eq!(
            all_tabs_markdown_toast(12, 3, false),
            "12 tautan tersalin, 3 dilewati"
        );
        assert_eq!(
            all_tabs_markdown_toast(12, 3, true),
            "12 links copied, 3 skipped"
        );
        assert_eq!(all_tabs_markdown_toast(2, 0, true), "2 links copied");
    }
    #[test]
    fn salin_semua_tautan_markdown_privat_beranda_dilewati() {
        fn tab<'a>(kind: &'a str, title: &'a str, url: &'a str) -> MarkdownTabRef<'a> {
            MarkdownTabRef { kind, title, url }
        }
        // privat/sekali pakai/beranda/internal dilewati
        // seluruhnya dan hanya dihitung jumlahnya; judul
        // dan alamatnya tidak masuk teks (pangu)
        let tabs = [
            tab("normal", "Umum", "https://contoh.id/umum"),
            tab("private", "Judul Privat", "https://rahasia.id/privat"),
            tab("sekali-pakai", "Judul Sekali", "https://rahasia.id/sekali"),
            tab("normal", "Beranda", HOME_URL),
            tab("normal", "Berkas", "file:///C:/dokumen/a.html"),
            tab("normal", "Kosong", "about:blank"),
        ];
        let hasil = all_tabs_markdown_text(&tabs).unwrap();
        assert_eq!(hasil.copied, 1);
        assert_eq!(hasil.skipped, 5);
        assert_eq!(hasil.text, "- [Umum](https://contoh.id/umum)");
        assert!(!hasil.text.contains("rahasia"));
        assert!(!hasil.text.contains("Privat"));
        // semua dilewati: Err, tidak ada teks parsial, dan
        // toast jujur tanpa rincian kategori (pangu)
        let semua_privat = [
            tab("private", "A", "https://contoh.id/a"),
            tab("normal", "Beranda", HOME_URL),
        ];
        assert_eq!(
            all_tabs_markdown_text(&semua_privat).err(),
            Some(AllTabsMarkdownError::NoWebTabs { skipped: 2 })
        );
        assert_eq!(
            all_tabs_markdown_empty_toast(2, false),
            "Tidak ada tautan yang disalin, 2 tab dilewati"
        );
        assert_eq!(all_tabs_markdown_state(0), "empty");
        assert_eq!(
            all_tabs_markdown_label("empty", false),
            "Salin semua tautan tab sebagai Markdown (tidak ada tab web yang bisa disalin)"
        );
        assert_eq!(
            all_tabs_markdown_label("empty", true),
            "Copy all tab links as Markdown (no web tabs to copy)"
        );
        assert_eq!(
            all_tabs_markdown_label("ok", false),
            "Salin semua tautan tab sebagai Markdown"
        );
        assert_eq!(
            all_tabs_markdown_label("ok", true),
            "Copy all tab links as Markdown"
        );
        assert!(all_tabs_markdown_failure_toast(false).contains("Gagal"));
        assert!(all_tabs_markdown_failure_toast(true).contains("Failed"));
    }
    #[test]
    fn salin_semua_tautan_markdown_bersih_escape_judul_kosong() {
        fn tab<'a>(kind: &'a str, title: &'a str, url: &'a str) -> MarkdownTabRef<'a> {
            MarkdownTabRef { kind, title, url }
        }
        // alamat bersih inti yang sama dengan menu tunggal:
        // pelacak dibuang, userinfo dibuang, parameter
        // fungsional dan fragment dipertahankan (bastet);
        // escape judul sama; judul kosong memakai host
        let tabs = [
            tab(
                "normal",
                "A [penting] \\ selesai\nbaris",
                "https://pengguna:sandi@contoh.id/a?utm_source=x&id=7&fbclid=abc#komentar",
            ),
            tab("normal", "", "https://www.contoh.id/artikel?utm_medium=x"),
            tab("normal", "Wiki", "https://contoh.id/wiki/Rust_(bahasa)"),
        ];
        let hasil = all_tabs_markdown_text(&tabs).unwrap();
        assert_eq!(
            hasil.text,
            "- [A \\[penting\\] \\\\ selesai baris](https://contoh.id/a?id=7#komentar)\n\
             - [www.contoh.id](https://www.contoh.id/artikel)\n\
             - [Wiki](<https://contoh.id/wiki/Rust_(bahasa)>)"
        );
        // judul sangat panjang dipotong maks 160 char
        // termasuk … penanda potong (idun), lebih pendek
        // dari batas 300 menu salin tunggal
        let judul_panjang = "a".repeat(300);
        let tabs = [tab("normal", &judul_panjang, "https://contoh.id/")];
        let hasil = all_tabs_markdown_text(&tabs).unwrap();
        let teks_tautan = hasil
            .text
            .strip_prefix("- [")
            .and_then(|s| s.split("](").next())
            .unwrap();
        assert_eq!(teks_tautan.chars().count(), COPY_ALL_MARKDOWN_TITLE_MAX_CHARS);
        assert!(teks_tautan.ends_with('…'));
    }
    #[test]
    fn salin_semua_tautan_markdown_batas_200_dan_payload() {
        // tepat 200 tab web lolos, 201 ditolak utuh tanpa
        // teks parsial (idun); keadaan menu mengikuti
        let urls: Vec<String> = (0..201)
            .map(|i| format!("https://contoh.id/{i}"))
            .collect();
        let tabs: Vec<MarkdownTabRef> = urls
            .iter()
            .map(|url| MarkdownTabRef {
                kind: "normal",
                title: "Tab",
                url,
            })
            .collect();
        let hasil = all_tabs_markdown_text(&tabs[..200]).unwrap();
        assert_eq!(hasil.copied, 200);
        assert_eq!(hasil.text.lines().count(), 200);
        assert_eq!(all_tabs_markdown_state(200), "ok");
        assert_eq!(
            all_tabs_markdown_text(&tabs).err(),
            Some(AllTabsMarkdownError::TooManyTabs {
                eligible: 201,
                skipped: 0
            })
        );
        assert_eq!(all_tabs_markdown_state(201), "toomany");
        assert!(all_tabs_markdown_label("toomany", false).contains("maksimal 200"));
        assert!(all_tabs_markdown_label("toomany", true).contains("maximum 200"));
        let err = AllTabsMarkdownError::TooManyTabs {
            eligible: 201,
            skipped: 0,
        };
        assert!(all_tabs_markdown_limit_toast(&err, false).contains("tidak ada yang disalin"));
        // payload melewati 512 KiB walau tabnya di bawah
        // batas jumlah: ditolak utuh juga (idun)
        let urls_panjang: Vec<String> = (0..200)
            .map(|i| format!("https://contoh.id/{i}/{}", "x".repeat(3000)))
            .collect();
        let tabs_panjang: Vec<MarkdownTabRef> = urls_panjang
            .iter()
            .map(|url| MarkdownTabRef {
                kind: "normal",
                title: "Tab",
                url,
            })
            .collect();
        assert_eq!(
            all_tabs_markdown_text(&tabs_panjang).err(),
            Some(AllTabsMarkdownError::PayloadTooLarge {
                eligible: 200,
                skipped: 0
            })
        );
    }
    #[test]
    fn qr_alamat_bersih_sama_persis_salin_bersih() {
        // QR memakai daftar pelacak yang sama persis dengan
        // menu salin alamat bersih dan Markdown (forseti):
        // hasil dan jumlah dibuang identik buat alamat sama
        for url in [
            "https://contoh.id/a?utm_source=x&id=7&fbclid=a&gclid=b&msclkid=c&mc_eid=d&igshid=e&utm_medium=s#komentar",
            "https://contoh.id/a?dclid=1&twclid=2&ttclid=3&hsa_cam=4&matomo_kwd=5&piwik_kwd=6&pk_campaign=7&id=8",
            "https://www.youtube.com/watch?v=abc&si=xyz&feature=share",
            "https://contoh.id/a?utm%5Fsource=x&b=1#fbclid=y&bagian=2",
            "https://contoh.id/app#/rute?utm_source=x&b=1",
        ] {
            let (clean, _) = clean_address(url).unwrap();
            assert_eq!(qr_address(url), Some(clean), "{url}");
        }
        assert_eq!(
            qr_address(
                "https://contoh.id/a?utm_source=x&id=7&fbclid=a&mc_eid=d&igshid=e#komentar"
            ),
            Some("https://contoh.id/a?id=7#komentar".to_string())
        );
        // urutan, encoding mentah, nilai kosong, fragment rute
        assert_eq!(
            qr_address("https://contoh.id/cari?q=kopi+susu%20gula&b=&utm_term=x#/bab/2"),
            Some("https://contoh.id/cari?q=kopi+susu%20gula&b=#/bab/2".to_string())
        );
        // semua pelacak habis: tidak menyisakan '?' atau '#'
        assert_eq!(
            qr_address("https://contoh.id/a?utm_campaign=promo&fbclid=abc"),
            Some("https://contoh.id/a".to_string())
        );
        assert_eq!(
            qr_address("https://contoh.id/a#utm_source=x"),
            Some("https://contoh.id/a".to_string())
        );
        for url in [
            HOME_URL,
            "about:blank",
            "file:///C:/a.html",
            "data:text/html,halo",
            "blob:https://contoh.id/abc",
            "mailto:halo@contoh.id",
            "https://",
            "",
        ] {
            assert_eq!(qr_address(url), None, "{url}");
        }
    }
    #[test]
    fn qr_keadaan_menu_http_privat_dan_batas() {
        // http/https ok buat normal, privat, dan sekali pakai
        for kind in ["normal", "private", "sekali-pakai"] {
            assert_eq!(qr_menu_state("https://contoh.id/", kind), "ok", "{kind}");
            assert_eq!(qr_menu_state("http://localhost:8080/x", kind), "ok", "{kind}");
        }
        assert_eq!(qr_menu_state(HOME_URL, "normal"), "home");
        assert_eq!(qr_menu_state(HOME_URL, "private"), "home");
        for url in ["file:///C:/a.html", "about:blank", "data:text/html,x", "blob:https://contoh.id/a"] {
            assert_eq!(qr_menu_state(url, "normal"), "invalid", "{url}");
            assert_eq!(qr_menu_state(url, "private"), "invalid", "{url}");
        }
        // batas byte bentuk bersih: 666 muat versi 20-M,
        // 667-700 dan lewat 700 sama-sama terlalu panjang
        let pas = format!("https://contoh.id/{}", "a".repeat(666 - 18));
        assert_eq!(pas.len(), 666);
        assert_eq!(qr_menu_state(&pas, "normal"), "ok");
        let lebih = format!("https://contoh.id/{}", "a".repeat(667 - 18));
        assert_eq!(qr_menu_state(&lebih, "normal"), "toolong");
        let jauh = format!("https://contoh.id/{}", "a".repeat(701 - 18));
        assert_eq!(qr_menu_state(&jauh, "private"), "toolong");
        // pelacak yang dibuang tidak ikut menghitung batas
        let berpelacak = format!("{pas}?utm_source={}", "x".repeat(80));
        assert_eq!(qr_menu_state(&berpelacak, "normal"), "ok");
        // label persis kontrak dua bahasa + alasan nonaktif
        assert_eq!(
            qr_menu_label("ok", false),
            "Tampilkan kode QR alamat tab ini"
        );
        assert_eq!(
            qr_menu_label("ok", true),
            "Show QR code for this tab's address"
        );
        assert!(qr_menu_label("home", false).contains("beranda"));
        assert!(qr_menu_label("toolong", true).contains("too long"));
        assert!(qr_menu_label("invalid", false).contains("hanya alamat web"));
        assert!(qr_panel_warning(false).contains("memindai"));
        assert!(qr_panel_warning(true).contains("scan"));
        assert!(qr_failure_toast(true, false).contains("terlalu panjang"));
    }
    #[test]
    fn qr_encoder_vektor_dikenal_dan_struktur() {
        // vektor matriks penuh yang sudah dicek silang ke
        // encoder QR independen dan ter-decode balik persis;
        // di-encode sebagai byte mentah karena alamat QR
        // sekarang dibersihkan sama persis salin bersih
        // (si di host video ikut dibuang, forseti)
        let (clean, _) =
            qr_encode_address("https://www.youtube.com/watch?v=abc&si=xyz")
                .expect("alamat sah");
        assert_eq!(clean, "https://www.youtube.com/watch?v=abc");
        let code = qr_encode_bytes(b"https://www.youtube.com/watch?v=abc&si=xyz")
            .expect("byte sah");
        assert_eq!(code.version, 3);
        assert_eq!(code.size, 29);
        let expected = [
            "11111110100001011110001111111",
            "10000010001100100001001000001",
            "10111010001010100111101011101",
            "10111010110011111001001011101",
            "10111010100000110110001011101",
            "10000010101011101101001000001",
            "11111110101010101010101111111",
            "00000000110000101111000000000",
            "10001011100110100101111111001",
            "10101101010100011000011111111",
            "00000111010010111010010110001",
            "11011100011100101111101011011",
            "10111010101010000100110000010",
            "01101101001000011010101011111",
            "00001010010010010100100011101",
            "10001101011010011110100000011",
            "01011110100000000101110100010",
            "10110000000010011000011111011",
            "00111010101000010110001010101",
            "00000000110110110101001000011",
            "11101110001010011101111111001",
            "00000000101100010011100010001",
            "11111110110011011001101011101",
            "10000010010110000111100010010",
            "10111010110111101101111111001",
            "10111010011001111110110100001",
            "10111010010011010101000001111",
            "10000010001001100101101011011",
            "11111110111011011110100110010",
        ];
        for (y, row) in expected.iter().enumerate() {
            for (x, c) in row.chars().enumerate() {
                assert_eq!(code.is_dark(x, y), c == '1', "modul ({x},{y})");
            }
        }
        // finder pattern tiga sudut + separator terang
        for (ox, oy) in [(0, 0), (code.size - 7, 0), (0, code.size - 7)] {
            assert!(code.is_dark(ox, oy));
            assert!(code.is_dark(ox + 3, oy + 3));
            assert!(!code.is_dark(ox + 1, oy + 1));
            assert!(code.is_dark(ox + 6, oy + 6));
        }
        assert!(!code.is_dark(7, 0));
        assert!(!code.is_dark(0, 7));
        // timing bergantian dan modul gelap tetap
        assert!(code.is_dark(8, 6));
        assert!(!code.is_dark(9, 6));
        assert!(code.is_dark(6, 8));
        assert!(code.is_dark(8, code.size - 8));
        // bit format salinan pertama: sesudah ditopeng balik
        // 0x5412, dua bit atas level M (00) dan BCH-nya sah
        let positions = [
            (8, 0), (8, 1), (8, 2), (8, 3), (8, 4), (8, 5), (8, 7), (8, 8),
            (7, 8), (5, 8), (4, 8), (3, 8), (2, 8), (1, 8), (0, 8),
        ];
        let mut format = 0usize;
        for (i, (x, y)) in positions.iter().enumerate() {
            if code.is_dark(*x, *y) {
                format |= 1 << i;
            }
        }
        let unmasked = format ^ 0x5412;
        assert_eq!(unmasked >> 13, 0, "indikator level M");
        let mut rem = unmasked;
        for i in (10..15).rev() {
            if (rem >> i) & 1 != 0 {
                rem ^= 0x537 << (i - 10);
            }
        }
        assert_eq!(rem, 0, "BCH bit format");
        // salinan format kedua sama persis isinya
        let second = [
            (code.size - 1, 8), (code.size - 2, 8), (code.size - 3, 8),
            (code.size - 4, 8), (code.size - 5, 8), (code.size - 6, 8),
            (code.size - 7, 8), (code.size - 8, 8), (8, code.size - 7),
            (8, code.size - 6), (8, code.size - 5), (8, code.size - 4),
            (8, code.size - 3), (8, code.size - 2), (8, code.size - 1),
        ];
        for (i, (x, y)) in second.iter().enumerate() {
            assert_eq!(code.is_dark(*x, *y), (format >> i) & 1 != 0, "format2 bit {i}");
        }
    }
    #[test]
    fn qr_encoder_batas_versi_dan_utf8() {
        // versi terkecil yang muat, mode byte
        assert_eq!(qr_encode_bytes(&[b'a'; 14]).map(|c| c.version), Some(1));
        assert_eq!(qr_encode_bytes(&[b'a'; 15]).map(|c| c.version), Some(2));
        assert_eq!(qr_encode_bytes(b"HELLO WORLD").map(|c| c.size), Some(21));
        // batas atas: 666 byte versi 20, 667/700/701 ditolak
        let maks = qr_encode_bytes(&vec![b'x'; 666]).expect("666 muat");
        assert_eq!(maks.version, QR_MAX_VERSION);
        assert_eq!(maks.size, 97);
        assert_eq!(qr_encode_bytes(&vec![b'x'; 667]), None);
        assert_eq!(qr_encode_bytes(&vec![b'x'; QR_ADDRESS_MAX_BYTES]), None);
        assert_eq!(qr_encode_bytes(&vec![b'x'; QR_ADDRESS_MAX_BYTES + 1]), None);
        // UTF-8 dihitung byte, bukan char: é dua byte
        let url = format!("https://contoh.id/{}", "é".repeat(324));
        assert_eq!(url.len(), 18 + 648);
        assert!(qr_encode_address(&url).is_some());
        let url_lebih = format!("https://contoh.id/{}", "é".repeat(325));
        assert_eq!(qr_encode_address(&url_lebih), None);
        // alignment versi 7 di pusat (22,22) dan info versi
        let v7 = qr_encode_bytes(&vec![b'y'; 110]).expect("versi 7");
        assert_eq!(v7.version, 7);
        assert!(v7.is_dark(22, 22));
        assert!(!v7.is_dark(21, 22));
        assert!(v7.is_dark(20, 22));
    }
    #[test]
    fn salin_judul_dibersihkan_tanpa_mengubah_alamat() {
        // baris baru/tab/kontrol diratakan jadi satu spasi,
        // jadi judul tidak bisa menyisipkan baris alamat palsu
        assert_eq!(
            copy_title_address_text(
                "Judul\r\nhttps://palsu.example/\t\u{0007}  akhir",
                "https://contoh.id/asli"
            ),
            Some("Judul https://palsu.example/ akhir\nhttps://contoh.id/asli".to_string())
        );
        // pengarah teks tersembunyi dibuang, spasi ujung dipangkas
        assert_eq!(clean_copy_title("  \u{202e}abc\u{2066} def\u{200f}  "), "abc def");
        // emoji (termasuk gabungan ZWJ) dan teks RTL dipertahankan
        assert_eq!(
            copy_title_address_text("Keluarga 👨‍👩‍👧 مرحبا بالعالم 🎉", "https://contoh.id/"),
            Some("Keluarga 👨‍👩‍👧 مرحبا بالعالم 🎉\nhttps://contoh.id/".to_string())
        );
        // judul sangat panjang dipotong ke batas char dengan
        // tanda … jujur; alamat tetap utuh persis
        let long_title = "a".repeat(400);
        let text = copy_title_address_text(&long_title, "https://contoh.id/a?token=x#y")
            .expect("alamat sah");
        let (title_line, address_line) = text.split_once('\n').expect("dua baris");
        assert_eq!(title_line.chars().count(), COPY_TITLE_MAX_CHARS);
        assert!(title_line.ends_with('…'));
        assert_eq!(address_line, "https://contoh.id/a?token=x#y");
        // tepat di batas tidak dipotong dan tanpa …
        let exact = "b".repeat(COPY_TITLE_MAX_CHARS);
        assert_eq!(clean_copy_title(&exact), exact);
    }
    #[test]
    fn lompat_kata_editor_teks() {
        let t: Vec<char> = "foo bar baz".chars().collect();
        assert_eq!(word_jump_target(&t, 11, false), 8);
        assert_eq!(word_jump_target(&t, 8, false), 4);
        assert_eq!(word_jump_target(&t, 5, false), 4);
        assert_eq!(word_jump_target(&t, 0, false), 0);
        assert_eq!(word_jump_target(&t, 0, true), 4);
        assert_eq!(word_jump_target(&t, 5, true), 8);
        assert_eq!(word_jump_target(&t, 11, true), 11);
        // URL: pemisah dilewati, mendarat di awal kata
        let u: Vec<char> = "https://example.com/path".chars().collect();
        assert_eq!(word_jump_target(&u, 0, true), 8);
        assert_eq!(word_jump_target(&u, 24, false), 20);
        assert_eq!(word_jump_target(&u, 20, false), 16);
        // caret di luar rentang dijepit, teks kosong aman
        assert_eq!(word_jump_target(&t, 99, false), 8);
        assert_eq!(word_jump_target(&[], 0, true), 0);
        assert_eq!(word_jump_target(&[], 3, false), 0);
    }
    #[test]
    fn konversi_utf16_indeks_char() {
        let t: Vec<char> = "aé😀b".chars().collect();
        assert_eq!(utf16_offset_for_char(&t, 0), 0);
        assert_eq!(utf16_offset_for_char(&t, 2), 2);
        assert_eq!(utf16_offset_for_char(&t, 3), 4);
        assert_eq!(utf16_offset_for_char(&t, 4), 5);
        assert_eq!(char_index_for_utf16(&t, 0), 0);
        assert_eq!(char_index_for_utf16(&t, 2), 2);
        // offset di tengah pasangan surrogate -> char itu
        assert_eq!(char_index_for_utf16(&t, 3), 3);
        assert_eq!(char_index_for_utf16(&t, 5), 4);
        assert_eq!(char_index_for_utf16(&t, 99), 4);
    }

    #[test]
    fn saran_alamat_kosong_dan_spasi_tidak_ada() {
        let bm = [("Example", "https://example.com")];
        let hist = [("Example", "https://example.com", 10)];
        assert!(address_suggestions("", &bm, &hist, 8).is_empty());
        assert!(address_suggestions("   ", &bm, &hist, 8).is_empty());
        assert!(address_suggestions("\t ", &bm, &hist, 8).is_empty());
        // satu karakter bukan spasi sudah mulai menyarankan
        assert_eq!(address_suggestions("e", &bm, &hist, 8).len(), 1);
        assert!(address_suggestions("e", &bm, &hist, 0).is_empty());
    }

    #[test]
    fn saran_alamat_urutan_bookmark_lalu_peringkat() {
        // Bookmark selalu mendahului riwayat, walau peringkat
        // riwayat lebih bagus; di dalam kelompok: awalan host
        // > host mengandung > awalan judul > judul mengandung
        // > path mengandung.
        let bm = [
            ("Judul Biasa", "https://lain.example/rust"),
            ("Rust Lang", "https://www.rust-lang.org"),
        ];
        let hist = [
            ("Path Saja", "https://situs.example/belajar-rust", 50),
            ("Belajar Rust", "https://belajar.example", 40),
            ("Rust Book", "https://doc.example", 30),
            ("Komunitas", "https://forum-rust.example", 20),
            ("Buku", "https://rust.example", 10),
        ];
        let out = address_suggestions("rust", &bm, &hist, 8);
        let urls: Vec<&str> = out.iter().map(|s| s.url.as_str()).collect();
        assert_eq!(
            urls,
            [
                // bookmark: awalan host (www ditoleransi), lalu path
                "https://www.rust-lang.org",
                "https://lain.example/rust",
                // riwayat: awalan host, host mengandung, awalan
                // judul, judul mengandung, path mengandung
                "https://rust.example",
                "https://forum-rust.example",
                "https://doc.example",
                "https://belajar.example",
                "https://situs.example/belajar-rust",
            ]
        );
        assert!(out[0].bookmarked && out[1].bookmarked);
        assert!(out[2..].iter().all(|s| !s.bookmarked));
    }

    #[test]
    fn saran_alamat_riwayat_seri_terbaru_dulu() {
        let hist = [
            ("Lama", "https://sama.example/lama", 10),
            ("Baru", "https://sama.example/baru", 99),
            ("Tengah", "https://sama.example/tengah", 50),
        ];
        let out = address_suggestions("sama", &[], &hist, 8);
        let titles: Vec<&str> = out.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Baru", "Tengah", "Lama"]);
        // at_unix sama: entri tersimpan paling akhir (terbaru) dulu
        let hist = [
            ("Dulu", "https://sama.example/dulu", 10),
            ("Kemudian", "https://sama.example/kemudian", 10),
        ];
        let out = address_suggestions("sama", &[], &hist, 8);
        assert_eq!(out[0].title, "Kemudian");
    }

    #[test]
    fn saran_alamat_dedupe_bookmark_menang_garis_miring_ekor() {
        let bm = [("Tersimpan", "https://Example.com")];
        let hist = [
            ("Kunjungan", "https://example.com/", 99),
            ("Kunjungan Lagi", "https://example.com", 100),
        ];
        let out = address_suggestions("example", &bm, &hist, 8);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].title, "Tersimpan");
        assert_eq!(out[0].url, "https://Example.com");
        assert!(out[0].bookmarked);
        // path beda huruf besar/kecil bukan duplikat
        let hist = [
            ("A", "https://example.com/Halaman", 1),
            ("B", "https://example.com/halaman", 2),
        ];
        assert_eq!(address_suggestions("example", &[], &hist, 8).len(), 2);
    }

    #[test]
    fn saran_alamat_maks_delapan_sesudah_dedupe() {
        let bm: Vec<(String, String)> = (0..6)
            .map(|i| (format!("Situs {i}"), format!("https://situs{i}.example")))
            .collect();
        let hist: Vec<(String, String, u64)> = (0..10)
            .map(|i| {
                (
                    format!("Situs H{i}"),
                    format!("https://situs-h{i}.example"),
                    i as u64,
                )
            })
            .collect();
        let bm_ref: Vec<(&str, &str)> =
            bm.iter().map(|(t, u)| (t.as_str(), u.as_str())).collect();
        let hist_ref: Vec<(&str, &str, u64)> =
            hist.iter().map(|(t, u, a)| (t.as_str(), u.as_str(), *a)).collect();
        let out = address_suggestions("situs", &bm_ref, &hist_ref, MAX_ADDRESS_SUGGESTIONS);
        assert_eq!(out.len(), 8);
        // 6 bookmark dulu, sisa 2 riwayat terbaru
        assert!(out[..6].iter().all(|s| s.bookmarked));
        assert_eq!(out[6].url, "https://situs-h9.example");
        assert_eq!(out[7].url, "https://situs-h8.example");
    }

    #[test]
    fn saran_alamat_batas_pindai_bookmark_dan_riwayat() {
        // Bookmark ke-1.001 tidak dipindai
        let mut bm: Vec<(String, String)> = (0..MAX_SUGGESTION_BOOKMARK_SCAN)
            .map(|i| (format!("Lain {i}"), format!("https://lain{i}.example")))
            .collect();
        bm.push(("Target".into(), "https://target.example".into()));
        let bm_ref: Vec<(&str, &str)> =
            bm.iter().map(|(t, u)| (t.as_str(), u.as_str())).collect();
        assert!(address_suggestions("target", &bm_ref, &[], 8).is_empty());
        // Riwayat: hanya 2.000 terbaru dipindai, yang paling
        // lama (satu-satunya cocok) tidak ikut
        let mut hist: Vec<(String, String, u64)> =
            vec![("Target".into(), "https://target.example".into(), 0)];
        hist.extend((0..MAX_SUGGESTION_HISTORY_SCAN).map(|i| {
            (
                format!("Lain {i}"),
                format!("https://lain{i}.example"),
                (i + 1) as u64,
            )
        }));
        let hist_ref: Vec<(&str, &str, u64)> =
            hist.iter().map(|(t, u, a)| (t.as_str(), u.as_str(), *a)).collect();
        assert!(address_suggestions("target", &[], &hist_ref, 8).is_empty());
        // entri terbaru tetap ketemu
        let out = address_suggestions("lain1999", &[], &hist_ref, 8);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].url, "https://lain1999.example");
    }

    #[test]
    fn saran_alamat_skema_dan_judul_kosong() {
        // skema yang diketik dan www ditoleransi; skema di URL
        // tidak ikut dicocokkan ("h" bukan semua https)
        let bm = [("", "https://www.example.com"), ("Lain", "https://lain.test")];
        let out = address_suggestions("https://exa", &bm, &[], 8);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].title, "www.example.com");
        assert!(address_suggestions("https", &bm, &[], 8).is_empty());
        // ketikan host+path utuh cocok lewat peringkat url
        let bm = [("Halaman", "https://example.com/halaman")];
        assert_eq!(address_suggestions("example.com/ha", &bm, &[], 8).len(), 1);
        assert_eq!(
            address_suggestions("https://example.com/ha", &bm, &[], 8).len(),
            1
        );
        // entri bukan http/https tidak disarankan
        let hist = [
            ("Berkas", "file:///C:/contoh.html", 3),
            ("Skrip", "javascript:contoh()", 2),
            ("Dalam", "hampa://beranda", 1),
        ];
        assert!(address_suggestions("contoh", &[], &hist, 8).is_empty());
        assert!(address_suggestions("beranda", &[], &hist, 8).is_empty());
    }

    fn png_header(w: u32, h: u32) -> Vec<u8> {
        let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
        v.extend_from_slice(&13u32.to_be_bytes());
        v.extend_from_slice(b"IHDR");
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&h.to_be_bytes());
        v.extend_from_slice(&[8, 6, 0, 0, 0]);
        v
    }

    #[test]
    fn favicon_validasi_magic_ukuran_dimensi() {
        assert_eq!(validate_favicon_bytes(&png_header(16, 16)), Some(FaviconFormat::Png));
        assert_eq!(validate_favicon_bytes(&png_header(256, 256)), Some(FaviconFormat::Png));
        // dimensi sumber di atas 256 ditolak
        assert_eq!(validate_favicon_bytes(&png_header(257, 16)), None);
        assert_eq!(validate_favicon_bytes(&png_header(16, 0)), None);
        // format lain ditolak dari magic-nya
        for bad in [
            &b"<svg xmlns='x'></svg>"[..],
            b"GIF89a....",
            b"RIFF....WEBP",
            b"\xff\xd8\xff\xe0jpeg",
            b"<html>404</html>",
            b"\x00\x00\x02\x00kursor",
            b"",
            b"\x89PNG",
        ] {
            assert_eq!(validate_favicon_bytes(bad), None, "{bad:?}");
        }
        // hard cap 64 KiB
        let mut big = png_header(16, 16);
        big.resize(FAVICON_MAX_BYTES, 0);
        assert_eq!(validate_favicon_bytes(&big), Some(FaviconFormat::Png));
        big.push(0);
        assert_eq!(validate_favicon_bytes(&big), None);
        // IHDR rusak
        let mut rusak = png_header(16, 16);
        rusak[12] = b'X';
        assert_eq!(validate_favicon_bytes(&rusak), None);
    }

    #[test]
    fn favicon_ico_entri_png_terbaik() {
        let kecil = png_header(16, 16);
        let besar = png_header(64, 64);
        let mut ico = vec![0, 0, 1, 0, 2, 0];
        let off1 = 6 + 32;
        let off2 = off1 + kecil.len();
        for (dim, size, off) in [(16u8, kecil.len(), off1), (64, besar.len(), off2)] {
            ico.extend_from_slice(&[dim, dim, 0, 0, 1, 0, 32, 0]);
            ico.extend_from_slice(&(size as u32).to_le_bytes());
            ico.extend_from_slice(&(off as u32).to_le_bytes());
        }
        ico.extend_from_slice(&kecil);
        ico.extend_from_slice(&besar);
        assert_eq!(validate_favicon_bytes(&ico), Some(FaviconFormat::Ico));
        assert_eq!(favicon_ico_png_entry(&ico), Some(&besar[..]));
        // ICO entri BMP saja tidak diterima
        let mut bmp = vec![0, 0, 1, 0, 1, 0, 16, 16, 0, 0, 1, 0, 32, 0];
        bmp.extend_from_slice(&4u32.to_le_bytes());
        bmp.extend_from_slice(&22u32.to_le_bytes());
        bmp.extend_from_slice(&[40, 0, 0, 0]);
        assert_eq!(validate_favicon_bytes(&bmp), None);
        // offset di luar berkas tidak panik
        let mut liar = ico.clone();
        liar[6 + 12] = 0xff;
        liar[6 + 16 + 12] = 0xff;
        assert_eq!(validate_favicon_bytes(&liar), None);
    }

    #[test]
    fn favicon_cache_lru_dan_kunci_profil() {
        let px = |v: u8| std::sync::Arc::new([v; FAVICON_SIZE * FAVICON_SIZE * 4]);
        let mut cache = FaviconCache::default();
        assert!(cache.is_empty());
        for i in 0..FAVICON_CACHE_MAX {
            cache.put(favicon_cache_key("Utama", &format!("https://s{i}.test")), px(1));
        }
        assert_eq!(cache.len(), FAVICON_CACHE_MAX);
        // sentuh yang tertua: dia jadi paling baru
        assert!(cache.get(&favicon_cache_key("Utama", "https://s0.test")).is_some());
        cache.put(favicon_cache_key("Utama", "https://baru.test"), px(2));
        assert_eq!(cache.len(), FAVICON_CACHE_MAX);
        assert!(cache.get(&favicon_cache_key("Utama", "https://s0.test")).is_some());
        assert!(cache.get(&favicon_cache_key("Utama", "https://s1.test")).is_none());
        // profil lain tidak membaca entri profil ini
        assert!(cache.get(&favicon_cache_key("Kerja", "https://s0.test")).is_none());
        // put kunci sama mengganti, bukan menggandakan
        cache.put(favicon_cache_key("Utama", "https://s0.test"), px(3));
        assert_eq!(cache.len(), FAVICON_CACHE_MAX);
        assert_eq!(cache.get(&favicon_cache_key("Utama", "https://s0.test")).unwrap()[0], 3);
        cache.clear();
        assert!(cache.is_empty());
    }

    #[test]
    fn favicon_saran_origin_ternormalisasi_dan_partisi_profil() {
        let px = |v: u8| std::sync::Arc::new([v; FAVICON_SIZE * FAVICON_SIZE * 4]);
        // port efektif eksplisit: bawaan ditulis, non-bawaan tetap
        assert_eq!(
            favicon_origin_key("https://A.Test/halaman?x=1").as_deref(),
            Some("https://a.test:443")
        );
        assert_eq!(
            favicon_origin_key("https://a.test:443/").as_deref(),
            Some("https://a.test:443")
        );
        assert_eq!(
            favicon_origin_key("http://a.test").as_deref(),
            Some("http://a.test:80")
        );
        assert_eq!(
            favicon_origin_key("https://a.test:8443/x").as_deref(),
            Some("https://a.test:8443")
        );
        assert_eq!(
            favicon_origin_key("https://[2001:DB8::1]/x").as_deref(),
            Some("https://[2001:db8::1]:443")
        );
        assert_eq!(
            favicon_origin_key("http://[::1]:8080/x").as_deref(),
            Some("http://[::1]:8080")
        );
        assert_eq!(favicon_origin_key(HOME_URL), None);
        assert_eq!(favicon_origin_key("javascript:alert(1)"), None);
        assert_eq!(favicon_origin_key("https://"), None);

        let mut cache = FaviconCache::default();
        // tab normal menyimpan dari origin site_origin (tanpa
        // port bawaan); saran membaca dari URL penuh berport
        // bawaan eksplisit: harus ketemu entri yang sama.
        cache.put(favicon_cache_key("Utama", "https://a.test"), px(7));
        assert_eq!(
            suggestion_favicon(&cache, "Utama", "https://a.test:443/halaman")
                .map(|p| p[0]),
            Some(7)
        );
        // skema/port beda dan profil lain tidak ikut terbaca
        assert!(suggestion_favicon(&cache, "Utama", "http://a.test/").is_none());
        assert!(suggestion_favicon(&cache, "Utama", "https://a.test:8443/").is_none());
        assert!(suggestion_favicon(&cache, "Kerja", "https://a.test/").is_none());
        // belum dibuka sesi ini / bukan http(s): penanda netral
        assert!(suggestion_favicon(&cache, "Utama", "https://belum.test/").is_none());
        assert!(suggestion_favicon(&cache, "Utama", HOME_URL).is_none());

        // peek saran tidak menyentuh LRU: entri tertua yang
        // cuma disarankan tetap yang pertama terbuang.
        let mut cache = FaviconCache::default();
        for i in 0..FAVICON_CACHE_MAX {
            cache.put(favicon_cache_key("Utama", &format!("https://s{i}.test")), px(1));
        }
        assert!(suggestion_favicon(&cache, "Utama", "https://s0.test/").is_some());
        cache.put(favicon_cache_key("Utama", "https://baru.test"), px(2));
        assert!(suggestion_favicon(&cache, "Utama", "https://s0.test/").is_none());
        assert!(suggestion_favicon(&cache, "Utama", "https://s1.test/").is_some());
    }

    #[test]
    fn favicon_navigasi_dan_hasil_basi() {
        // origin sama dipertahankan, beda dibersihkan
        assert_eq!(
            favicon_nav_action(Some("https://a.test"), "https://a.test/lain"),
            FaviconNav::Keep
        );
        assert_eq!(
            favicon_nav_action(Some("https://a.test"), "https://b.test/"),
            FaviconNav::Clear
        );
        assert_eq!(favicon_nav_action(Some("https://a.test"), HOME_URL), FaviconNav::Clear);
        assert_eq!(favicon_nav_action(None, "https://a.test/"), FaviconNav::Clear);
        // token lama sesudah watermark navigasi = basi, walau
        // origin-nya cocok lagi (A -> B -> A)
        assert!(favicon_result_current(10, 5, "https://a.test", "https://a.test/x"));
        assert!(!favicon_result_current(5, 5, "https://a.test", "https://a.test/x"));
        assert!(!favicon_result_current(10, 5, "https://a.test", "https://b.test/x"));
        assert!(!favicon_result_current(10, 5, "https://a.test", HOME_URL));
    }

    #[test]
    fn favicon_penanda_netral_dan_downscale() {
        assert_eq!(neutral_favicon_letter("Judul", "https://www.contoh.test/x"), 'C');
        assert_eq!(neutral_favicon_letter("berita pagi", HOME_URL), 'B');
        assert_eq!(neutral_favicon_letter("", ""), 'H');
        // 32x32 merah pekat (BGRA) jadi 16x16 merah pekat
        let mut src = vec![0u8; 32 * 32 * 4];
        for p in src.chunks_exact_mut(4) {
            p.copy_from_slice(&[0, 0, 255, 255]);
        }
        let out = downscale_bgra_to_16(&src, 32, 32, 32 * 4).unwrap();
        assert!(out.chunks_exact(4).all(|p| p == [0, 0, 255, 255]));
        // setengah transparan: premultiplied, alfa ikut rata-rata
        let mut src = vec![0u8; 16 * 16 * 4];
        for p in src.chunks_exact_mut(4) {
            p.copy_from_slice(&[255, 255, 255, 128]);
        }
        let out = downscale_bgra_to_16(&src, 16, 16, 16 * 4).unwrap();
        assert_eq!(&out[0..4], &[128, 128, 128, 128]);
        // sumber kecil 1x1 memenuhi semua piksel
        let out = downscale_bgra_to_16(&[10, 20, 30, 255], 1, 1, 4).unwrap();
        assert!(out.chunks_exact(4).all(|p| p == [10, 20, 30, 255]));
        // stride berpadding dan stride negatif
        let mut padded = vec![0u8; 16 * (16 * 4 + 8)];
        for y in 0..16 {
            for x in 0..16 {
                let at = y * (16 * 4 + 8) + x * 4;
                padded[at..at + 4].copy_from_slice(&[0, 255, 0, 255]);
            }
        }
        let out = downscale_bgra_to_16(&padded, 16, 16, 16 * 4 + 8).unwrap();
        assert!(out.chunks_exact(4).all(|p| p == [0, 255, 0, 255]));
        // masukan tidak sah
        assert!(downscale_bgra_to_16(&src, 0, 16, 64).is_none());
        assert!(downscale_bgra_to_16(&src, 257, 16, 64).is_none());
        assert!(downscale_bgra_to_16(&[0; 8], 16, 16, 64).is_none());
        assert!(downscale_bgra_to_16(&src, 16, 16, 10).is_none());
    }

    #[test]
    fn unduhan_persen_dan_format_byte() {
        // total diketahui: persen utuh dijepit 0..=100
        assert_eq!(download_percent(0, 100), Some(0));
        assert_eq!(download_percent(50, 200), Some(25));
        assert_eq!(download_percent(1, 3), Some(33));
        assert_eq!(download_percent(200, 200), Some(100));
        assert_eq!(download_percent(300, 200), Some(100));
        assert_eq!(download_percent(-5, 200), Some(0));
        assert_eq!(download_percent(i64::MAX, i64::MAX), Some(100));
        // total tidak diketahui: tidak ada persen karangan
        assert_eq!(download_percent(500, 0), None);
        assert_eq!(download_percent(500, -1), None);
        assert_eq!(download_percent(0, 0), None);
        // format byte ringkas
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(-1), "0 B");
        assert_eq!(format_bytes(1024), "1 KB");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(1024 * 1024), "1 MB");
        assert_eq!(format_bytes(5 * 1024 * 1024 / 2), "2.5 MB");
        assert_eq!(format_bytes(1024 * 1024 * 1024), "1 GB");
        assert_eq!(format_bytes(3 * 1024 * 1024 * 1024 * 1024), "3 TB");
        // tepi pembulatan tidak tampil 1024.0 / x.0
        assert_eq!(format_bytes(1024 * 1024 - 1), "1 MB");
        assert_eq!(format_bytes(2000), "2 KB");
    }

    #[test]
    fn unduhan_kecepatan_eta_dan_format() {
        let mb = 1024 * 1024;
        // sampel pertama: masih menghitung, dwibahasa
        let mut speed = DownloadSpeed::default();
        speed.observe("jalan", 0, 0);
        assert_eq!(speed.bps(), None);
        assert_eq!(
            download_speed_label(&speed, "jalan", 0, 10 * mb, 0, false),
            "menghitung kecepatan…"
        );
        assert_eq!(
            download_speed_label(&speed, "jalan", 0, 10 * mb, 0, true),
            "calculating speed…"
        );
        // 1,5 MB dalam 1 detik, sisa 200 detik: label ringkas
        speed.observe("jalan", 3 * mb / 2, 1000);
        let total = 201 * 3 * mb / 2;
        assert_eq!(
            download_speed_label(&speed, "jalan", 3 * mb / 2, total, 1000, false),
            "1,5 MB/s · ETA 03:20"
        );
        assert_eq!(
            download_speed_label(&speed, "jalan", 3 * mb / 2, total, 1000, true),
            "1.5 MB/s · ETA 03:20"
        );
        assert!(download_speed_label(&speed, "jalan", 3 * mb / 2, total, 1000, false)
            .chars()
            .count()
            <= 36);
        // EWMA alpha 0,3: laju 1 lalu 2 MB/s jadi 1,3 MB/s
        let mut ewma = DownloadSpeed::default();
        ewma.observe("jalan", 0, 0);
        ewma.observe("jalan", mb, 1000);
        ewma.observe("jalan", 3 * mb, 2000);
        assert!((ewma.bps().unwrap() - 1.3 * mb as f64).abs() < 1.0);
        // sampel lebih rapat dari 500 ms diabaikan, delta
        // byte-nya ikut sampel yang diterima berikutnya
        let mut rapat = DownloadSpeed::default();
        rapat.observe("jalan", 0, 0);
        rapat.observe("jalan", mb / 2, 400);
        assert_eq!(rapat.bps(), None);
        rapat.observe("jalan", mb, 1000);
        assert!((rapat.bps().unwrap() - mb as f64).abs() < 1.0);
        // jeda mereset: label kosong (label jeda yang tampil),
        // lanjut mulai garis dasar baru tanpa lonjakan
        speed.observe("jeda", 3 * mb / 2, 2000);
        assert_eq!(speed.bps(), None);
        assert_eq!(
            download_speed_label(&speed, "jeda", 3 * mb / 2, total, 2000, false),
            ""
        );
        speed.observe("jalan", 3 * mb / 2, 60_000);
        assert_eq!(speed.bps(), None);
        speed.observe("jalan", 3 * mb / 2 + mb / 2, 61_000);
        assert!((speed.bps().unwrap() - 0.5 * mb as f64).abs() < 1.0);
        // terminal dan state asing tidak punya segmen
        for state in ["selesai", "gagal", "dibatalkan", ""] {
            assert_eq!(
                download_speed_label(&speed, state, mb, total, 61_000, false),
                ""
            );
        }
        // celah sampel lebih dari jendela 5 detik: hitung ulang
        let mut celah = DownloadSpeed::default();
        celah.observe("jalan", 0, 0);
        celah.observe("jalan", mb, 1000);
        celah.observe("jalan", 50 * mb, 20_000);
        assert_eq!(celah.bps(), None);
        // byte mundur: garis dasar baru, bukan kecepatan negatif
        let mut mundur = DownloadSpeed::default();
        mundur.observe("jalan", 10 * mb, 0);
        mundur.observe("jalan", mb, 1000);
        assert_eq!(mundur.bps(), None);
        // ETA disembunyikan: total tidak diketahui, sudah
        // penuh, dan kemajuan byte sudah basi (macet)
        let mut macet = DownloadSpeed::default();
        macet.observe("jalan", 0, 0);
        macet.observe("jalan", mb, 1000);
        assert_eq!(download_eta_secs(&macet, mb, 0, 1000), None);
        assert_eq!(download_eta_secs(&macet, mb, mb, 1000), None);
        assert_eq!(download_eta_secs(&macet, mb, 11 * mb, 1000), Some(10));
        for t in [2000, 3000, 4000, 5000] {
            macet.observe("jalan", mb, t);
        }
        assert_eq!(download_eta_secs(&macet, mb, 11 * mb, 5000), None);
        assert!(!download_speed_label(&macet, "jalan", mb, 11 * mb, 5000, false)
            .contains("ETA"));
        // format kecepatan dan ETA
        assert_eq!(format_download_speed(0.0, false), "0 B/s");
        assert_eq!(format_download_speed(-5.0, true), "0 B/s");
        assert_eq!(format_download_speed(f64::NAN, true), "0 B/s");
        assert_eq!(format_download_speed(512.0, false), "512 B/s");
        assert_eq!(format_download_speed(1536.0, false), "1,5 KB/s");
        assert_eq!(format_download_speed(1536.0, true), "1.5 KB/s");
        assert_eq!(format_download_speed(mb as f64, false), "1 MB/s");
        assert_eq!(format_download_eta(0), "00:00");
        assert_eq!(format_download_eta(200), "03:20");
        assert_eq!(format_download_eta(3723), "1:02:03");
    }

    #[test]
    fn cari_tab_token_case_dan_kosong_semua() {
        let tabs = [
            ("Berita Pagi", "https://contoh.test/berita"),
            ("Resep Rendang", "https://dapur.test/rendang"),
            ("Tab baru", HOME_URL),
        ];
        // kosong/spasi saja: semua, urutan strip
        assert_eq!(filter_open_tabs(&tabs, "", 50).indices, vec![0, 1, 2]);
        assert_eq!(filter_open_tabs(&tabs, "   ", 50).indices, vec![0, 1, 2]);
        // token tidak peka huruf, boleh judul + alamat
        assert_eq!(filter_open_tabs(&tabs, "BERITA", 50).indices, vec![0]);
        assert_eq!(filter_open_tabs(&tabs, "berita contoh", 50).indices, vec![0]);
        assert_eq!(filter_open_tabs(&tabs, "rendang DAPUR", 50).indices, vec![1]);
        assert_eq!(filter_open_tabs(&tabs, "beranda", 50).indices, vec![2]);
        // semua token wajib cocok; tidak cocok = kosong
        assert!(filter_open_tabs(&tabs, "berita dapur", 50).indices.is_empty());
        assert!(filter_open_tabs(&tabs, "tidakada", 50).indices.is_empty());
        assert!(filter_open_tabs(&[], "berita", 50).indices.is_empty());
    }

    #[test]
    fn cari_tab_maks_judul_sama_dan_kueri_panjang() {
        // judul sama tampil dua-duanya, dibedakan alamat
        let tabs = [
            ("Sama", "https://satu.test/"),
            ("Sama", "https://dua.test/"),
            ("Lain", "https://tiga.test/"),
        ];
        assert_eq!(filter_open_tabs(&tabs, "sama", 50).indices, vec![0, 1]);
        assert_eq!(filter_open_tabs(&tabs, "sama dua", 50).indices, vec![1]);
        // batas hasil dipotong sesudah saring, urutan tetap
        let banyak: Vec<(String, String)> = (0..60)
            .map(|i| (format!("Tab {i}"), format!("https://situs{i}.test/")))
            .collect();
        let refs: Vec<(&str, &str)> =
            banyak.iter().map(|(t, u)| (t.as_str(), u.as_str())).collect();
        let out = filter_open_tabs(&refs, "tab", MAX_TAB_SEARCH_RESULTS);
        assert_eq!(out.indices.len(), 50);
        assert_eq!(out.indices[0], 0);
        assert_eq!(out.indices[49], 49);
        // total jujur walau tampilan dipotong batas
        assert_eq!(out.total, 60);
        assert_eq!(filter_open_tabs(&refs, "", 3).indices, vec![0, 1, 2]);
        assert_eq!(filter_open_tabs(&refs, "", 3).total, 60);
        assert!(filter_open_tabs(&refs, "tab", 0).indices.is_empty());
        assert_eq!(filter_open_tabs(&refs, "tab", 0).total, 60);
        // kueri lewat 128 karakter: ekornya tidak dipakai,
        // jadi token sesudah batas tidak menggagalkan cocok
        let panjang = format!("{} tidakada", "a".repeat(128));
        let tabs = [("Judul", &format!("https://{}.test/", "a".repeat(128)))];
        let refs: Vec<(&str, &str)> =
            tabs.iter().map(|(t, u)| (*t, u.as_str())).collect();
        assert_eq!(filter_open_tabs(&refs, &panjang, 50).indices, vec![0]);
    }

    #[test]
    fn cari_tab_isolasi_sejenis_saja() {
        // normal hanya normal (beranda normal ikut di main),
        // privat hanya privat, sekali pakai hanya sekali pakai
        assert!(tab_search_includes("normal", "normal"));
        assert!(!tab_search_includes("normal", "private"));
        assert!(!tab_search_includes("normal", "sekali-pakai"));
        assert!(tab_search_includes("private", "private"));
        assert!(!tab_search_includes("private", "normal"));
        assert!(!tab_search_includes("private", "sekali-pakai"));
        assert!(tab_search_includes("sekali-pakai", "sekali-pakai"));
        assert!(!tab_search_includes("sekali-pakai", "normal"));
        assert!(!tab_search_includes("sekali-pakai", "private"));
        assert!(!tab_search_includes("asing", "asing"));
        assert!(!tab_search_includes("", ""));
    }

    #[test]
    fn cari_tab_diakritik_judul_kosong_dan_duplikat_persis() {
        let tabs = [
            ("Café Pagi", "https://kopi.test/menu"),
            ("", "https://dapur.test/resep/rendang"),
            ("Sama", "https://sama.test/"),
            ("Sama", "https://sama.test/"),
        ];
        // diakritik dilipat dua arah, kapital diabaikan
        assert_eq!(filter_open_tabs(&tabs, "cafe", 50).indices, vec![0]);
        assert_eq!(filter_open_tabs(&tabs, "CAFÉ kopi", 50).indices, vec![0]);
        // judul kosong ketemu lewat host+path tampilannya
        assert_eq!(
            filter_open_tabs(&tabs, "dapur.test/resep", 50).indices,
            vec![1]
        );
        assert_eq!(filter_open_tabs(&tabs, "rendang", 50).indices, vec![1]);
        // duplikat judul+alamat persis: baris terpisah dua-duanya
        let dup = filter_open_tabs(&tabs, "sama", 50);
        assert_eq!(dup.indices, vec![2, 3]);
        assert_eq!(dup.total, 2);
        // urutan hasil urutan tab tampil, bukan relevansi
        assert_eq!(
            filter_open_tabs(&tabs, "test", 50).indices,
            vec![0, 1, 2, 3]
        );
    }

    #[test]
    fn cari_tab_label_hitung_dan_sorotan_panah() {
        assert_eq!(tab_search_count_label(3, 12, false), "3 dari 12 tab");
        assert_eq!(tab_search_count_label(3, 12, true), "3 of 12 tabs");
        assert_eq!(tab_search_count_label(0, 1, false), "0 dari 1 tab");
        assert_eq!(
            tab_search_count_label(1234, 5678, false),
            "1.234 dari 5.678 tab"
        );
        // panah memutar, tanpa sorotan bawah=pertama atas=terakhir
        assert_eq!(tab_search_highlight_move(None, 3, true), Some(0));
        assert_eq!(tab_search_highlight_move(None, 3, false), Some(2));
        assert_eq!(tab_search_highlight_move(Some(0), 3, true), Some(1));
        assert_eq!(tab_search_highlight_move(Some(2), 3, true), Some(0));
        assert_eq!(tab_search_highlight_move(Some(0), 3, false), Some(2));
        assert_eq!(tab_search_highlight_move(Some(2), 3, false), Some(1));
        assert_eq!(tab_search_highlight_move(Some(0), 1, true), Some(0));
        assert_eq!(tab_search_highlight_move(None, 0, true), None);
        assert_eq!(tab_search_highlight_move(Some(0), 0, false), None);
    }

    #[test]
    fn cari_tab_sorotan_terikat_id_bukan_baris() {
        // daftar bergeser: id yang disorot tetap tab yang sama
        assert_eq!(tab_search_highlight_row(&[10, 20, 30], Some(20)), Some(1));
        assert_eq!(tab_search_highlight_row(&[30, 10, 20], Some(20)), Some(2));
        assert_eq!(tab_search_highlight_row(&[20], Some(20)), Some(0));
        // id hilang (tab ditutup/tidak lagi cocok): hasil pertama
        assert_eq!(tab_search_highlight_row(&[10, 30], Some(20)), Some(0));
        assert_eq!(tab_search_highlight_row(&[10, 30], None), Some(0));
        assert_eq!(tab_search_highlight_row(&[], Some(20)), None);
        assert_eq!(tab_search_highlight_row(&[], None), None);
    }

    #[test]
    fn unduhan_keputusan_klik_dan_induk_folder() {
        assert_eq!(download_click_action("jalan", false), DownloadClick::Pause);
        assert_eq!(download_click_action("jalan", true), DownloadClick::Pause);
        assert_eq!(download_click_action("jeda", true), DownloadClick::Resume);
        // jeda yang tidak bisa dilanjutkan tidak membuka apa pun
        assert_eq!(download_click_action("jeda", false), DownloadClick::Nothing);
        assert_eq!(download_click_action("selesai", false), DownloadClick::OpenFolder);
        assert_eq!(download_click_action("gagal", true), DownloadClick::Nothing);
        // dibatalkan terminal: baris utama tidak membuka apa pun
        assert_eq!(download_click_action("dibatalkan", true), DownloadClick::Nothing);
        assert_eq!(download_click_action("", true), DownloadClick::Nothing);
        assert_eq!(download_click_action("asing", true), DownloadClick::Nothing);
        // anak langsung folder unduhan saja, huruf/pemisah bebas
        let dir = "C:\\Users\\A\\Downloads";
        assert!(download_parent_is("C:\\Users\\A\\Downloads\\file.zip", dir));
        assert!(download_parent_is("c:/users/a/downloads/file.zip", dir));
        assert!(download_parent_is("C:\\Users\\A\\Downloads\\file.zip", "C:\\Users\\A\\Downloads\\"));
        // subfolder, folder lain, dan .. ditolak
        assert!(!download_parent_is("C:\\Users\\A\\Downloads\\sub\\file.zip", dir));
        assert!(!download_parent_is("C:\\Users\\A\\Documents\\file.zip", dir));
        assert!(!download_parent_is("C:\\Users\\A\\Downloads\\..", dir));
        assert!(!download_parent_is("file.zip", dir));
        assert!(!download_parent_is("C:\\Users\\A\\Downloads\\file.zip", ""));
    }

    #[test]
    fn unduhan_hapus_entri_terminal_saja() {
        assert!(download_terminal("selesai"));
        assert!(download_terminal("gagal"));
        assert!(download_terminal("dibatalkan"));
        assert!(!download_terminal("jalan"));
        assert!(!download_terminal("jeda"));
        assert!(!download_terminal(""));
        assert!(download_cancelable("jalan"));
        assert!(download_cancelable("jeda"));
        assert!(!download_cancelable("selesai"));
        assert!(!download_cancelable("gagal"));
        assert!(!download_cancelable("dibatalkan"));
        assert!(!download_cancelable(""));
        // baris: bersihkan(0) jalan(1)+batalkan(2)
        // selesai(3)+buka berkas(4)+buka folder(5)+hapus(6)
        // gagal(7)+coba lagi(8)+hapus(9)
        // dibatalkan(10)+coba lagi(11)+hapus(12)
        let states = ["jalan", "selesai", "gagal", "dibatalkan"];
        assert_eq!(download_panel_row(0, &states), Some(DownloadPanelRow::Clear));
        assert_eq!(download_panel_row(1, &states), Some(DownloadPanelRow::Main(0)));
        assert_eq!(download_panel_row(2, &states), Some(DownloadPanelRow::Cancel(0)));
        assert_eq!(download_panel_row(3, &states), Some(DownloadPanelRow::Main(1)));
        assert_eq!(download_panel_row(4, &states), Some(DownloadPanelRow::OpenFile(1)));
        assert_eq!(download_panel_row(5, &states), Some(DownloadPanelRow::OpenFolder(1)));
        assert_eq!(download_panel_row(6, &states), Some(DownloadPanelRow::Delete(1)));
        assert_eq!(download_panel_row(7, &states), Some(DownloadPanelRow::Main(2)));
        assert_eq!(download_panel_row(8, &states), Some(DownloadPanelRow::Retry(2)));
        assert_eq!(download_panel_row(9, &states), Some(DownloadPanelRow::Delete(2)));
        assert_eq!(download_panel_row(10, &states), Some(DownloadPanelRow::Main(3)));
        assert_eq!(download_panel_row(11, &states), Some(DownloadPanelRow::Retry(3)));
        assert_eq!(download_panel_row(12, &states), Some(DownloadPanelRow::Delete(3)));
        assert_eq!(download_panel_row(13, &states), None);
        assert_eq!(download_panel_row(0, &[]), None);
        // semua berjalan/jeda: tidak ada baris bersihkan,
        // tiap entri baris utama + baris batalkan
        let aktif = ["jalan", "jeda"];
        assert_eq!(download_panel_row(0, &aktif), Some(DownloadPanelRow::Main(0)));
        assert_eq!(download_panel_row(1, &aktif), Some(DownloadPanelRow::Cancel(0)));
        assert_eq!(download_panel_row(2, &aktif), Some(DownloadPanelRow::Main(1)));
        assert_eq!(download_panel_row(3, &aktif), Some(DownloadPanelRow::Cancel(1)));
        assert_eq!(download_panel_row(4, &aktif), None);
        // hanya dibatalkan: bersihkan + utama + coba lagi
        // + hapus, tanpa baris batalkan
        let batal = ["dibatalkan"];
        assert_eq!(download_panel_row(0, &batal), Some(DownloadPanelRow::Clear));
        assert_eq!(download_panel_row(1, &batal), Some(DownloadPanelRow::Main(0)));
        assert_eq!(download_panel_row(2, &batal), Some(DownloadPanelRow::Retry(0)));
        assert_eq!(download_panel_row(3, &batal), Some(DownloadPanelRow::Delete(0)));
        assert_eq!(download_panel_row(4, &batal), None);
        // identitas persis: duplikat nama/path beda url
        let entries = [
            ("a.zip", "C:/D/a.zip", "selesai", "https://x/1"),
            ("a.zip", "C:/D/a.zip", "selesai", "https://x/2"),
            ("b.zip", "C:/D/b.zip", "jalan", "https://x/3"),
        ];
        assert_eq!(download_delete_target(&entries, 1, entries[1]), Some(1));
        // bergeser: kunci tunggal ketemu di posisi baru
        assert_eq!(
            download_delete_target(&entries, 0, ("b.zip", "C:/D/b.zip", "gagal", "https://x/3")),
            None
        );
        // berjalan tidak pernah target hapus
        assert_eq!(download_delete_target(&entries, 2, entries[2]), None);
        // duplikat persis bergeser ditolak, tidak ditebak
        let dup = [entries[0], entries[0]];
        assert_eq!(download_delete_target(&dup, 5, entries[0]), None);
        assert_eq!(download_delete_target(&dup, 0, entries[0]), Some(0));
        // target hilang: tidak melakukan apa-apa
        assert_eq!(
            download_delete_target(&entries, 0, ("c.zip", "C:/D/c.zip", "selesai", "https://x/9")),
            None
        );
        // dibatalkan boleh dihapus dari daftar seperti
        // selesai/gagal
        let batal_entries = [("z.zip", "C:/D/z.zip", "dibatalkan", "https://x/7")];
        assert_eq!(
            download_delete_target(&batal_entries, 0, batal_entries[0]),
            Some(0)
        );
    }

    #[test]
    fn unduhan_buka_berkas_folder_keputusan_dan_target() {
        // hanya selesai yang boleh dibuka
        assert!(download_openable("selesai"));
        for state in ["jalan", "jeda", "gagal", "dibatalkan", "", "asing"] {
            assert!(!download_openable(state), "{state}");
        }
        // buka berkas: biasa langsung, berisiko konfirmasi
        // dulu, hilang tidak membuka apa pun
        assert_eq!(
            download_open_file_decision("selesai", true, false, false),
            DownloadOpenFile::Open
        );
        assert_eq!(
            download_open_file_decision("selesai", true, true, false),
            DownloadOpenFile::ConfirmRisky
        );
        assert_eq!(
            download_open_file_decision("selesai", true, true, true),
            DownloadOpenFile::Open
        );
        assert_eq!(
            download_open_file_decision("selesai", false, false, false),
            DownloadOpenFile::Missing
        );
        // hilang menang atas konfirmasi: tidak ada yang
        // dipersenjatai buat berkas yang tidak ada
        assert_eq!(
            download_open_file_decision("selesai", false, true, true),
            DownloadOpenFile::Missing
        );
        for state in ["jalan", "jeda", "gagal", "dibatalkan", "asing"] {
            assert_eq!(
                download_open_file_decision(state, true, false, true),
                DownloadOpenFile::Nothing,
                "{state}"
            );
            assert_eq!(
                download_open_folder_decision(state, true, true),
                DownloadOpenFolder::Nothing,
                "{state}"
            );
        }
        // buka folder: berkas ada terpilih, berkas hilang
        // folder saja, folder hilang gagal jujur
        assert_eq!(
            download_open_folder_decision("selesai", true, true),
            DownloadOpenFolder::SelectFile
        );
        assert_eq!(
            download_open_folder_decision("selesai", false, true),
            DownloadOpenFolder::FolderOnly
        );
        assert_eq!(
            download_open_folder_decision("selesai", false, false),
            DownloadOpenFolder::FolderMissing
        );
        assert_eq!(
            download_open_folder_decision("selesai", true, false),
            DownloadOpenFolder::FolderMissing
        );
        // target kunci persis selesai saja, duplikat
        // bergeser ditolak
        let entries = [
            ("a.pdf", "C:/D/a.pdf", "selesai", "https://x/1"),
            ("a.pdf", "C:/D/a.pdf", "selesai", "https://x/2"),
            ("b.pdf", "C:/D/b.pdf", "gagal", "https://x/3"),
        ];
        assert_eq!(download_open_target(&entries, 1, entries[1]), Some(1));
        assert_eq!(download_open_target(&entries, 2, entries[2]), None);
        let dup = [entries[0], entries[0]];
        assert_eq!(download_open_target(&dup, 5, entries[0]), None);
        assert_eq!(download_open_target(&dup, 0, entries[0]), Some(0));
        assert_eq!(
            download_open_target(&entries, 0, ("c.pdf", "C:/D/c.pdf", "selesai", "https://x/9")),
            None
        );
        // pesan hilang dwibahasa tanpa mengarang penyebab
        assert_eq!(
            download_missing_file_label(false),
            "Berkas unduhan tidak ditemukan di lokasi tercatat."
        );
        assert_eq!(
            download_missing_file_label(true),
            "Downloaded file not found at its recorded location."
        );
        assert_eq!(
            download_missing_folder_label(false),
            "Folder unduhan tidak ditemukan di lokasi tercatat."
        );
        assert_eq!(
            download_missing_folder_label(true),
            "Download folder not found at its recorded location."
        );
        // argumen select satu argv terstruktur, spasi dan
        // koma di path utuh di dalamnya
        assert_eq!(
            download_explorer_select_arg("C:\\Users\\A B\\Downloads\\a, b.pdf"),
            "/select,C:\\Users\\A B\\Downloads\\a, b.pdf"
        );
        // kunci klik dobel: dalam jendela aktif, sesudahnya
        // tidak
        assert!(download_open_lock_active(0));
        assert!(download_open_lock_active(DOWNLOAD_OPEN_LOCK_MS - 1));
        assert!(!download_open_lock_active(DOWNLOAD_OPEN_LOCK_MS));
        assert!(!download_open_lock_active(DOWNLOAD_OPEN_LOCK_MS + 5_000));
    }

    #[test]
    fn unduhan_berkas_berisiko_konfirmasi_dulu() {
        for name in [
            "setup.exe",
            "SETUP.EXE",
            "paket.msi",
            "jalan.bat",
            "jalan.cmd",
            "skrip.ps1",
            "skrip.vbs",
            "skrip.js",
            "arsip.jar",
            "layar.scr",
            "perintah.com",
            "daftar.reg",
            "pintasan.lnk",
            "tautan.url",
            "citra.iso",
            "citra.img",
            "halaman.html",
            "gambar.svg",
            "dokumen.docm",
            "lembar.xlsm",
            "presentasi.pptm",
            // ekstensi ganda: yang terakhir menentukan
            "laporan.pdf.exe",
            // titik/spasi ujung dibuang Windows
            "jahat.exe.",
            "jahat.exe ",
            // alternate data stream dan karakter kontrol
            "biasa.txt:jahat",
            "biasa\u{7}.txt",
        ] {
            assert!(download_file_risky(name), "{name}");
        }
        for name in [
            "laporan.pdf",
            "foto.png",
            "lagu.mp3",
            "video.mp4",
            "arsip.zip",
            "dokumen.docx",
            "lembar.xlsx",
            "catatan.txt",
            "jahat.exe.pdf",
            "tanpa-ekstensi",
            ".gitignore",
            "",
        ] {
            assert!(!download_file_risky(name), "{name}");
        }
    }

    #[test]
    fn unduhan_batalkan_target_aktif_kunci_persis() {
        // campuran jalan/jeda/selesai/gagal/dibatalkan,
        // duplikat nama/path beda url
        let entries = [
            ("a.zip", "C:/D/a.zip", "jalan", "https://x/1"),
            ("a.zip", "C:/D/a.zip", "jeda", "https://x/2"),
            ("b.zip", "C:/D/b.zip", "selesai", "https://x/3"),
            ("c.zip", "C:/D/c.zip", "gagal", "https://x/4"),
            ("d.zip", "C:/D/d.zip", "dibatalkan", "https://x/5"),
        ];
        // jalan dan jeda tepat entri berkunci persis
        assert_eq!(download_cancel_target(&entries, 0, entries[0]), Some(0));
        assert_eq!(download_cancel_target(&entries, 1, entries[1]), Some(1));
        // bergeser: kunci tunggal ketemu di posisi baru,
        // bukan penghuni indeks lama
        assert_eq!(download_cancel_target(&entries, 4, entries[0]), Some(0));
        assert_eq!(download_cancel_target(&entries, 0, entries[1]), Some(1));
        // terminal tidak pernah target batal, termasuk
        // yang baru selesai sesudah dipersenjatai
        assert_eq!(download_cancel_target(&entries, 2, entries[2]), None);
        assert_eq!(download_cancel_target(&entries, 3, entries[3]), None);
        assert_eq!(download_cancel_target(&entries, 4, entries[4]), None);
        assert_eq!(
            download_cancel_target(
                &[("a.zip", "C:/D/a.zip", "selesai", "https://x/1")],
                0,
                entries[0]
            ),
            None
        );
        // state berubah jalan -> jeda: kunci lama tidak
        // mengenai entri itu, klik berikutnya mempersenjatai
        // ulang dari keadaan segar
        assert_eq!(
            download_cancel_target(
                &[("a.zip", "C:/D/a.zip", "jeda", "https://x/1")],
                0,
                entries[0]
            ),
            None
        );
        // duplikat persis bergeser ditolak, tidak ditebak;
        // indeks render yang masih persis tetap sah
        let dup = [entries[0], entries[0]];
        assert_eq!(download_cancel_target(&dup, 5, entries[0]), None);
        assert_eq!(download_cancel_target(&dup, 1, entries[0]), Some(1));
        // target hilang: tidak membatalkan entri lain
        assert_eq!(
            download_cancel_target(&entries, 0, ("e.zip", "C:/D/e.zip", "jalan", "https://x/9")),
            None
        );
    }

    #[test]
    fn unduhan_coba_lagi_target_dan_nama_unik() {
        assert!(download_retryable("gagal"));
        assert!(download_retryable("dibatalkan"));
        assert!(!download_retryable("selesai"));
        assert!(!download_retryable("jalan"));
        assert!(!download_retryable("jeda"));
        assert!(!download_retryable(""));
        // hanya http/https yang boleh dimulai ulang
        assert!(download_retry_url_ok("https://x/a.zip"));
        assert!(download_retry_url_ok("HTTP://x/a.zip"));
        assert!(!download_retry_url_ok("file:///C:/a.zip"));
        assert!(!download_retry_url_ok("data:text/plain,hi"));
        assert!(!download_retry_url_ok("blob:https://x/1"));
        assert!(!download_retry_url_ok("javascript:void(0)"));
        assert!(!download_retry_url_ok(""));
        // target kunci persis gagal/dibatalkan saja
        let entries = [
            ("a.zip", "C:/D/a.zip", "gagal", "https://x/1"),
            ("b.zip", "C:/D/b.zip", "dibatalkan", "https://x/2"),
            ("c.zip", "C:/D/c.zip", "selesai", "https://x/3"),
            ("d.zip", "C:/D/d.zip", "jalan", "https://x/4"),
        ];
        assert_eq!(download_retry_target(&entries, 0, entries[0]), Some(0));
        assert_eq!(download_retry_target(&entries, 1, entries[1]), Some(1));
        assert_eq!(download_retry_target(&entries, 3, entries[0]), Some(0));
        assert_eq!(download_retry_target(&entries, 2, entries[2]), None);
        assert_eq!(download_retry_target(&entries, 3, entries[3]), None);
        let dup = [entries[0], entries[0]];
        assert_eq!(download_retry_target(&dup, 5, entries[0]), None);
        assert_eq!(download_retry_target(&dup, 1, entries[0]), Some(1));
        // nama tidak pernah menimpa yang sudah ada
        let taken = ["a.zip", "a (1).zip", "arsip.tar.gz", ".gitignore"];
        let is_taken = |n: &str| taken.contains(&n);
        assert_eq!(download_unique_name("b.zip", is_taken), "b.zip");
        assert_eq!(download_unique_name("a.zip", is_taken), "a (2).zip");
        assert_eq!(
            download_unique_name("arsip.tar.gz", is_taken),
            "arsip (1).tar.gz"
        );
        assert_eq!(
            download_unique_name(".gitignore", is_taken),
            ".gitignore (1)"
        );
        assert_eq!(download_unique_name("", is_taken), "unduhan");
        assert_eq!(download_unique_name("..", is_taken), "unduhan");
        assert_eq!(download_unique_name("tanpa-ekstensi", |_| false), "tanpa-ekstensi");
        // klaim unduhan baru buat entri coba lagi menunggu:
        // URL persis menang tertua, jenis beda tidak pernah
        let pending = [
            (true, "https://x/1", "a.zip"),
            (false, "https://x/1", "a.zip"),
            (true, "https://x/2", "b (1).zip"),
        ];
        assert_eq!(download_retry_claim(&pending, "https://x/1", "a (2).zip"), Some(0));
        assert_eq!(download_retry_claim(&pending, "https://x/2", "b.zip"), Some(2));
        // URL redirect beda + dua menunggu sejenis: tidak ditebak
        assert_eq!(download_retry_claim(&pending, "https://y/9", "a.zip"), None);
        // tepat satu menunggu sejenis + batang nama sama
        // (akhiran (n) diabaikan): diklaim
        let satu = [(true, "https://x/lama", "b (1).zip"), (false, "https://x/2", "c.zip")];
        assert_eq!(download_retry_claim(&satu, "https://y/baru", "b (2).zip"), Some(0));
        assert_eq!(download_retry_claim(&satu, "https://y/baru", "lain.zip"), None);
        assert_eq!(download_retry_claim(&[], "https://x/1", "a.zip"), None);
    }

    #[test]
    fn unduhan_bersihkan_snapshot_terminal_saja() {
        // campuran: selesai, jalan, gagal, jeda, dibatalkan,
        // duplikat nama/path sama beda url, duplikat persis
        let entries = [
            ("a.zip", "C:/D/a.zip", "selesai", "https://x/1"),
            ("b.zip", "C:/D/b.zip", "jalan", "https://x/2"),
            ("c.zip", "C:/D/c.zip", "gagal", "https://x/3"),
            ("d.zip", "C:/D/d.zip", "jeda", "https://x/4"),
            ("a.zip", "C:/D/a.zip", "selesai", "https://x/9"),
            ("e.zip", "C:/D/e.zip", "gagal", "https://x/5"),
            ("e.zip", "C:/D/e.zip", "gagal", "https://x/5"),
            ("g.zip", "C:/D/g.zip", "dibatalkan", "https://x/8"),
        ];
        let snapshot = download_clear_snapshot(&entries);
        assert_eq!(snapshot.len(), 6);
        // berjalan/jeda utuh, semua terminal snapshot kena
        // termasuk dibatalkan, duplikat nama/path dan
        // duplikat persis keduanya
        assert_eq!(
            download_clear_targets(&entries, &snapshot),
            vec![0, 2, 4, 5, 6, 7]
        );
        // entri baru terminal sesudah snapshot tidak ikut:
        // b.zip jalan -> selesai, entri baru f.zip gagal dan
        // h.zip dibatalkan tetap
        let sesudah = [
            ("a.zip", "C:/D/a.zip", "selesai", "https://x/1"),
            ("b.zip", "C:/D/b.zip", "selesai", "https://x/2"),
            ("c.zip", "C:/D/c.zip", "gagal", "https://x/3"),
            ("d.zip", "C:/D/d.zip", "jeda", "https://x/4"),
            ("a.zip", "C:/D/a.zip", "selesai", "https://x/9"),
            ("e.zip", "C:/D/e.zip", "gagal", "https://x/5"),
            ("e.zip", "C:/D/e.zip", "gagal", "https://x/5"),
            ("g.zip", "C:/D/g.zip", "dibatalkan", "https://x/8"),
            ("f.zip", "C:/D/f.zip", "gagal", "https://x/6"),
            ("h.zip", "C:/D/h.zip", "dibatalkan", "https://x/10"),
            // salinan duplikat persis yang baru muncul:
            // hanya sejumlah snapshot yang dibersihkan
            ("e.zip", "C:/D/e.zip", "gagal", "https://x/5"),
        ];
        assert_eq!(
            download_clear_targets(&sesudah, &snapshot),
            vec![0, 2, 4, 5, 6, 7]
        );
        // entri snapshot hilang/berubah state dilewati,
        // yang lain tetap dibersihkan
        let berubah = [
            ("c.zip", "C:/D/c.zip", "jeda", "https://x/3"),
            ("a.zip", "C:/D/a.zip", "selesai", "https://x/9"),
        ];
        assert_eq!(download_clear_targets(&berubah, &snapshot), vec![1]);
        // snapshot kosong / semua aktif: tidak ada target
        assert!(download_clear_snapshot(&entries[1..2]).is_empty());
        assert!(download_clear_targets(&entries, &[]).is_empty());
        // kunci snapshot non-terminal tidak pernah kena
        assert!(download_clear_targets(&entries, &[entries[1], entries[3]]).is_empty());
    }

    fn reader_payload(blocks: &[(&str, &str)]) -> String {
        let items: Vec<String> = blocks
            .iter()
            .map(|(k, t)| {
                format!(
                    "{{\"k\":{},\"t\":{}}}",
                    serde_json::to_string(k).unwrap(),
                    serde_json::to_string(t).unwrap()
                )
            })
            .collect();
        format!(
            "{{\"src\":\"tab\",\"id\":7,\"cmd\":\"reader\",\"token\":42,\"title\":\"Judul\",\"blocks\":[{}]}}",
            items.join(",")
        )
    }

    #[test]
    fn mode_baca_sanitasi_kontrol_bidi_dan_spasi() {
        // kontrol, bidi-override, penanda arah, zero-width,
        // BOM dibuang; spasi/tab/newline diringkas satu
        let (teks, potong) = sanitize_reader_text(
            "  Halo\u{0007}\u{202e} dunia\u{2066}\u{200e}\u{200b}\u{feff}\n\t lagi  ",
            100,
            false,
        );
        assert_eq!(teks, "Halo dunia lagi");
        assert!(!potong);
        // pre: baris dipertahankan, kosong berurutan maks satu
        let (pre, _) = sanitize_reader_text("fn a() {\n\n\n\n  b();\u{202e}\n}\n", 100, true);
        assert_eq!(pre, "fn a() {\n\n  b();\n}");
        // potong per huruf, bukan byte: é dua byte tetap utuh
        let (potong_teks, potong) = sanitize_reader_text(&"é".repeat(10), 4, false);
        assert_eq!(potong_teks.chars().count(), 4);
        assert!(potong);
    }

    #[test]
    fn mode_baca_parse_allowlist_dedupe_dan_batas() {
        let body = reader_payload(&[
            ("img", "Foto pembuka"),
            ("h1", "Judul"),
            ("h4", "Subjudul kecil"),
            ("div", "bukan allowlist"),
            ("p", "Paragraf satu."),
            ("p", "Paragraf satu."),
            ("script", "alert(1)"),
            ("p", "   "),
            ("li", "Butir daftar"),
            ("pre", "kode\nbaris"),
        ]);
        let (id, token, doc) = parse_reader_payload(&body).unwrap();
        assert_eq!((id, token), (7, 42));
        let kinds: Vec<&str> = doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        // h1 yang sama dengan judul tidak dobel walau
        // bukan blok pertama; img jadi penanda alt saja
        assert_eq!(kinds, ["img", "h4", "p", "li", "pre"]);
        assert_eq!(doc.blocks[0].text, "Foto pembuka");
        assert_eq!(doc.blocks[4].text, "kode\nbaris");
        assert!(!doc.truncated);
        // cmd/token/id rusak ditolak
        assert!(parse_reader_payload("{\"cmd\":\"state\",\"id\":7,\"token\":42}").is_none());
        assert!(parse_reader_payload(
            "{\"cmd\":\"reader\",\"id\":7,\"token\":0,\"blocks\":[]}"
        )
        .is_none());
        assert!(parse_reader_payload("bukan json").is_none());
        // payload di atas batas ditolak sebelum parse
        let raksasa = reader_payload(&[("p", &"a".repeat(READER_MAX_PAYLOAD_BYTES))]);
        assert!(raksasa.len() > READER_MAX_PAYLOAD_BYTES);
        assert!(parse_reader_payload(&raksasa).is_none());
        // judul dipotong 300, blok dipotong 20.000, penanda nyala
        let panjang = format!(
            "{{\"cmd\":\"reader\",\"id\":1,\"token\":2,\"title\":{},\"blocks\":[{{\"k\":\"p\",\"t\":{}}}]}}",
            serde_json::to_string(&"j".repeat(400)).unwrap(),
            serde_json::to_string(&"x".repeat(21000)).unwrap()
        );
        let (_, _, doc) = parse_reader_payload(&panjang).unwrap();
        assert_eq!(doc.title.chars().count(), READER_MAX_TITLE_CHARS);
        assert_eq!(doc.blocks[0].text.chars().count(), READER_MAX_BLOCK_CHARS);
        assert!(doc.truncated);
        // jumlah blok maks 1.500
        let banyak: Vec<(String, String)> = (0..1600)
            .map(|i| ("p".to_string(), format!("blok {i}")))
            .collect();
        let refs: Vec<(&str, &str)> =
            banyak.iter().map(|(k, t)| (k.as_str(), t.as_str())).collect();
        let (_, _, doc) = parse_reader_payload(&reader_payload(&refs)).unwrap();
        assert_eq!(doc.blocks.len(), READER_MAX_BLOCKS);
        assert!(doc.truncated);
        // total maks 200.000 huruf: 11 blok 20.000 = blok
        // terakhir terpotong pas di batas total
        let total_banyak: Vec<(String, String)> = (0..11)
            .map(|i| ("p".to_string(), format!("{i:02}") + &"y".repeat(19998)))
            .collect();
        let refs: Vec<(&str, &str)> =
            total_banyak.iter().map(|(k, t)| (k.as_str(), t.as_str())).collect();
        let (_, _, doc) = parse_reader_payload(&reader_payload(&refs)).unwrap();
        let total: usize = doc.blocks.iter().map(|b| b.text.chars().count()).sum();
        assert_eq!(total, READER_MAX_TOTAL_CHARS);
        assert!(doc.truncated);
    }

    #[test]
    fn mode_baca_ambang_ketersediaan() {
        let doc = |blocks: Vec<(&str, usize)>| ReaderDoc {
            title: "Judul".into(),
            blocks: blocks
                .into_iter()
                .enumerate()
                .map(|(i, (kind, n))| ReaderBlock {
                    kind: kind.into(),
                    text: format!("{i}") + &"a".repeat(n.saturating_sub(1)),
                    image_count: 0,
                    url: String::new(),
                    note_id: String::new(),
                    ..Default::default()
                })
                .collect(),
            ..ReaderDoc::default()
        };
        // pas ambang: 2 paragraf, total tepat 400
        assert!(reader_available(&doc(vec![("p", 200), ("p", 200)])));
        // total 399 kurang
        assert!(!reader_available(&doc(vec![("p", 200), ("p", 199)])));
        // satu paragraf panjang tetap kurang blok paragraf
        assert!(!reader_available(&doc(vec![("p", 500)])));
        // heading/pre/alt gambar/tautan tidak menghitung
        assert!(!reader_available(&doc(vec![
            ("h1", 300),
            ("pre", 300),
            ("img", 300),
            ("a", 300),
            ("p", 300)
        ])));
        // li dan blockquote menghitung
        assert!(reader_available(&doc(vec![
            ("li", 200),
            ("blockquote", 200)
        ])));
        assert!(!reader_available(&ReaderDoc::default()));
    }

    #[test]
    fn mode_baca_hasil_basi_dibuang() {
        let pending = Some((42, 7, "https://contoh.id/artikel"));
        assert!(reader_result_current(
            pending,
            7,
            42,
            7,
            "https://contoh.id/artikel"
        ));
        // token, tab, atau URL beda: basi
        assert!(!reader_result_current(
            pending,
            7,
            41,
            7,
            "https://contoh.id/artikel"
        ));
        assert!(!reader_result_current(
            pending,
            8,
            42,
            8,
            "https://contoh.id/artikel"
        ));
        assert!(!reader_result_current(
            pending,
            7,
            42,
            7,
            "https://contoh.id/lain"
        ));
        // tidak ada permintaan pending (panel ditutup): buang
        assert!(!reader_result_current(
            None,
            7,
            42,
            7,
            "https://contoh.id/artikel"
        ));
    }

    #[test]
    fn mode_baca_script_tanpa_unduh_dan_tanpa_ubah_halaman() {
        let script = reader_extract_script(7, 42);
        assert!(script.contains("var ID=7,TOKEN=42"));
        assert!(script.contains("window.ipc.postMessage"));
        assert!(script.contains("article,main,[role=\"main\"]"));
        assert!(script.contains("h1,h2,h3,h4,h5,h6,p,li,blockquote,pre,figure,img,figcaption,caption,tr,table,dl"));
        // figure jadi satu penanda di posisi DOM-nya:
        // keterangan menyatu (c), alt per gambar (alts),
        // jumlah gambar (n); img/figcaption di dalam
        // figure tidak jadi blok lepas lagi, satu picture
        // dihitung satu gambar, keterangan tanpa gambar
        // jadi blok teks biasa
        for wajib in [
            "ownImgs",
            "ownCaptions",
            "closest('figure')",
            "closest('picture')",
            "seenPictures",
            "c:(fmedia.length||fembeds.length)?'':fcap.slice(0,2000)",
            "n:fimgs.length",
            "alts:falts",
            "fimgs.length===0&&fmedia.length===0",
            "blockText",
        ] {
            assert!(script.contains(wajib), "{wajib}");
        }
        // batas pindai/hasil dan penalti tautan ada di script
        for wajib in [
            "25000", "1500", "200000", "20000", "0.7", "depth>6", "total<400",
            "pushLinks", "linkCount>=200",
        ] {
            assert!(script.contains(wajib), "{wajib}");
        }
        // tidak mengunduh dan tidak menyuntik/mengubah halaman
        for terlarang in [
            "fetch",
            "XMLHttpRequest",
            "innerHTML",
            "outerHTML",
            "document.write",
            "insertAdjacentHTML",
            "appendChild",
            "replaceWith",
            "location",
        ] {
            assert!(!script.contains(terlarang), "{terlarang}");
        }
    }

    #[test]
    fn mode_baca_menu_label_dan_alasan() {
        assert_eq!(reader_menu_state("https://contoh.id/a", true), "ok");
        assert_eq!(reader_menu_state("file:///C:/a.html", true), "ok");
        assert_eq!(reader_menu_state(HOME_URL, false), "home");
        assert_eq!(reader_menu_state(HOME_URL, true), "home");
        assert_eq!(reader_menu_state("https://contoh.id/a", false), "sleeping");
        assert_eq!(reader_menu_state("about:blank", true), "invalid");
        assert_eq!(reader_menu_state("data:text/html,halo", true), "invalid");
        // label jujur per alasan, dua bahasa
        assert_eq!(
            reader_unavailable_label(ReaderUnavailable::NoArticle, false),
            "Mode baca tidak tersedia untuk halaman ini."
        );
        assert_eq!(
            reader_unavailable_label(ReaderUnavailable::Login, false),
            "Mode baca tidak tersedia untuk halaman masuk."
        );
        assert_eq!(
            reader_unavailable_label(ReaderUnavailable::Iframe, false),
            "Mode baca tidak tersedia untuk halaman ini."
        );
        assert_eq!(
            reader_truncated_label(false),
            "Isi dipotong karena terlalu panjang."
        );
        assert_eq!(reader_image_label("", false), "[gambar dihilangkan]");
        assert_eq!(
            reader_image_label("Foto kucing", false),
            "[gambar dihilangkan: Foto kucing]"
        );
        // alasan/media dari payload allowlist; teks bebas
        // halaman tidak bisa jadi alasan karangan
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"T\",\"reason\":\"login\",\"media\":true,\"trunc\":true,\"blocks\":[]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        assert_eq!(doc.unavailable, ReaderUnavailable::Login);
        assert!(doc.media_active && doc.truncated);
        let body = body.replace("login", "karangan");
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        assert_eq!(doc.unavailable, ReaderUnavailable::NoArticle);
    }

    #[test]
    fn mode_baca_keterangan_gambar_menyatu_ke_penanda() {
        // keterangan menang atas alt yang berbeda, alt
        // hanya bila keterangan kosong, keduanya kosong
        // penanda polos (Freya)
        assert_eq!(
            merge_reader_image_text("Kucing di taman", &["hewan peliharaan"], 1).0,
            "Kucing di taman"
        );
        assert_eq!(
            merge_reader_image_text("", &["hewan peliharaan"], 1).0,
            "hewan peliharaan"
        );
        assert_eq!(merge_reader_image_text("", &[""], 1).0, "");
        assert_eq!(reader_image_label("", false), "[gambar dihilangkan]");
        // sama persis dan mirip sesudah normalisasi
        // (kapital, tanda baca tepi, kredit di ujung)
        // tampil sekali, versi keterangan utuh yang dipakai
        assert_eq!(
            merge_reader_image_text("Foto kucing.", &["foto kucing"], 1).0,
            "Foto kucing."
        );
        assert_eq!(
            merge_reader_image_text(
                "Kucing di taman. Foto: Ani",
                &["kucing di taman"],
                1
            )
            .0,
            "Kucing di taman. Foto: Ani"
        );
        // sanitasi: bidi/kontrol dibuang, spasi diringkas,
        // label kurung buatan Hampa tidak bisa ditiru isi
        let (bersih, _) = merge_reader_image_text(
            "  Peringatan\u{202e} keamanan\u{0007}\n palsu  ",
            &[""],
            1,
        );
        assert_eq!(bersih, "Peringatan keamanan palsu");
        assert_eq!(
            reader_image_label(&bersih, false),
            "[gambar dihilangkan: Peringatan keamanan palsu]"
        );
        // batas panjang: dipotong di batas kata dengan
        // elipsis, kredit foto di ujung dipertahankan
        let panjang = format!("{} Foto: Ani", "kata ".repeat(120));
        let (potong, terpotong) = merge_reader_image_text(&panjang, &[""], 1);
        assert!(terpotong);
        assert!(potong.chars().count() <= READER_MAX_IMAGE_TEXT_CHARS);
        assert!(potong.contains("… Foto: Ani"), "{potong}");
        let (potong_alt, _) =
            merge_reader_image_text("", &[&"panjang ".repeat(80)], 1);
        assert!(potong_alt.chars().count() <= READER_MAX_IMAGE_TEXT_CHARS);
        assert!(potong_alt.ends_with('…'));
        // figure banyak gambar: satu penanda, keterangan
        // di depan, alt berbeda bernomor urutan gambarnya,
        // alt kosong/sama keterangan/sama alt lain dibuang
        let (gabung, _) = merge_reader_image_text(
            "Tiga sudut pasar",
            &["Tiga sudut pasar.", "Kios rempah", "", "kios rempah"],
            4,
        );
        assert_eq!(gabung, "Tiga sudut pasar — 2. Kios rempah");
        assert_eq!(
            reader_image_label_count(&gabung, 4, false),
            "[4 gambar dihilangkan: Tiga sudut pasar — 2. Kios rempah]"
        );
        assert_eq!(
            reader_image_label_count("", 3, true),
            "[3 images omitted]"
        );
        // tanpa keterangan, alt bernomor saja
        assert_eq!(
            merge_reader_image_text("", &["Satu", "Dua"], 2).0,
            "1. Satu; 2. Dua"
        );
        // payload: c/n/alts disatukan ulang di host,
        // jumlah gambar dibatasi, urutan blok apa adanya;
        // keterangan tanpa gambar datang sebagai blok p
        // biasa dari script dan tetap teks keterangan
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"T\",\"blocks\":[\
            {\"k\":\"p\",\"t\":\"Pembuka\"},\
            {\"k\":\"img\",\"t\":\"alt satu\",\"c\":\"Keterangan figure\",\"n\":3,\"alts\":[\"alt satu\",\"alt dua\",\"\"]},\
            {\"k\":\"p\",\"t\":\"Keterangan tanpa gambar\"},\
            {\"k\":\"img\",\"t\":\"gambar lepas\"},\
            {\"k\":\"img\",\"c\":\"hanya keterangan\",\"n\":99999,\"alts\":[]}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["p", "img", "p", "img", "img"]);
        assert_eq!(
            doc.blocks[1].text,
            "Keterangan figure — 1. alt satu; 2. alt dua"
        );
        assert_eq!(doc.blocks[1].image_count, 3);
        assert_eq!(doc.blocks[2].text, "Keterangan tanpa gambar");
        assert_eq!(doc.blocks[3].text, "gambar lepas");
        assert_eq!(doc.blocks[3].image_count, 1);
        assert_eq!(doc.blocks[4].text, "hanya keterangan");
        assert_eq!(doc.blocks[4].image_count, READER_MAX_IMAGES_PER_FIGURE);
    }

    #[test]
    fn mode_baca_tautan_host_asli_dan_skema_berbahaya_ditolak() {
        // http/https berhost lolos; userinfo (termasuk kata
        // sandi) dibuang dan host sebenarnya yang tampil
        assert_eq!(
            reader_link_url("https://bank.example@jahat.example/masuk"),
            Some("https://jahat.example/masuk".into())
        );
        assert_eq!(
            reader_link_url("https://nama:sandi@contoh.id/a?b=1"),
            Some("https://contoh.id/a?b=1".into())
        );
        assert_eq!(
            reader_link_label("Bank Aman", "https://jahat.example/masuk"),
            "↗ Bank Aman (jahat.example)"
        );
        assert_eq!(
            reader_link_label("contoh.id", "https://contoh.id/a"),
            "↗ contoh.id"
        );
        // skema berbahaya/relatif/spasi/host kosong ditolak
        for buruk in [
            "javascript:alert(1)",
            "data:text/html,halo",
            "file:///C:/rahasia.txt",
            "blob:https://contoh.id/x",
            "//contoh.id/a",
            "/relatif",
            "https://",
            "https://contoh .id/a",
            "https://contoh.id/a b",
            "",
        ] {
            assert!(reader_link_url(buruk).is_none(), "{buruk}");
        }
        // payload: tautan sah jadi blok a beralamat bersih,
        // tautan javascript dibuang, teks kosong jadi host
        let body = concat!(
            "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"T\",\"blocks\":[",
            "{\"k\":\"p\",\"t\":\"Paragraf pembuka artikel.\"},",
            "{\"k\":\"a\",\"t\":\"Sumber\",\"u\":\"https://u:p@sumber.example/x\"},",
            "{\"k\":\"a\",\"t\":\"Klik\",\"u\":\"javascript:alert(1)\"},",
            "{\"k\":\"a\",\"t\":\"\",\"u\":\"https://kosong.example/y\"}]}"
        );
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        let tautan: Vec<(&str, &str)> = doc
            .blocks
            .iter()
            .filter(|b| b.kind == "a")
            .map(|b| (b.text.as_str(), b.url.as_str()))
            .collect();
        assert_eq!(
            tautan,
            [
                ("Sumber", "https://sumber.example/x"),
                ("kosong.example", "https://kosong.example/y")
            ]
        );
        // label lokal persis, dua bahasa
        assert_eq!(
            reader_snapshot_label(false),
            "Mode baca lokal — tampilan disederhanakan di perangkat ini"
        );
        assert_eq!(
            reader_snapshot_label(true),
            "Local reader mode — a simplified view on this device"
        );
    }

    #[test]
    fn mode_baca_daftar_isi_ambang_h1_dan_label() {
        let doc = |blocks: Vec<(&str, &str)>| ReaderDoc {
            title: "Judul".into(),
            blocks: blocks
                .into_iter()
                .map(|(kind, text)| ReaderBlock {
                    kind: kind.into(),
                    text: text.into(),
                    image_count: 0,
                    url: String::new(),
                    note_id: String::new(),
                    ..Default::default()
                })
                .collect(),
            ..ReaderDoc::default()
        };
        // di bawah 4 heading h2-h6: tidak ada daftar isi
        assert!(reader_toc_entries(&doc(vec![
            ("h2", "Satu"),
            ("h2", "Dua"),
            ("h3", "Tiga"),
        ]))
        .is_empty());
        // h1 judul tidak masuk dan tidak menghitung ambang:
        // h1 + 3 heading tetap kosong, h1 + 4 heading tampil
        assert!(reader_toc_entries(&doc(vec![
            ("h1", "Judul"),
            ("h2", "Satu"),
            ("h2", "Dua"),
            ("h2", "Tiga"),
        ]))
        .is_empty());
        let entri = reader_toc_entries(&doc(vec![
            ("h1", "Judul"),
            ("p", "Pembuka."),
            ("h2", "Satu"),
            ("h2", "Dua"),
            ("h3", "Tiga"),
            ("h2", "Empat"),
        ]));
        assert_eq!(entri.len(), 4);
        assert_eq!(
            entri.iter().map(|e| e.text.as_str()).collect::<Vec<_>>(),
            ["Satu", "Dua", "Tiga", "Empat"]
        );
        assert_eq!(
            entri.iter().map(|e| e.block_index).collect::<Vec<_>>(),
            [2, 3, 4, 5]
        );
        // heading kosong/sesudah dibersihkan kosong tidak
        // menghitung ambang
        assert!(reader_toc_entries(&doc(vec![
            ("h2", "Satu"),
            ("h2", "Dua"),
            ("h2", "Tiga"),
            ("h2", "\u{fe0f}\u{e0041}"),
        ]))
        .is_empty());
        // label mengikuti bahasa UI saja + jumlah, entri
        // bernomor buatan UI
        assert_eq!(reader_toc_label(4, false), "Daftar isi (4)");
        assert_eq!(reader_toc_label(12, true), "Contents (12)");
        assert_eq!(reader_toc_entry_label(3, "Bab"), "3. Bab");
    }

    #[test]
    fn mode_baca_daftar_isi_kembar_indentasi_dan_sanitasi() {
        let doc = |blocks: Vec<(&str, &str)>| ReaderDoc {
            title: "Judul".into(),
            blocks: blocks
                .into_iter()
                .map(|(kind, text)| ReaderBlock {
                    kind: kind.into(),
                    text: text.into(),
                    image_count: 0,
                    url: String::new(),
                    note_id: String::new(),
                    ..Default::default()
                })
                .collect(),
            ..ReaderDoc::default()
        };
        // tiga heading sama persis: tiga baris, indeks blok
        // beda-beda supaya klik baris ketiga melompat ke
        // kemunculan ketiga, bukan yang pertama
        let entri = reader_toc_entries(&doc(vec![
            ("h2", "Ringkasan"),
            ("p", "Isi satu."),
            ("h2", "Ringkasan"),
            ("p", "Isi dua."),
            ("h2", "Ringkasan"),
            ("p", "Isi tiga."),
            ("h2", "Penutup"),
        ]));
        assert_eq!(entri.len(), 4);
        assert_eq!(
            entri.iter().map(|e| e.block_index).collect::<Vec<_>>(),
            [0, 2, 4, 6]
        );
        // indentasi relatif terdangkal, dibatasi 3 langkah:
        // mulai h3 rata kiri, h6 mentok, balik h3 rata lagi
        let entri = reader_toc_entries(&doc(vec![
            ("h3", "A"),
            ("h4", "B"),
            ("h6", "C"),
            ("h3", "D"),
        ]));
        assert_eq!(
            entri.iter().map(|e| e.indent).collect::<Vec<_>>(),
            [0, 1, 3, 0]
        );
        let entri = reader_toc_entries(&doc(vec![
            ("h2", "A"),
            ("h3", "B"),
            ("h4", "C"),
            ("h5", "D"),
            ("h6", "E"),
        ]));
        assert_eq!(
            entri.iter().map(|e| e.indent).collect::<Vec<_>>(),
            [0, 1, 2, 3, 3]
        );
        // teks tak tepercaya: variation selector, tag,
        // ZWJ dibuang, tumpukan combining mark dibatasi
        // dua, teks sangat panjang dipotong elipsis 120
        let zalgo = format!("a{}", "\u{0301}".repeat(10));
        let panjang = "x".repeat(300);
        let entri = reader_toc_entries(&doc(vec![
            ("h2", "Satu\u{fe0f}\u{e0041}\u{200d}"),
            ("h2", &zalgo),
            ("h2", &panjang),
            ("h2", "Empat"),
        ]));
        assert_eq!(entri[0].text, "Satu");
        assert_eq!(entri[1].text.chars().count(), 3);
        assert_eq!(
            entri[2].text.chars().count(),
            READER_TOC_MAX_TEXT_CHARS
        );
        assert!(entri[2].text.ends_with('…'));
    }

    #[test]
    fn mode_baca_catatan_pasangan_dari_fragment_bukan_label() {
        // Urutan daftar catatan = penanda pertama muncul,
        // bukan urutan definisi dan bukan teks label:
        // penanda fn-b muncul duluan walau definisinya
        // sesudah fn-a, label halaman yang meniru label
        // sistem dibuang host, penanda kembar ke catatan
        // yang sama tercatat semua buat kembali persis.
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"T\",\"blocks\":[\
            {\"k\":\"p\",\"t\":\"Paragraf satu.\"},\
            {\"k\":\"fnref\",\"t\":\"↓ Catatan 1\",\"id\":\"fn-b\"},\
            {\"k\":\"p\",\"t\":\"Paragraf dua.\"},\
            {\"k\":\"fnref\",\"t\":\"[9]\",\"id\":\"fn-a\"},\
            {\"k\":\"fnref\",\"t\":\"[2]\",\"id\":\"fn-b\"},\
            {\"k\":\"fn\",\"t\":\"Isi A.\",\"id\":\"fn-a\"},\
            {\"k\":\"fn\",\"t\":\"Isi B.\",\"id\":\"fn-b\"}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        // teks label penanda tidak disimpan sama sekali
        assert!(doc
            .blocks
            .iter()
            .filter(|b| b.kind == "fnref")
            .all(|b| b.text.is_empty()));
        let notes = reader_notes(&doc);
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].number, 1);
        assert_eq!(doc.blocks[notes[0].note_block_index].text, "Isi B.");
        assert_eq!(notes[0].ref_block_indices, [1, 4]);
        assert_eq!(notes[1].number, 2);
        assert_eq!(doc.blocks[notes[1].note_block_index].text, "Isi A.");
        assert_eq!(notes[1].ref_block_indices, [3]);
        // label panel buatan UI, dua bahasa
        assert_eq!(reader_notes_label(2, false), "Catatan (2)");
        assert_eq!(reader_notes_label(2, true), "Notes (2)");
        assert_eq!(reader_note_ref_label(1, false), "↓ Catatan 1");
        assert_eq!(reader_note_ref_label(1, true), "↓ Note 1");
        assert_eq!(
            reader_note_label(1, "Isi B.", false),
            "↩ Catatan 1: Isi B."
        );
        assert_eq!(reader_note_label(2, "Isi A.", true), "↩ Note 2: Isi A.");
    }

    #[test]
    fn mode_baca_catatan_yatim_dan_id_kembar() {
        // Penanda tanpa isi tidak diakui, catatan tanpa
        // penanda tidak masuk daftar (isinya tetap blok
        // teks di posisinya), id catatan kembar hanya yang
        // pertama berpasangan, pasangan peka huruf.
        let blok = |kind: &str, text: &str, id: &str| ReaderBlock {
            kind: kind.into(),
            text: text.into(),
            image_count: 0,
            url: String::new(),
            note_id: id.into(),
            ..Default::default()
        };
        let doc = ReaderDoc {
            blocks: vec![
                blok("fnref", "", "hilang"),
                blok("fnref", "", "FN-1"),
                blok("fnref", "", "fn-1"),
                blok("fn", "Pertama.", "fn-1"),
                blok("fn", "Kembar.", "fn-1"),
                blok("fn", "Tanpa penanda.", "fn-2"),
            ],
            ..ReaderDoc::default()
        };
        let notes = reader_notes(&doc);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].note_block_index, 3);
        assert_eq!(notes[0].ref_block_indices, [2]);
    }

    #[test]
    fn mode_baca_catatan_sanitasi_fragment_dan_isi() {
        // Percent-decode menyamakan href dan id, spasi/
        // kontrol/bidi/zero-width dan persen rusak ditolak,
        // isi catatan disanitasi seperti blok teks lain.
        assert_eq!(
            sanitize_reader_note_id("fn%3A1").as_deref(),
            Some("fn:1")
        );
        assert_eq!(
            sanitize_reader_note_id("#cite_note-2").as_deref(),
            Some("cite_note-2")
        );
        for buruk in [
            "",
            "#",
            "fn 1",
            "fn\t1",
            "fn\u{202e}1",
            "fn\u{200b}1",
            "fn%zz",
            "fn%",
            "fn%ff",
        ] {
            assert!(sanitize_reader_note_id(buruk).is_none(), "{buruk:?}");
        }
        assert!(sanitize_reader_note_id(&"x".repeat(201)).is_none());
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"T\",\"blocks\":[\
            {\"k\":\"fnref\",\"t\":\"[1]\",\"id\":\"fn%3A1\"},\
            {\"k\":\"fnref\",\"t\":\"[2]\",\"id\":\"fn 2\"},\
            {\"k\":\"fn\",\"t\":\"Isi\\u202e catatan\\u0007 kaki.\",\"id\":\"fn:1\"},\
            {\"k\":\"fn\",\"t\":\"Tanpa id sah.\",\"id\":\"fn\\u200b2\"}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        assert_eq!(doc.blocks.len(), 2);
        assert_eq!(doc.blocks[0].note_id, "fn:1");
        assert_eq!(doc.blocks[1].text, "Isi catatan kaki.");
        assert_eq!(reader_notes(&doc).len(), 1);
        // script ekstraksi: penanda jangkar internal +
        // isi catatan, tanpa unduhan/ubah halaman
        let script = reader_extract_script(7, 42);
        for wajib in [
            "pushFnRefs",
            "emitNote",
            "k:'fnref'",
            "k:'fn'",
            "backref|backlink",
            "closest('sup')",
            "noteEls",
        ] {
            assert!(script.contains(wajib), "{wajib}");
        }
    }

    #[test]
    fn mode_baca_daftar_definisi_kelompok_dan_urutan() {
        // Beberapa dt berurutan + beberapa dd satu
        // kelompok urutan dokumen dipertahankan, kelompok
        // berikutnya mulai di dt sesudah dd, lampiran
        // tautan/gambar/penanda catatan sesudah istilah
        // atau definisi tidak memutus kelompoknya.
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"T\",\"blocks\":[\
            {\"k\":\"p\",\"t\":\"Pembuka.\"},\
            {\"k\":\"dt\",\"t\":\"RAM\"},\
            {\"k\":\"dt\",\"t\":\"Memori\"},\
            {\"k\":\"a\",\"t\":\"Sumber\",\"u\":\"https://contoh.id/ram\"},\
            {\"k\":\"dd\",\"t\":\"Memori kerja sementara.\"},\
            {\"k\":\"img\",\"t\":\"Foto modul\"},\
            {\"k\":\"dd\",\"t\":\"Isinya hilang saat mati.\"},\
            {\"k\":\"dt\",\"t\":\"SSD\"},\
            {\"k\":\"dd\",\"t\":\"Penyimpanan tetap.\"},\
            {\"k\":\"p\",\"t\":\"Penutup.\"}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["p", "dt", "dt", "a", "dd", "img", "dd", "dt", "dd", "p"]
        );
        assert_eq!(doc.blocks[1].text, "RAM");
        assert_eq!(doc.blocks[4].text, "Memori kerja sementara.");
        // dt dan dd berteks sama persis tidak didedupe,
        // pasangan tetap utuh
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("dt", "Sama"),
            ("dd", "Sama"),
            ("dt", "Sama"),
            ("dd", "Sama"),
        ]))
        .unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["dt", "dd", "dt", "dd"]);
    }

    #[test]
    fn mode_baca_daftar_definisi_yatim_jadi_paragraf() {
        // dl hanya tampil bila dt diikuti dd: dd tanpa dt,
        // dt tanpa dd (termasuk di ujung dan terputus blok
        // lain) turun jadi paragraf biasa di host, teksnya
        // tetap tampil polos, bukan daftar definisi.
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("dd", "Definisi yatim."),
            ("dt", "Istilah sah"),
            ("dd", "Definisinya."),
            ("dt", "Istilah yatim"),
            ("p", "Pemutus."),
            ("dt", "Istilah ujung"),
        ]))
        .unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["p", "dt", "dd", "p", "p", "p"]);
        assert_eq!(doc.blocks[0].text, "Definisi yatim.");
        assert_eq!(doc.blocks[3].text, "Istilah yatim");
        // kelompok sah sesudah dd yatim tetap sah, dan
        // kelompok dt-dt tanpa dd di tengah turun semua
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("dt", "A"),
            ("dt", "B"),
            ("p", "Pemutus."),
            ("dd", "Yatim."),
            ("dt", "C"),
            ("dd", "Definisi C."),
        ]))
        .unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["p", "p", "p", "p", "dt", "dd"]);
    }

    #[test]
    fn mode_baca_daftar_definisi_sanitasi_tautan_dan_ambang() {
        // Teks istilah/definisi teks biasa tersanitasi
        // bidi/kontrol seperti blok lain; tautan lampiran
        // dt/dd host asli userinfo dibuang, skema
        // berbahaya tidak jadi tautan.
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"T\",\"blocks\":[\
            {\"k\":\"dt\",\"t\":\"Istilah\\u202e palsu\\u0007\"},\
            {\"k\":\"a\",\"t\":\"Bank\",\"u\":\"https://bank.example@jahat.example/masuk\"},\
            {\"k\":\"dd\",\"t\":\"Definisi\\u2066 bersih.\"},\
            {\"k\":\"a\",\"t\":\"Klik\",\"u\":\"javascript:alert(1)\"},\
            {\"k\":\"a\",\"t\":\"Sumber\",\"u\":\"https://u:p@sumber.example/x\"}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["dt", "a", "dd", "a"]);
        assert_eq!(doc.blocks[0].text, "Istilah palsu");
        assert_eq!(doc.blocks[2].text, "Definisi bersih.");
        assert_eq!(doc.blocks[1].url, "https://jahat.example/masuk");
        assert_eq!(
            reader_link_label(&doc.blocks[1].text, &doc.blocks[1].url),
            "↗ Bank (jahat.example)"
        );
        assert_eq!(doc.blocks[3].url, "https://sumber.example/x");
        // dd definisi menghitung blok paragraf ambang
        // ketersediaan, dt istilah tidak
        let doc = |blocks: Vec<(&str, usize)>| ReaderDoc {
            blocks: blocks
                .into_iter()
                .enumerate()
                .map(|(i, (kind, n))| ReaderBlock {
                    kind: kind.into(),
                    text: format!("{i}") + &"a".repeat(n.saturating_sub(1)),
                    image_count: 0,
                    url: String::new(),
                    note_id: String::new(),
                    ..Default::default()
                })
                .collect(),
            ..ReaderDoc::default()
        };
        assert!(reader_available(&doc(vec![("dt", 50), ("dd", 200), ("dd", 200)])));
        assert!(!reader_available(&doc(vec![("dt", 200), ("dt", 200)])));
        // script ekstraksi: dl subtree utuh, bersarang dan
        // di li/blockquote tidak dobel, tanpa unduhan baru
        let script = reader_extract_script(7, 42);
        for wajib in [
            "emitDl",
            "emitDlAttachments",
            "doneDl",
            "ancDl",
            "closest('dl')",
            "querySelector('figure,figcaption,dl,math,video,audio,iframe,embed,object'+extra)",
            "caption,dt,dd",
            "pushLinks(el,dl)",
        ] {
            assert!(script.contains(wajib), "{wajib}");
        }
    }

    #[test]
    fn mode_baca_atribusi_kutipan_menempel_dan_label_ui() {
        // Atribusi persis sesudah kutipannya jadi baris
        // sumber berlabel buatan UI; tautan sumber
        // sesudahnya host asli, userinfo dibuang.
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"T\",\"blocks\":[\
            {\"k\":\"p\",\"t\":\"Pembuka artikel.\"},\
            {\"k\":\"blockquote\",\"t\":\"Kata bijak hari ini.\"},\
            {\"k\":\"qcite\",\"t\":\"Ani, Buku Contoh\"},\
            {\"k\":\"a\",\"t\":\"Buku Contoh\",\"u\":\"https://u:p@sumber.example/buku\"},\
            {\"k\":\"p\",\"t\":\"Penutup artikel.\"}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["p", "blockquote", "qcite", "a", "p"]);
        assert_eq!(doc.blocks[2].text, "Ani, Buku Contoh");
        assert_eq!(doc.blocks[3].url, "https://sumber.example/buku");
        assert_eq!(
            reader_link_label(&doc.blocks[3].text, &doc.blocks[3].url),
            "↗ Buku Contoh (sumber.example)"
        );
        assert_eq!(
            reader_quote_cite_label(&doc.blocks[2].text, false),
            "— Sumber: Ani, Buku Contoh"
        );
        assert_eq!(
            reader_quote_cite_label(&doc.blocks[2].text, true),
            "— Source: Ani, Buku Contoh"
        );
        // tanda pisah pembuka atribusi halaman dibuang
        // supaya labelnya tidak dobel
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("blockquote", "Kutipan."),
            ("qcite", "— Ani, Buku Contoh"),
        ]))
        .unwrap();
        assert_eq!(doc.blocks[1].text, "Ani, Buku Contoh");
        // atribusi berteks sama persis dengan kutipannya
        // dan atribusi sama di dua kutipan tidak didedupe
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("blockquote", "Sama"),
            ("qcite", "Sama"),
            ("blockquote", "Kutipan lain"),
            ("qcite", "Sama"),
        ]))
        .unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["blockquote", "qcite", "blockquote", "qcite"]);
        // sanitasi bidi/kontrol dan batas panjang atribusi
        // di host, dipotong di batas kata dengan elipsis
        let body = format!(
            "{{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"T\",\"blocks\":[\
             {{\"k\":\"blockquote\",\"t\":\"Kutipan.\"}},\
             {{\"k\":\"qcite\",\"t\":{}}}]}}",
            serde_json::to_string(&format!(
                "Ani\u{202e} palsu\u{0007} {}",
                "kata ".repeat(120)
            ))
            .unwrap()
        );
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        assert!(doc.blocks[1].text.starts_with("Ani palsu kata"));
        assert!(
            doc.blocks[1].text.chars().count()
                <= READER_MAX_QUOTE_CITE_CHARS
        );
        assert!(doc.blocks[1].text.ends_with('…'));
        assert!(doc.truncated);
        // atribusi tidak menghitung ambang ketersediaan
        let doc = |blocks: Vec<(&str, usize)>| ReaderDoc {
            blocks: blocks
                .into_iter()
                .enumerate()
                .map(|(i, (kind, n))| ReaderBlock {
                    kind: kind.into(),
                    text: format!("{i}") + &"a".repeat(n.saturating_sub(1)),
                    image_count: 0,
                    url: String::new(),
                    note_id: String::new(),
                    ..Default::default()
                })
                .collect(),
            ..ReaderDoc::default()
        };
        assert!(!reader_available(&doc(vec![
            ("p", 200),
            ("blockquote", 199),
            ("qcite", 500),
        ])));
        assert!(reader_available(&doc(vec![
            ("p", 200),
            ("blockquote", 200),
            ("qcite", 10),
        ])));
    }

    #[test]
    fn mode_baca_atribusi_kutipan_yatim_dan_berurutan() {
        // Kutipan tanpa atribusi tampil apa adanya tanpa
        // baris kosong; atribusi yatim tanpa kutipan tepat
        // sebelumnya turun jadi paragraf biasa, tidak jadi
        // kutipan karangan.
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("qcite", "Atribusi sendirian"),
            ("blockquote", "Kutipan tanpa atribusi."),
            ("p", "Paragraf biasa."),
            ("qcite", "Atribusi sesudah paragraf"),
        ]))
        .unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["p", "blockquote", "p", "p"]);
        assert_eq!(doc.blocks[0].text, "Atribusi sendirian");
        // footer + cite anak langsung yang datang sebagai
        // dua qcite berurutan disatukan satu baris sumber,
        // tidak dobel
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("blockquote", "Kutipan berfooter dan cite."),
            ("qcite", "Ani"),
            ("qcite", "Buku Contoh"),
            ("p", "Sesudahnya."),
        ]))
        .unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["blockquote", "qcite", "p"]);
        assert_eq!(doc.blocks[1].text, "Ani — Buku Contoh");
        // kutipan beserta atribusi di dalam dt/dd adalah
        // lampiran kelompok definisi, tidak memutusnya
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("dt", "Istilah"),
            ("blockquote", "Kutipan di istilah."),
            ("qcite", "Ani"),
            ("dd", "Definisi satu."),
            ("blockquote", "Kutipan di definisi."),
            ("qcite", "Budi"),
            ("dd", "Definisi dua."),
        ]))
        .unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["dt", "blockquote", "qcite", "dd", "blockquote", "qcite", "dd"]
        );
        // qcite di tengah kelompok dt/dd bukan lampiran:
        // kelompoknya putus dan semuanya teks biasa
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("dt", "Istilah"),
            ("qcite", "Bukan atribusi"),
            ("dd", "Definisi."),
        ]))
        .unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["p", "p", "p"]);
    }

    #[test]
    fn mode_baca_atribusi_kutipan_script_anak_langsung() {
        // Script ekstraksi: hanya footer/cite anak
        // langsung blockquote yang jadi qcite persis
        // sesudah kutipannya, kutipan bersarang/di li/di
        // dt-dd diekstrak sendiri tanpa dobel, tautan dan
        // penanda catatan di atribusi ikut, atribut cite
        // URL tidak pernah dibaca.
        let script = reader_extract_script(7, 42);
        for wajib in [
            "emitQuote",
            "quoteAttribution",
            "collectQuoteText",
            "k:'qcite'",
            "el.children",
            "t!=='footer'&&t!=='cite'",
            "c.parentElement===el",
            "quoteNested",
            "figure,img,blockquote",
            "aBq",
            "aaSkip",
            "emitQuote(m,dl)",
        ] {
            assert!(script.contains(wajib), "{wajib}");
        }
        for terlarang in ["getAttribute('cite')", "getAttribute(\"cite\")"] {
            assert!(!script.contains(terlarang), "{terlarang}");
        }
    }

    #[test]
    fn mode_baca_lipatan_details_summary_parse_dan_label() {
        // Summary anak pertama jadi judul lipatan, isi
        // membawa jalur lipatannya, keadaan awal dari
        // atribut open; tautan di summary jalurnya jalur
        // summary sendiri (tanpa lipatan) dan userinfo
        // alamatnya dibuang host seperti tautan lain.
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[            {\"k\":\"p\",\"t\":\"Pembuka artikel yang panjang.\"}            ,{\"k\":\"summary\",\"t\":\"Rincian \\u202epertama\\u0007\",\"fid\":1,\"open\":false}            ,{\"k\":\"a\",\"t\":\"tautan summary\",\"u\":\"https://user:secret@contoh.id/tujuan\"}            ,{\"k\":\"p\",\"t\":\"Isi lipatan tertutup.\",\"f\":[1]}            ,{\"k\":\"summary\",\"t\":\"Bersarang\",\"fid\":2,\"open\":false,\"f\":[1]}            ,{\"k\":\"p\",\"t\":\"Isi bersarang.\",\"f\":[1,2]}            ,{\"k\":\"summary\",\"t\":\"Terbuka\",\"fid\":3,\"open\":true}            ,{\"k\":\"p\",\"t\":\"Isi terbuka.\",\"f\":[3]}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["p", "summary", "a", "p", "summary", "p", "summary", "p"]
        );
        // bidi/kontrol di summary dibuang host
        assert_eq!(doc.blocks[1].text, "Rincian pertama");
        assert_eq!(doc.blocks[1].fold_id, 1);
        assert!(!doc.blocks[1].fold_open);
        // tautan summary tampil walau lipatan tertutup,
        // host asli tampil, userinfo tidak terbawa
        assert_eq!(doc.blocks[2].url, "https://contoh.id/tujuan");
        assert!(doc.blocks[2].fold_path.is_empty());
        assert_eq!(doc.blocks[3].fold_path, [1]);
        assert_eq!(doc.blocks[4].fold_path, [1]);
        assert!(!doc.blocks[4].fold_open);
        assert_eq!(doc.blocks[5].fold_path, [1, 2]);
        // keadaan awal: hanya lipatan open yang terbuka,
        // bersarang tetap tertutup di balik induknya
        let open = reader_open_folds(&doc, &[]);
        assert_eq!(open, [3]);
        assert!(reader_block_visible(&doc.blocks[1], &open));
        assert!(reader_block_visible(&doc.blocks[2], &open));
        assert!(!reader_block_visible(&doc.blocks[3], &open));
        assert!(!reader_block_visible(&doc.blocks[4], &open));
        assert!(reader_block_visible(&doc.blocks[7], &open));
        // pilihan user membuka induk: judul bersarang
        // tampil, isinya menunggu lipatannya sendiri
        let open = reader_open_folds(&doc, &[(1, true)]);
        assert!(reader_block_visible(&doc.blocks[3], &open));
        assert!(reader_block_visible(&doc.blocks[4], &open));
        assert!(!reader_block_visible(&doc.blocks[5], &open));
        let open = reader_open_folds(&doc, &[(1, true), (2, true)]);
        assert!(reader_block_visible(&doc.blocks[5], &open));
        // label chevron buatan UI, summary kosong berlabel UI
        assert_eq!(reader_summary_label("Rincian", false, false), "▸ Rincian");
        assert_eq!(reader_summary_label("Rincian", true, true), "▾ Rincian");
        assert_eq!(reader_summary_label("", false, false), "▸ Rincian");
        assert_eq!(reader_summary_label("", true, true), "▾ Details");
        // summary panjang dipotong batas kata + elipsis
        let panjang = format!(
            "{{\"cmd\":\"reader\",\"id\":1,\"token\":2,\"title\":\"T\",\"blocks\":[             {{\"k\":\"summary\",\"t\":{},\"fid\":1}},             {{\"k\":\"p\",\"t\":\"isi\",\"f\":[1]}}]}}",
            serde_json::to_string(&"kata ".repeat(100)).unwrap()
        );
        let (_, _, doc) = parse_reader_payload(&panjang).unwrap();
        assert_eq!(doc.blocks[0].kind, "summary");
        assert!(doc.blocks[0].text.chars().count() <= READER_MAX_SUMMARY_CHARS);
        assert!(doc.blocks[0].text.ends_with('…'));
        assert!(doc.truncated);
    }

    #[test]
    fn mode_baca_lipatan_yatim_kembar_dan_jalur_rusak() {
        // Payload tidak dipercaya: summary tanpa isi,
        // summary berid kembar, dan summary di luar batas
        // turun jadi paragraf biasa; jalur ke lipatan yang
        // belum ada dibuang supaya isi tidak terjebak
        // tertutup tanpa judul yang bisa diklik.
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[            {\"k\":\"summary\",\"t\":\"Tanpa isi\",\"fid\":1}            ,{\"k\":\"p\",\"t\":\"Isi jalur yatim tampil biasa.\",\"f\":[99]}            ,{\"k\":\"summary\",\"t\":\"Lipatan sah\",\"fid\":2}            ,{\"k\":\"p\",\"t\":\"Isi sah.\",\"f\":[2]}            ,{\"k\":\"summary\",\"t\":\"Id kembar\",\"fid\":2}            ,{\"k\":\"summary\",\"t\":\"Id nol\",\"fid\":0}            ,{\"k\":\"summary\",\"t\":\"\",\"fid\":3}            ,{\"k\":\"p\",\"t\":\"Isi sebelum judulnya.\",\"f\":[4]}            ,{\"k\":\"summary\",\"t\":\"Judul telat\",\"fid\":4}            ,{\"k\":\"p\",\"t\":\"Isi sesudah judul.\",\"f\":[4]}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        // summary kosong tanpa isi dibuang sekalian
        assert_eq!(
            kinds,
            ["p", "p", "summary", "p", "p", "p", "p", "summary", "p"]
        );
        assert_eq!(doc.blocks[0].text, "Tanpa isi");
        assert!(doc.blocks[1].fold_path.is_empty());
        assert_eq!(doc.blocks[3].fold_path, [2]);
        assert!(doc.blocks[6].fold_path.is_empty());
        assert_eq!(doc.blocks[8].fold_path, [4]);
        // field lipatan blok bukan summary dibersihkan
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[            {\"k\":\"p\",\"t\":\"Paragraf titipan field.\",\"fid\":5,\"open\":true}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        assert_eq!(doc.blocks[0].fold_id, 0);
        assert!(!doc.blocks[0].fold_open);
    }

    #[test]
    fn mode_baca_lipatan_tertutup_tidak_bocor_ke_daftar_isi_dan_catatan() {
        // Heading, tautan, gambar, dl, blockquote, dan
        // penanda/isi catatan di lipatan tertutup tidak
        // tampil dan tidak masuk daftar isi/daftar catatan
        // sebelum dibuka; begitu dibuka semuanya masuk
        // tanpa dobel. Isi lipatan tetap menghitung ambang
        // ketersediaan, judul summary tidak.
        let mut blocks: Vec<ReaderBlock> = Vec::new();
        fn blok(kind: &str, text: &str, path: &[usize]) -> ReaderBlock {
            ReaderBlock {
                kind: kind.into(),
                text: text.into(),
                fold_path: path.to_vec(),
                ..Default::default()
            }
        }
        for i in 1..=3 {
            blocks.push(blok("h2", &format!("Heading luar {i}"), &[]));
            blocks.push(blok("p", &"Paragraf luar yang panjang. ".repeat(8), &[]));
        }
        blocks.push(ReaderBlock {
            kind: "summary".into(),
            text: "Lipatan".into(),
            fold_id: 1,
            ..Default::default()
        });
        blocks.push(blok("h2", "Heading di lipatan", &[1]));
        blocks.push(blok("a", "tautan lipatan", &[1]));
        blocks.push(blok("img", "gambar lipatan", &[1]));
        blocks.push(blok("dt", "Istilah lipatan", &[1]));
        blocks.push(blok("dd", "Definisi lipatan", &[1]));
        blocks.push(blok("blockquote", "Kutipan lipatan", &[1]));
        blocks.push(ReaderBlock {
            kind: "fnref".into(),
            note_id: "fn1".into(),
            fold_path: vec![1],
            ..Default::default()
        });
        blocks.push(ReaderBlock {
            kind: "fn".into(),
            text: "Catatan di lipatan".into(),
            note_id: "fn1".into(),
            fold_path: vec![1],
            ..Default::default()
        });
        let doc = ReaderDoc {
            title: "Judul".into(),
            blocks,
            ..Default::default()
        };
        assert!(reader_available(&doc));
        // tertutup: daftar isi belum tampil (3 heading
        // tampil di bawah ambang 4), catatan tidak bocor,
        // semua blok isi lipatan tidak tampil
        assert!(reader_toc_entries_visible(&doc, &[]).is_empty());
        assert!(reader_notes_visible(&doc, &[]).is_empty());
        for b in doc.blocks.iter().filter(|b| !b.fold_path.is_empty()) {
            assert!(!reader_block_visible(b, &[]), "{}", b.kind);
        }
        // dibuka: heading keempat masuk daftar isi,
        // catatan berpasangan, isi tampil semua sekali
        let toc = reader_toc_entries_visible(&doc, &[1]);
        assert_eq!(toc.len(), 4);
        assert_eq!(toc[3].text, "Heading di lipatan");
        let notes = reader_notes_visible(&doc, &[1]);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].number, 1);
        // ambang: artikel yang isinya di lipatan tertutup
        // tetap layak (bisa dibuka), summary saja tidak
        let doc_lipatan = ReaderDoc {
            blocks: vec![
                ReaderBlock {
                    kind: "summary".into(),
                    text: "Judul lipatan".into(),
                    fold_id: 1,
                    ..Default::default()
                },
                ReaderBlock {
                    kind: "p".into(),
                    text: "x".repeat(200),
                    fold_path: vec![1],
                    ..Default::default()
                },
                ReaderBlock {
                    kind: "p".into(),
                    text: "y".repeat(200),
                    fold_path: vec![1],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert!(reader_available(&doc_lipatan));
        let doc_summary_saja = ReaderDoc {
            blocks: vec![ReaderBlock {
                kind: "summary".into(),
                text: "s".repeat(500),
                fold_id: 1,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(!reader_available(&doc_summary_saja));
    }

    #[test]
    fn mode_baca_lipatan_script_summary_anak_pertama() {
        // Script ekstraksi: hanya summary anak pertama
        // details yang jadi judul lipatan, isi membawa
        // jalur lipatannya, summary tambahan/bukan anak
        // pertama dan details tanpa summary tampil biasa,
        // tautan summary terpisah dari lipatan, isi
        // tertutup dibaca tanpa mengubah halaman.
        let script = reader_extract_script(7, 42);
        for wajib in [
            "details,summary",
            "firstElementChild",
            "foldIdOf",
            "foldPathOf",
            "visibleReader",
            "summaryEmits",
            "emitTextBlock('summary'",
            "fid:foldIdOf(sumDet)",
            "open:!!sumDet.open",
            "currentFoldPath",
            "directText",
            "closedDetailsAncestor",
        ] {
            assert!(script.contains(wajib), "{wajib}");
        }
        // halaman tidak diubah buat membuka lipatan:
        // atribut open details tidak pernah disetel script
        for terlarang in [".open=true", ".open = true", "setAttribute('open'"] {
            assert!(!script.contains(terlarang), "{terlarang}");
        }
    }

    #[test]
    fn mode_baca_address_blok_kontak_baris_dan_label() {
        // Address sederhana jadi blok kontak: baris-baris
        // dipertahankan, baris kosong dan indentasi halaman
        // dibuang, bidi/kontrol dibuang host, label kepala
        // buatan UI di luar isi. Tautan http/https di
        // dalamnya baris a sesudahnya dengan host asli dan
        // userinfo dibuang; mailto/tel tidak pernah jadi
        // tautan bisa diklik (teksnya tetap di kontak).
        let body = format!(
            "{{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[\
             {{\"k\":\"p\",\"t\":\"Pembuka artikel.\"}},\
             {{\"k\":\"address\",\"t\":{}}},\
             {{\"k\":\"a\",\"t\":\"situs contoh\",\"u\":\"https://user:secret@contoh.id/kontak\"}},\
             {{\"k\":\"address\",\"t\":{}}}]}}",
            serde_json::to_string(
                "  Redaksi Contoh\u{202e}\u{0007}\n\n  Jalan Merdeka 1  \nKota Contoh\nredaksi@contoh.id"
            )
            .unwrap(),
            serde_json::to_string(
                "Redaksi Contoh\nJalan Merdeka 1\nKota Contoh\nredaksi@contoh.id"
            )
            .unwrap()
        );
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        // dua blok kontak berteks sama tidak didedupe
        assert_eq!(kinds, ["p", "address", "a", "address"]);
        assert_eq!(
            doc.blocks[1].text,
            "Redaksi Contoh\nJalan Merdeka 1\nKota Contoh\nredaksi@contoh.id"
        );
        assert_eq!(doc.blocks[1].text, doc.blocks[3].text);
        assert_eq!(doc.blocks[2].url, "https://contoh.id/kontak");
        assert_eq!(reader_address_label(false), "Kontak");
        assert_eq!(reader_address_label(true), "Contact");
        // mailto/tel dan skema lain bukan tautan mode baca
        assert!(reader_link_url("mailto:redaksi@contoh.id").is_none());
        assert!(reader_link_url("tel:+62215550100").is_none());
        // batas baris, per baris, dan total di host
        let banyak_baris = (1..=20)
            .map(|i| format!("Baris kontak {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let (teks, potong) = normalize_reader_address_text(&banyak_baris);
        assert!(potong);
        assert_eq!(teks.lines().count(), READER_MAX_ADDRESS_LINES);
        let (teks, potong) =
            normalize_reader_address_text(&"x".repeat(2_000));
        assert!(potong);
        assert!(teks.chars().count() <= READER_MAX_ADDRESS_CHARS);
        assert!(teks.ends_with('…'));
        let (teks, potong) = normalize_reader_address_text(
            &format!("{}\n{}", "a".repeat(400), "b".repeat(400)),
        );
        assert!(potong);
        for line in teks.lines() {
            assert!(line.chars().count() <= READER_MAX_ADDRESS_LINE_CHARS);
        }
        // blok kontak tidak menghitung ambang ketersediaan
        let doc_kontak_saja = ReaderDoc {
            blocks: vec![
                ReaderBlock {
                    kind: "address".into(),
                    text: "x".repeat(500),
                    ..Default::default()
                },
                ReaderBlock {
                    kind: "address".into(),
                    text: "y".repeat(500),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert!(!reader_available(&doc_kontak_saja));
        // address di lipatan tertutup tidak tampil sebelum
        // dibuka, tampil di posisinya sesudah dibuka
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[\
            {\"k\":\"summary\",\"t\":\"Kontak redaksi\",\"fid\":1},\
            {\"k\":\"address\",\"t\":\"Redaksi Contoh\\nKota Contoh\",\"f\":[1]},\
            {\"k\":\"a\",\"t\":\"situs\",\"u\":\"https://contoh.id/\",\"f\":[1]}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        assert_eq!(doc.blocks[1].kind, "address");
        assert_eq!(doc.blocks[1].fold_path, [1]);
        assert!(!reader_block_visible(&doc.blocks[1], &[]));
        assert!(!reader_block_visible(&doc.blocks[2], &[]));
        assert!(reader_block_visible(&doc.blocks[1], &[1]));
        assert!(reader_block_visible(&doc.blocks[2], &[1]));
        // blok kontak di antara dt/dd tidak memutus kelompok
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("dt", "Redaksi"),
            ("address", "Jalan Merdeka 1\nKota Contoh"),
            ("dd", "Alamat redaksi contoh."),
        ]))
        .unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["dt", "address", "dd"]);
    }

    #[test]
    fn mode_baca_address_script_sederhana_dan_turun_paragraf() {
        // Script ekstraksi: address ikut dipindai, yang
        // sederhana jadi blok kontak berbaris, yang di
        // footer/nav/junk atau bersarang aneh turun
        // paragraf biasa, address dt/dd ditunda sesudah
        // daftarnya, dan tidak ada penanganan mailto/tel
        // sebagai tautan bisa diklik.
        let script = reader_extract_script(7, 42);
        for wajib in [
            "details,summary,address",
            "addressSimple",
            "addressText",
            "emitAddress",
            "doneAddress",
            "deferredAddress",
            "dlEmittable",
            "forceAddrP",
            "closest('li,blockquote,figure')",
            "simple?'address':'p'",
        ] {
            assert!(script.contains(wajib), "{wajib}");
        }
        for terlarang in ["mailto", "tel:"] {
            assert!(!script.contains(terlarang), "{terlarang}");
        }
    }

    #[test]
    fn mode_baca_tabel_sederhana_caption_header_dan_sel_kosong() {
        // Tabel data sederhana satu blok utuh: caption isi
        // halaman disanitasi host (bidi dibuang) dan tetap
        // teks caption, th dibedakan dari td, scope sah
        // dipertahankan dan scope tidak sah/td dibuang, sel
        // kosong tetap di posisi kolomnya, baris tidak rata
        // dirapikan sel kosong tanpa mengarang isi, gambar
        // di sel penanda teks ringkas dari alt-nya.
        let tabel = serde_json::json!({
            "k": "table",
            "c": "Harga\u{202e} pasar\u{0007}",
            "rows": [
                {"cells": [
                    {"t": "Nama", "h": true, "s": "col"},
                    {"t": "Harga", "h": true, "s": "COL"},
                    {"t": "Catatan", "h": true, "s": "jahat"}
                ]},
                {"cells": [
                    {"t": "Beras"},
                    {"t": "12000", "s": "col"},
                    {"t": ""}
                ]},
                {"cells": [
                    {"t": "Gula", "h": true, "s": "row"},
                    {"t": "15000"}
                ]},
                {"cells": [
                    {"t": "", "alts": ["Timbangan\u{202e} pasar"]},
                    {"t": "x"},
                    {"t": "y"}
                ]}
            ]
        });
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42, "title": "Judul",
            "blocks": [
                {"k": "p", "t": "Pembuka artikel."},
                tabel.clone(),
                {"k": "a", "t": "sumber harga",
                 "u": "https://user:secret@contoh.id/harga"},
                {"k": "a", "t": "redaksi@contoh.id",
                 "u": "mailto:redaksi@contoh.id"},
                tabel
            ]
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        // mailto tidak jadi tautan bisa diklik, dua tabel
        // berurutan ber-isi sama tidak didedupe
        assert_eq!(kinds, ["p", "table", "a", "table"]);
        assert_eq!(doc.blocks[2].url, "https://contoh.id/harga");
        let blok = &doc.blocks[1];
        assert_eq!(blok.table_caption, "Harga pasar");
        assert_eq!(blok.table_rows.len(), 4);
        assert!(blok.table_rows[0].cells.iter().all(|c| c.header));
        assert_eq!(blok.table_rows[0].cells[0].scope, "col");
        assert_eq!(blok.table_rows[0].cells[1].scope, "col");
        assert_eq!(blok.table_rows[0].cells[2].scope, "");
        assert!(!blok.table_rows[1].cells[1].header);
        assert_eq!(blok.table_rows[1].cells[1].scope, "");
        // baris pendek dirapikan ke 3 kolom sel kosong
        assert_eq!(blok.table_rows[2].cells.len(), 3);
        assert_eq!(blok.table_rows[2].cells[2].text, "");
        assert_eq!(blok.table_rows[2].cells[0].scope, "row");
        let (label, header) =
            reader_table_row_label(&blok.table_rows[0], false);
        assert_eq!(label, "Nama | Harga | Catatan");
        assert!(header);
        let (label, header) =
            reader_table_row_label(&blok.table_rows[1], false);
        assert_eq!(label, "Beras | 12000 | (kosong)");
        assert!(!header);
        // th di baris campuran dibedakan kurung sudut UI
        let (label, _) = reader_table_row_label(&blok.table_rows[2], true);
        assert_eq!(label, "«Gula» | 15000 | (empty)");
        let (label, _) = reader_table_row_label(&blok.table_rows[3], false);
        assert_eq!(label, "[gambar dihilangkan: Timbangan pasar] | x | y");
        let (label, _) = reader_table_row_label(&blok.table_rows[3], true);
        assert!(label.starts_with("[image omitted: Timbangan pasar]"));
        // tabel tanpa baris ber-isi turun jadi paragraf
        // caption-nya, tabel kosong sama sekali dibuang
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42, "title": "Judul",
            "blocks": [
                {"k": "table", "c": "Caption saja", "rows": []},
                {"k": "table", "c": "", "rows": [
                    {"cells": [{"t": ""}, {"t": ""}]},
                    {"cells": [{"t": ""}, {"t": ""}]}
                ]},
                {"k": "table", "c": "Caption kosong isi", "rows": [
                    {"cells": [{"t": ""}, {"t": ""}]}
                ]}
            ]
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["p", "p"]);
        assert_eq!(doc.blocks[0].text, "Caption saja");
        assert_eq!(doc.blocks[1].text, "Caption kosong isi");
        // tabel di lipatan tertutup tidak bocor, tampil
        // sesudah dibuka; tabel di antara dt/dd tidak
        // memutus kelompok definisi
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42, "title": "Judul",
            "blocks": [
                {"k": "summary", "t": "Data harga", "fid": 1},
                {"k": "table", "c": "Harga", "f": [1], "rows": [
                    {"cells": [{"t": "Nama", "h": true}, {"t": "Harga", "h": true}]},
                    {"cells": [{"t": "Beras"}, {"t": "12000"}]}
                ]},
                {"k": "a", "t": "sumber", "u": "https://contoh.id/", "f": [1]},
                {"k": "dt", "t": "Beras"},
                {"k": "table", "c": "", "rows": [
                    {"cells": [{"t": "A"}, {"t": "B"}]},
                    {"cells": [{"t": "1"}, {"t": "2"}]}
                ]},
                {"k": "dd", "t": "Bahan pokok."}
            ]
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        assert_eq!(doc.blocks[1].kind, "table");
        assert!(!reader_block_visible(&doc.blocks[1], &[]));
        assert!(!reader_block_visible(&doc.blocks[2], &[]));
        assert!(reader_block_visible(&doc.blocks[1], &[1]));
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["summary", "table", "a", "dt", "table", "dd"]);
    }

    #[test]
    fn mode_baca_tabel_batas_baris_kolom_sel_dan_ketersediaan() {
        // Batas per tabel mana yang tercapai dulu di host:
        // 100 baris, 12 kolom, 1.000 sel; caption dan sel
        // dibatasi panjangnya dengan elipsis.
        let buat = |rows: usize, cols: usize| {
            let raw_rows: Vec<serde_json::Value> = (0..rows)
                .map(|r| {
                    serde_json::json!({"cells": (0..cols)
                        .map(|c| serde_json::json!({"t": format!("{r}-{c}")}))
                        .collect::<Vec<_>>()})
                })
                .collect();
            serde_json::json!({
                "cmd": "reader", "id": 7, "token": 42, "title": "Judul",
                "blocks": [{"k": "table", "c": "Data", "rows": raw_rows}]
            })
            .to_string()
        };
        let (_, _, doc) = parse_reader_payload(&buat(150, 2)).unwrap();
        assert_eq!(doc.blocks[0].table_rows.len(), READER_MAX_TABLE_ROWS);
        assert!(doc.truncated);
        let (_, _, doc) = parse_reader_payload(&buat(3, 20)).unwrap();
        assert_eq!(
            doc.blocks[0].table_rows[0].cells.len(),
            READER_MAX_TABLE_COLS
        );
        assert!(doc.truncated);
        let (_, _, doc) = parse_reader_payload(&buat(100, 12)).unwrap();
        // 83 baris penuh (996 sel) + baris ke-84 berisi 4
        // sel asli lalu dirapikan kosong ke 12 kolom
        assert_eq!(doc.blocks[0].table_rows.len(), 84);
        assert_eq!(doc.blocks[0].table_rows[83].cells[3].text, "83-3");
        assert_eq!(doc.blocks[0].table_rows[83].cells[4].text, "");
        assert!(doc.truncated);
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42, "title": "Judul",
            "blocks": [{"k": "table", "c": "c".repeat(500), "rows": [
                {"cells": [{"t": "x".repeat(2000)}, {"t": "y"}]},
                {"cells": [{"t": "a"}, {"t": "b"}]}
            ]}]
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        assert_eq!(
            doc.blocks[0].table_caption.chars().count(),
            READER_MAX_TABLE_CAPTION_CHARS
        );
        assert!(doc.blocks[0].table_caption.ends_with('…'));
        assert_eq!(
            doc.blocks[0].table_rows[0].cells[0].text.chars().count(),
            READER_MAX_TABLE_CELL_CHARS
        );
        assert!(doc.truncated);
        // bentuk rata tabel menghitung total ketersediaan
        // tapi tabelnya bukan blok paragraf
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42, "title": "Judul",
            "blocks": [
                {"k": "p", "t": "a".repeat(100)},
                {"k": "p", "t": "b".repeat(100)},
                {"k": "table", "c": "", "rows": [
                    {"cells": [{"t": "x".repeat(150)}, {"t": "y".repeat(150)}]},
                    {"cells": [{"t": "1"}, {"t": "2"}]}
                ]}
            ]
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        assert!(reader_available(&doc));
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42, "title": "Judul",
            "blocks": [
                {"k": "p", "t": "a".repeat(500)},
                {"k": "table", "c": "", "rows": [
                    {"cells": [{"t": "x".repeat(300)}, {"t": "y".repeat(300)}]},
                    {"cells": [{"t": "1"}, {"t": "2"}]}
                ]}
            ]
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        assert!(!reader_available(&doc));
    }

    #[test]
    fn mode_baca_tabel_script_sederhana_dan_turun_paragraf() {
        // Script ekstraksi: tabel ikut dipindai sekali
        // sebagai blok utuh, isi tabel yang sudah dipanen
        // tidak jadi blok lepas lagi, tabel layout/
        // kompleks/bersarang turun paragraf per baris,
        // gambar di sel penanda alt, tautan caption/sel
        // baris a sesudahnya, dan tidak ada penanganan
        // mailto/tel sebagai tautan bisa diklik.
        let script = reader_extract_script(7, 42);
        for wajib in [
            "caption,tr,table,dl",
            "emitTable",
            "doneTables",
            "tableCellData",
            "tableImgMarker",
            "role!=='presentation'",
            "tbl.querySelector('table')",
            "scanCell.colSpan>1||scanCell.rowSpan>1",
            "complexSel",
            "k:'table'",
            "pushLinks(rowEls[pi])",
            "pushFnRefs(tbl)",
            "closest('li,blockquote,dt,dd,figcaption,pre",
            "linkTextLen>totalTextLen*0.6",
        ] {
            assert!(script.contains(wajib), "{wajib}");
        }
        for terlarang in ["mailto", "tel:"] {
            assert!(!script.contains(terlarang), "{terlarang}");
        }
    }

    #[test]
    fn mode_baca_hr_pemisah_visual_tanpa_label_halaman() {
        // Hr jadi blok pemisah berteks selalu kosong di
        // posisi dokumennya: teks/atribut titipan payload
        // dibuang host, yang berurutan diringkas satu,
        // yang di awal/akhir dibuang, dan paragraf berteks
        // sama di dua sisi pemisah tidak didedupe.
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42, "title": "Judul",
            "blocks": [
                {"k": "hr", "t": "--- awal ---"},
                {"k": "p", "t": "Bagian pertama."},
                {"k": "hr", "t": "--- Sistem ---",
                 "title": "Label jahat", "aria-label": "Sistem",
                 "class": "separator", "id": "hr1",
                 "style": "color:red"},
                {"k": "hr"},
                {"k": "hr", "t": "***"},
                {"k": "p", "t": "Bagian pertama."},
                {"k": "h2", "t": "Bab dua"},
                {"k": "hr"},
                {"k": "p", "t": "Bagian kedua."},
                {"k": "hr"}
            ]
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["p", "hr", "p", "h2", "hr", "p"]);
        for b in doc.blocks.iter().filter(|b| b.kind == "hr") {
            assert_eq!(b.text, "");
            assert_eq!(b.url, "");
            assert_eq!(b.note_id, "");
            assert_eq!(b.image_count, 0);
            assert!(b.table_rows.is_empty());
        }
        // hr tidak masuk daftar isi: hanya heading h2-h6,
        // dan ambang daftar isi tidak terbantu pemisah
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42, "title": "Judul",
            "blocks": [
                {"k": "h2", "t": "Satu"}, {"k": "hr"},
                {"k": "h2", "t": "Dua"}, {"k": "hr"},
                {"k": "h2", "t": "Tiga"}, {"k": "hr"},
                {"k": "h2", "t": "Empat"},
                {"k": "p", "t": "Isi sesudah heading."}
            ]
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        let toc = reader_toc_entries(&doc);
        assert_eq!(toc.len(), 4);
        assert!(toc.iter().all(|e| doc.blocks[e.block_index].kind == "h2"));
        // hr tidak masuk daftar catatan dan tidak memutus
        // pasangan penanda-catatan
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42, "title": "Judul",
            "blocks": [
                {"k": "p", "t": "Klaim dengan catatan."},
                {"k": "fnref", "id": "cat1"},
                {"k": "hr"},
                {"k": "p", "t": "Paragraf berikutnya."},
                {"k": "fn", "t": "Isi catatan.", "id": "cat1"}
            ]
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        let notes = reader_notes(&doc);
        assert_eq!(notes.len(), 1);
        assert_eq!(doc.blocks[notes[0].note_block_index].kind, "fn");
        // hr di antara dt/dd tidak memutus kelompok
        // definisi, hr di antara kutipan dan atribusinya
        // tidak memutus baris sumbernya
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42, "title": "Judul",
            "blocks": [
                {"k": "dt", "t": "Beras"},
                {"k": "hr"},
                {"k": "dd", "t": "Bahan pokok."},
                {"k": "blockquote", "t": "Kutipan."},
                {"k": "hr"},
                {"k": "qcite", "t": "Ani"},
                {"k": "p", "t": "Penutup."}
            ]
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["dt", "hr", "dd", "blockquote", "qcite", "hr", "p"]
        );
        // pemisah bukan blok paragraf dan tidak menghitung
        // total ketersediaan
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42, "title": "Judul",
            "blocks": [
                {"k": "p", "t": "a".repeat(150)},
                {"k": "hr"},
                {"k": "p", "t": "b".repeat(150)},
                {"k": "hr"},
                {"k": "p", "t": "c".repeat(99)}
            ]
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        assert!(!reader_available(&doc));
    }

    #[test]
    fn mode_baca_hr_lipatan_awal_akhir_dan_batas() {
        // Hr di dalam lipatan tertutup tidak bocor, tampil
        // di posisinya sesudah dibuka; hr pertama/terakhir
        // isi lipatan dibuang, hr berurutan beda jalur
        // lipatan diringkas ke yang terdangkal.
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42, "title": "Judul",
            "blocks": [
                {"k": "p", "t": "Pembuka."},
                {"k": "summary", "t": "Rincian", "fid": 1},
                {"k": "hr", "f": [1]},
                {"k": "p", "t": "Isi lipatan satu.", "f": [1]},
                {"k": "hr", "f": [1]},
                {"k": "p", "t": "Isi lipatan dua.", "f": [1]},
                {"k": "hr", "f": [1]},
                {"k": "hr"},
                {"k": "p", "t": "Penutup."}
            ]
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        // hr awal/akhir isi lipatan dibuang; hr akhir
        // lipatan + hr sesudah details diringkas satu
        // pemisah jalur luar, jadi tetap tampil saat
        // lipatan tertutup dan tetap satu saat dibuka
        assert_eq!(
            kinds,
            ["p", "summary", "p", "hr", "p", "hr", "p"]
        );
        assert_eq!(doc.blocks[3].fold_path, vec![1]);
        assert!(doc.blocks[5].fold_path.is_empty());
        assert!(!reader_block_visible(&doc.blocks[3], &[]));
        assert!(reader_block_visible(&doc.blocks[3], &[1]));
        assert!(reader_block_visible(&doc.blocks[5], &[]));
        // lipatan yang isinya tinggal pemisah bukan
        // lipatan: pemisahnya dibuang dan summary-nya
        // turun jadi paragraf biasa
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42, "title": "Judul",
            "blocks": [
                {"k": "p", "t": "Pembuka."},
                {"k": "summary", "t": "Kosong", "fid": 1},
                {"k": "hr", "f": [1]},
                {"k": "p", "t": "Penutup."}
            ]
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["p", "p", "p"]);
        // batas jumlah pemisah yang dipertahankan
        let mut blocks = vec![serde_json::json!({"k": "p", "t": "Awal."})];
        for i in 0..(READER_MAX_SEPARATORS + 5) {
            blocks.push(serde_json::json!({"k": "hr"}));
            blocks.push(serde_json::json!({
                "k": "p", "t": format!("Bagian {i}.")
            }));
        }
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42, "title": "Judul",
            "blocks": blocks
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        assert_eq!(
            doc.blocks.iter().filter(|b| b.kind == "hr").count(),
            READER_MAX_SEPARATORS
        );
        assert!(doc.truncated);
    }

    #[test]
    fn mode_baca_hr_script_posisi_dan_yang_dilewati() {
        // Script ekstraksi: hr ikut dipindai di posisi
        // dokumennya, atribut hr-nya tidak dibaca jadi
        // label (title/aria-label hanya dibaca
        // mediaCompanion buat teks pendamping media),
        // yang berurutan/awal diringkas sebagai penghemat
        // payload, hr di wadah rata/junk/presentation
        // dilewati, hr di sel tabel kompleks ikut barisnya,
        // dan hr di dl/dt/dd tidak memutus definisi.
        let script = reader_extract_script(7, 42);
        for wajib in [
            "summary,address,hr",
            "emitSeparator",
            "separatorCount>=300",
            "k:'hr',t:''",
            "hrole==='presentation'||hrole==='none'",
            "closest('figure,figcaption,pre,table,tr,td,th,caption",
            "figure,img,blockquote,address,hr",
            "captionHr",
            "rowHr",
            "emitSeparator(tbl)",
            "kt==='dt'||kt==='dd'||kt==='p'||kt==='hr'",
            "en.kind==='hr'",
        ] {
            assert!(script.contains(wajib), "{wajib}");
        }
        for terlarang in [
            "hr.getAttribute('title')",
            "hr.getAttribute('aria-label')",
            "mailto",
            "tel:",
        ] {
            assert!(!script.contains(terlarang), "{terlarang}");
        }
    }

    #[test]
    fn mode_baca_aside_catatan_samping_label_dan_batas() {
        // Aside artikel sederhana jadi blok catatan
        // samping: isinya disanitasi host (bidi/kontrol
        // dibuang), label kecilnya buatan UI di luar isi,
        // tautan http/https di dalamnya baris a sesudahnya
        // dengan host asli dan userinfo dibuang;
        // mailto/tel tidak pernah jadi tautan bisa diklik.
        let body = format!(
            "{{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[\
             {{\"k\":\"p\",\"t\":\"Pembuka artikel yang cukup panjang buat dibaca.\"}},\
             {{\"k\":\"aside\",\"t\":{}}},\
             {{\"k\":\"a\",\"t\":\"sumber data\",\"u\":\"https://user:secret@contoh.id/data\"}},\
             {{\"k\":\"p\",\"t\":\"Penutup artikel yang juga cukup panjang.\"}}]}}",
            serde_json::to_string(
                "Angka ini\u{202e}\u{0007} berasal dari survei kota tahun lalu."
            )
            .unwrap()
        );
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["p", "aside", "a", "p"]);
        assert_eq!(
            doc.blocks[1].text,
            "Angka ini berasal dari survei kota tahun lalu."
        );
        assert_eq!(doc.blocks[2].url, "https://contoh.id/data");
        assert_eq!(reader_aside_label(false), "Catatan samping");
        assert_eq!(reader_aside_label(true), "Side note");
        assert!(reader_link_url("mailto:redaksi@contoh.id").is_none());
        assert!(reader_link_url("tel:+62215550100").is_none());
        // aside yang mengulang paragraf artikel persis
        // sesudah normalisasi dibuang, di posisi mana pun
        // paragraf aslinya berada; paragrafnya tetap ada
        for blocks in [
            vec![
                ("p", "Kota ini tumbuh cepat sejak pelabuhan dibuka."),
                ("aside", "kota ini tumbuh cepat, sejak pelabuhan dibuka!"),
            ],
            vec![
                ("aside", "Kota ini tumbuh cepat sejak pelabuhan dibuka."),
                ("p", "KOTA INI TUMBUH CEPAT SEJAK PELABUHAN DIBUKA"),
            ],
        ] {
            let (_, _, doc) =
                parse_reader_payload(&reader_payload(&blocks)).unwrap();
            let kinds: Vec<&str> =
                doc.blocks.iter().map(|b| b.kind.as_str()).collect();
            assert_eq!(kinds, ["p"]);
        }
        // dua catatan samping berteks sama yang bukan
        // pengulangan paragraf tetap dua blok
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("p", "Pembuka artikel yang cukup panjang buat dibaca."),
            ("aside", "Catatan tambahan buat pembaca artikel ini."),
            ("aside", "Catatan tambahan buat pembaca artikel ini."),
        ]))
        .unwrap();
        assert_eq!(
            doc.blocks.iter().filter(|b| b.kind == "aside").count(),
            2
        );
        // di bawah ambang editorial dibuang, di atas batas
        // panjang dipotong elipsis di host
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("p", "Pembuka artikel yang cukup panjang buat dibaca."),
            ("aside", "Terlalu pendek."),
        ]))
        .unwrap();
        assert!(doc.blocks.iter().all(|b| b.kind != "aside"));
        let panjang = "kata ".repeat(400);
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("p", "Pembuka artikel yang cukup panjang buat dibaca."),
            ("aside", panjang.trim()),
        ]))
        .unwrap();
        let aside = doc.blocks.iter().find(|b| b.kind == "aside").unwrap();
        assert!(aside.text.chars().count() <= READER_MAX_ASIDE_CHARS);
        assert!(aside.text.ends_with('…'));
        assert!(doc.truncated);
        // jumlah blok catatan samping dibatasi host
        let mut blocks: Vec<serde_json::Value> = vec![serde_json::json!(
            {"k": "p", "t": "Pembuka artikel yang cukup panjang buat dibaca."}
        )];
        for i in 0..(READER_MAX_ASIDES + 5) {
            blocks.push(serde_json::json!({
                "k": "aside",
                "t": format!("Catatan samping nomor {i} buat pembaca.")
            }));
        }
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42,
            "title": "Judul", "blocks": blocks
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        assert_eq!(
            doc.blocks.iter().filter(|b| b.kind == "aside").count(),
            READER_MAX_ASIDES
        );
        assert!(doc.truncated);
        // blok catatan samping tidak menghitung ambang
        // ketersediaan
        let doc_aside_saja = ReaderDoc {
            blocks: vec![
                ReaderBlock {
                    kind: "aside".into(),
                    text: "x".repeat(500),
                    ..Default::default()
                },
                ReaderBlock {
                    kind: "aside".into(),
                    text: "y".repeat(500),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert!(!reader_available(&doc_aside_saja));
        // aside di jalur lipatan tidak tampil sebelum
        // dibuka, tampil di posisinya sesudah dibuka
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[\
            {\"k\":\"summary\",\"t\":\"Rincian tambahan\",\"fid\":1},\
            {\"k\":\"aside\",\"t\":\"Catatan di dalam lipatan artikel ini.\",\"f\":[1]},\
            {\"k\":\"a\",\"t\":\"situs\",\"u\":\"https://contoh.id/\",\"f\":[1]}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        assert_eq!(doc.blocks[1].kind, "aside");
        assert_eq!(doc.blocks[1].fold_path, [1]);
        assert!(!reader_block_visible(&doc.blocks[1], &[]));
        assert!(!reader_block_visible(&doc.blocks[2], &[]));
        assert!(reader_block_visible(&doc.blocks[1], &[1]));
        assert!(reader_block_visible(&doc.blocks[2], &[1]));
        // blok catatan samping di antara dt/dd tidak
        // memutus kelompok definisinya
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("dt", "Pelabuhan"),
            ("aside", "Catatan tambahan buat pembaca artikel ini."),
            ("dd", "Tempat kapal bersandar dan bongkar muat."),
        ]))
        .unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["dt", "aside", "dd"]);
    }

    #[test]
    fn mode_baca_aside_script_sederhana_dan_yang_dibuang() {
        // Script ekstraksi: aside ikut dipindai, hanya
        // yang sederhana langsung di alur artikel utama dan
        // dominan teks editorial singkat yang jadi blok
        // catatan samping; navigasi/komplementer/sidebar/
        // promosi, mayoritas tautan, bersarang aneh, dan
        // aside di details tertutup tetap dibuang, dan
        // tidak ada penanganan mailto/tel sebagai tautan
        // bisa diklik.
        let script = reader_extract_script(7, 42);
        for wajib in [
            "address,hr,aside",
            "asideText",
            "asideQualifies",
            "emitAside",
            "qualifiedAsides",
            "doneAside",
            "role==='complementary'",
            "closedDetailsAncestor(el)",
            "textNoEmbed.length<20||text.length>1000",
            "linkText>text.length*0.5",
            "qualifiedAsides.length>=50",
            "emitTextBlock('aside',t)",
            "el.tagName.toLowerCase()==='aside'&&aSkip===el",
            "summary,address,aside,td,th",
            "root===document.body",
        ] {
            assert!(script.contains(wajib), "{wajib}");
        }
        for terlarang in ["mailto", "tel:"] {
            assert!(!script.contains(terlarang), "{terlarang}");
        }
    }

    #[test]
    fn mode_baca_math_rumus_label_dan_batas() {
        // Rumus MathML display=block/berdiri sendiri jadi
        // blok math: isinya disanitasi host (bidi/kontrol
        // dibuang), label kecilnya buatan UI di luar isi,
        // dan tidak ada baris tautan dari dalam rumus.
        let body = format!(
            "{{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[\
             {{\"k\":\"p\",\"t\":\"Pembuka artikel yang cukup panjang buat dibaca.\"}},\
             {{\"k\":\"math\",\"t\":{}}},\
             {{\"k\":\"p\",\"t\":\"Penutup artikel yang juga cukup panjang.\"}}]}}",
            serde_json::to_string("E\u{202e}\u{0007} = m c^(2)").unwrap()
        );
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["p", "math", "p"]);
        assert_eq!(doc.blocks[1].text, "E = m c^(2)");
        assert_eq!(reader_math_label(false), "Rumus");
        assert_eq!(reader_math_label(true), "Formula");
        assert_eq!(
            reader_math_unreadable_label(false),
            "Rumus tidak terbaca."
        );
        assert_eq!(
            reader_math_unreadable_label(true),
            "Formula could not be read."
        );
        // math kosong tanpa penanda hanya-gambar dibuang
        // tanpa blok kosong; math hanya-gambar berteks
        // kosong dipertahankan buat label UI tidak terbaca
        // dan gambarnya tidak pernah dimuat
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[\
            {\"k\":\"p\",\"t\":\"Pembuka artikel yang cukup panjang buat dibaca.\"},\
            {\"k\":\"math\",\"t\":\"\"},\
            {\"k\":\"math\"},\
            {\"k\":\"math\",\"t\":\"\",\"n\":1},\
            {\"k\":\"p\",\"t\":\"Penutup artikel yang juga cukup panjang.\"}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        let maths: Vec<&ReaderBlock> =
            doc.blocks.iter().filter(|b| b.kind == "math").collect();
        assert_eq!(maths.len(), 1);
        assert!(maths[0].text.is_empty());
        assert_eq!(maths[0].image_count, 1);
        // dua rumus berurutan yang isinya sama tetap dua
        // rumus, tidak didedupe dari teks berurutan
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("p", "Pembuka artikel yang cukup panjang buat dibaca."),
            ("math", "x + y = z"),
            ("math", "x + y = z"),
        ]))
        .unwrap();
        assert_eq!(
            doc.blocks.iter().filter(|b| b.kind == "math").count(),
            2
        );
        // di atas batas panjang dipotong elipsis di host
        let panjang = "x + ".repeat(400);
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("p", "Pembuka artikel yang cukup panjang buat dibaca."),
            ("math", panjang.trim()),
        ]))
        .unwrap();
        let math = doc.blocks.iter().find(|b| b.kind == "math").unwrap();
        assert!(math.text.chars().count() <= READER_MAX_MATH_CHARS);
        assert!(math.text.ends_with('…'));
        assert!(doc.truncated);
        // jumlah blok rumus dibatasi host
        let mut blocks: Vec<serde_json::Value> = vec![serde_json::json!(
            {"k": "p", "t": "Pembuka artikel yang cukup panjang buat dibaca."}
        )];
        for i in 0..(READER_MAX_MATHS + 5) {
            blocks.push(serde_json::json!({
                "k": "math",
                "t": format!("x{i} + y = z")
            }));
        }
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42,
            "title": "Judul", "blocks": blocks
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        assert_eq!(
            doc.blocks.iter().filter(|b| b.kind == "math").count(),
            READER_MAX_MATHS
        );
        assert!(doc.truncated);
        // blok rumus tidak menghitung ambang ketersediaan
        let doc_math_saja = ReaderDoc {
            blocks: vec![
                ReaderBlock {
                    kind: "math".into(),
                    text: "x".repeat(500),
                    ..Default::default()
                },
                ReaderBlock {
                    kind: "math".into(),
                    text: "y".repeat(500),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert!(!reader_available(&doc_math_saja));
        // math di jalur lipatan tidak tampil sebelum
        // dibuka, tampil di posisinya sesudah dibuka
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[\
            {\"k\":\"summary\",\"t\":\"Rincian tambahan\",\"fid\":1},\
            {\"k\":\"math\",\"t\":\"x + y = z\",\"f\":[1]}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        assert_eq!(doc.blocks[1].kind, "math");
        assert_eq!(doc.blocks[1].fold_path, [1]);
        assert!(!reader_block_visible(&doc.blocks[1], &[]));
        assert!(reader_block_visible(&doc.blocks[1], &[1]));
        // blok rumus di antara dt/dd tidak memutus
        // kelompok definisinya
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("dt", "Energi"),
            ("math", "E = m c^(2)"),
            ("dd", "Kemampuan melakukan usaha atau kerja."),
        ]))
        .unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["dt", "math", "dd"]);
    }

    #[test]
    fn mode_baca_math_script_blok_inline_dan_yang_dibuang() {
        // Script ekstraksi: math ikut dipindai, yang
        // display=block/berdiri sendiri jadi blok rumus
        // berlabel UI, yang inline tetap teks sebaris
        // induknya, tautan/annotation-xml di dalamnya teks
        // saja tidak pernah jadi baris klik, math kosong
        // dibuang, math hanya-gambar tidak memuat sumber
        // luar, dan pindai satu math dibatasi node/
        // kedalaman sebelum dirender.
        let script = reader_extract_script(7, 42);
        for wajib in [
            "address,hr,aside,math",
            "mathData",
            "mathInlineText",
            "replaceMathInClone",
            "mathDisplayBlock",
            "mathStandalone",
            "mathVisible",
            "mathHidden",
            "emitMath",
            "emitParagraphWithMath",
            "pHasBlockMath",
            "getAttribute('alttext')",
            "state.nodes>200",
            "depth>12",
            "mathCount>=200",
            "a.closest('math')",
            "aa.closest('math')",
            "annotation-xml",
            "k:'math',t:t",
            "b0.n=1",
            "data.t.length>200",
            "t==='msup'",
            "t==='mfrac'",
            "t==='msqrt'",
        ] {
            assert!(script.contains(wajib), "{wajib}");
        }
        for terlarang in ["mailto", "tel:"] {
            assert!(!script.contains(terlarang), "{terlarang}");
        }
    }

    #[test]
    fn mode_baca_media_penanda_label_dan_batas() {
        // Video/audio berdiri sendiri jadi blok penanda:
        // teks pendampingnya disanitasi host
        // (bidi/kontrol dibuang), label jujur tidak
        // dimuatnya buatan UI di luar isi, dan blok tanpa
        // teks pendamping tetap dipertahankan.
        let body = format!(
            "{{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[\
             {{\"k\":\"p\",\"t\":\"Pembuka artikel yang cukup panjang buat dibaca.\"}},\
             {{\"k\":\"video\",\"t\":{}}},\
             {{\"k\":\"audio\"}},\
             {{\"k\":\"p\",\"t\":\"Penutup artikel yang juga cukup panjang.\"}}]}}",
            serde_json::to_string(
                "Wawancara\u{202e}\u{0007} di pelabuhan pagi ini"
            )
            .unwrap()
        );
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["p", "video", "audio", "p"]);
        assert_eq!(doc.blocks[1].text, "Wawancara di pelabuhan pagi ini");
        assert!(doc.blocks[2].text.is_empty());
        assert_eq!(
            reader_media_placeholder_label("video", false),
            "Video — tidak dimuat di mode baca"
        );
        assert_eq!(
            reader_media_placeholder_label("audio", false),
            "Audio — tidak dimuat di mode baca"
        );
        assert_eq!(
            reader_media_placeholder_label("video", true),
            "Video — not loaded in reader mode"
        );
        assert_eq!(
            reader_media_placeholder_label("audio", true),
            "Audio — not loaded in reader mode"
        );
        assert_eq!(
            reader_media_extra_label(7, false),
            "7 media lain tidak ditampilkan di mode baca"
        );
        assert_eq!(
            reader_media_extra_label(7, true),
            "7 more media items are not shown in reader mode"
        );
        // dua media berurutan berteks pendamping sama
        // tetap dua penanda, tidak didedupe teks berurutan
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("p", "Pembuka artikel yang cukup panjang buat dibaca."),
            ("video", "Cuplikan yang sama"),
            ("video", "Cuplikan yang sama"),
        ]))
        .unwrap();
        assert_eq!(
            doc.blocks.iter().filter(|b| b.kind == "video").count(),
            2
        );
        // teks pendamping yang mengulang paragraf artikel
        // persis dibuang host, blok penandanya tetap ada
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("p", "Kapal berangkat dari pelabuhan pagi ini."),
            ("video", "Kapal berangkat dari pelabuhan pagi ini."),
            ("p", "Penutup artikel yang juga cukup panjang."),
        ]))
        .unwrap();
        let video = doc.blocks.iter().find(|b| b.kind == "video").unwrap();
        assert!(video.text.is_empty());
        // di atas batas panjang dipotong di batas kata
        // dengan elipsis di host
        let panjang = "kata pendamping ".repeat(40);
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("p", "Pembuka artikel yang cukup panjang buat dibaca."),
            ("audio", panjang.trim()),
        ]))
        .unwrap();
        let audio = doc.blocks.iter().find(|b| b.kind == "audio").unwrap();
        assert!(audio.text.chars().count() <= READER_MAX_MEDIA_TEXT_CHARS);
        assert!(audio.text.ends_with('…'));
        assert!(doc.truncated);
        // jumlah blok media dibatasi host dan kelebihannya
        // diringkas satu mediaextra berjumlah kelebihan,
        // teks titipan ringkasannya dibuang
        let mut blocks: Vec<serde_json::Value> = vec![serde_json::json!(
            {"k": "p", "t": "Pembuka artikel yang cukup panjang buat dibaca."}
        )];
        blocks.push(serde_json::json!({
            "k": "mediaextra", "t": "titipan halaman", "n": 3
        }));
        for i in 0..(READER_MAX_MEDIA_BLOCKS + 5) {
            blocks.push(serde_json::json!({
                "k": if i % 2 == 0 { "video" } else { "audio" },
                "t": format!("Media nomor {i}")
            }));
        }
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42,
            "title": "Judul", "blocks": blocks
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        assert_eq!(
            doc.blocks
                .iter()
                .filter(|b| b.kind == "video" || b.kind == "audio")
                .count(),
            READER_MAX_MEDIA_BLOCKS
        );
        let extra: Vec<&ReaderBlock> = doc
            .blocks
            .iter()
            .filter(|b| b.kind == "mediaextra")
            .collect();
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].image_count, 8);
        assert!(extra[0].text.is_empty());
        assert!(doc.truncated);
        // ringkasan berjumlah nol dibuang, jumlah raksasa
        // dibatasi host
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[\
            {\"k\":\"p\",\"t\":\"Pembuka artikel yang cukup panjang buat dibaca.\"},\
            {\"k\":\"mediaextra\",\"n\":0},\
            {\"k\":\"mediaextra\",\"n\":999999}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        let extra: Vec<&ReaderBlock> = doc
            .blocks
            .iter()
            .filter(|b| b.kind == "mediaextra")
            .collect();
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].image_count, READER_MAX_MEDIA_EXTRA);
        // blok penanda media tidak menghitung ambang
        // ketersediaan
        let doc_media_saja = ReaderDoc {
            blocks: vec![
                ReaderBlock {
                    kind: "video".into(),
                    text: "x".repeat(500),
                    ..Default::default()
                },
                ReaderBlock {
                    kind: "audio".into(),
                    text: "y".repeat(500),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert!(!reader_available(&doc_media_saja));
        // media di jalur lipatan tidak tampil sebelum
        // dibuka, tampil di posisinya sesudah dibuka, dan
        // kelebihan di lipatan diringkas di jalur itu saja
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[\
            {\"k\":\"summary\",\"t\":\"Rincian tambahan\",\"fid\":1},\
            {\"k\":\"video\",\"t\":\"Cuplikan di lipatan\",\"f\":[1]}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        assert_eq!(doc.blocks[1].kind, "video");
        assert_eq!(doc.blocks[1].fold_path, [1]);
        assert!(!reader_block_visible(&doc.blocks[1], &[]));
        assert!(reader_block_visible(&doc.blocks[1], &[1]));
        // blok penanda media di antara dt/dd tidak
        // memutus kelompok definisinya
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("dt", "Pelabuhan"),
            ("video", "Cuplikan dermaga"),
            ("dd", "Tempat kapal bersandar dan bongkar muat."),
        ]))
        .unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["dt", "video", "dd"]);
    }

    #[test]
    fn mode_baca_media_script_berdiri_sendiri_inline_dan_yang_dibuang() {
        // Script ekstraksi: video/audio ikut dipindai,
        // yang berdiri sendiri jadi blok penanda berlabel
        // UI, yang inline jadi penanda teks sebaris
        // induknya, media figure menyatu dengan caption
        // sekali, dekoratif/nav/sidebar/promosi/details
        // tertutup dibuang, fallback/track/src/poster
        // tidak pernah dibaca atau jadi baris klik, dan
        // jumlah blok media dibatasi dengan ringkasan
        // kelebihan.
        let script = reader_extract_script(7, 42);
        for wajib in [
            "address,hr,aside,math,video,audio",
            "mediaOk",
            "mediaStandalone",
            "mediaCompanion",
            "mediaInlineText",
            "emitMedia",
            "emitFigure",
            "ownMedia",
            "replaceMediaInClone",
            "doneMedia",
            "mediaCount>=20",
            "k:'mediaextra',t:'',n:0",
            "getAttribute('aria-label')",
            "getAttribute('title')",
            "closedDetailsAncestor(el)",
            "role==='presentation'||role==='none'",
            "hasAttribute('autoplay')",
            "a.closest('video,audio')",
            "aa.closest('video,audio')",
            "c:(fmedia.length||fembeds.length)?'':fcap.slice(0,2000)",
            "emitMedia(fmedia[fm],fm===0&&capForMedia?fcap:'')",
            "figure,img,blockquote,address,hr,video,audio",
        ] {
            assert!(script.contains(wajib), "{wajib}");
        }
        // src media tidak pernah dibaca; satu-satunya
        // getAttribute src di script adalah host sematan
        // (embedHost), dibuktikan tes sematan di bawah.
        for terlarang in [
            "poster",
            "track",
            "srcset",
            "currentSrc",
            "mailto",
            "tel:",
        ] {
            assert!(!script.contains(terlarang), "{terlarang}");
        }
    }


    #[test]
    fn mode_baca_sematan_penanda_host_label_dan_batas() {
        // Iframe/embed/object berdiri sendiri jadi blok
        // penanda: label persis buatan UI, host tujuan
        // http/https saja sebagai teks polos, teks
        // pendamping disanitasi host (bidi/kontrol
        // dibuang, pola kredensial alamat di dalamnya
        // dibuang seluruh userinfo-nya).
        let body = format!(
            "{{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[\
             {{\"k\":\"p\",\"t\":\"Pembuka artikel yang cukup panjang buat dibaca.\"}},\
             {{\"k\":\"embed\",\"t\":{},\"h\":\"Contoh.ID.\"}},\
             {{\"k\":\"embed\"}},\
             {{\"k\":\"p\",\"t\":\"Penutup artikel yang juga cukup panjang.\"}}]}}",
            serde_json::to_string(
                "Peta\u{202e}\u{0007} https://pengguna:rahasia@contoh.id/peta?token=abc di pelabuhan"
            )
            .unwrap()
        );
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["p", "embed", "embed", "p"]);
        assert_eq!(doc.blocks[1].embed_host, "contoh.id");
        assert_eq!(
            doc.blocks[1].text,
            "Peta https://contoh.id/peta?token=abc di pelabuhan"
        );
        assert!(!doc.blocks[1].text.contains("rahasia"));
        assert!(!doc.blocks[1].text.contains("pengguna"));
        assert!(doc.blocks[2].text.is_empty());
        assert!(doc.blocks[2].embed_host.is_empty());
        assert!(doc.blocks[1].url.is_empty());
        assert_eq!(
            reader_embed_placeholder_label(false),
            "Sematan — tidak dimuat di mode baca"
        );
        assert_eq!(
            reader_embed_placeholder_label(true),
            "Embed — not loaded in reader mode"
        );
        assert_eq!(
            reader_embed_extra_label(7, false),
            "7 sematan lain tidak ditampilkan di mode baca"
        );
        assert_eq!(
            reader_embed_extra_label(7, true),
            "7 more embeds are not shown in reader mode"
        );
        // host titipan divalidasi ulang: hanya host ASCII
        // sah yang lolos, alamat penuh/userinfo/path/
        // query/fragment/skema lain gugur jadi kosong
        for (raw, want) in [
            ("contoh.id", "contoh.id"),
            ("XN--BCHER-KVA.example", "xn--bcher-kva.example"),
            ("localhost", "localhost"),
            ("[::1]", "[::1]"),
            ("https://contoh.id/peta", ""),
            ("pengguna:rahasia@contoh.id", ""),
            ("contoh.id/peta?token=abc#frag", ""),
            ("javascript:alert(1)", ""),
            ("data:text/html,halo", ""),
            ("mailto:halo@contoh.id", ""),
            ("tel:+628123456789", ""),
            ("contoh_id.example", ""),
            ("-contoh.example", ""),
            ("contoh-.example", ""),
            ("contoh..example", ""),
            ("%63ontoh.example", ""),
            ("contoh\u{202e}.example", ""),
            ("", ""),
        ] {
            assert_eq!(reader_embed_host(raw), want, "{raw}");
        }
        // dua sematan berurutan berhost/berteks sama tetap
        // dua penanda, tidak didedupe teks berurutan
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[\
            {\"k\":\"p\",\"t\":\"Pembuka artikel yang cukup panjang buat dibaca.\"},\
            {\"k\":\"embed\",\"t\":\"Peta yang sama\",\"h\":\"peta.contoh.id\"},\
            {\"k\":\"embed\",\"t\":\"Peta yang sama\",\"h\":\"peta.contoh.id\"}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        assert_eq!(
            doc.blocks.iter().filter(|b| b.kind == "embed").count(),
            2
        );
        // teks pendamping yang mengulang paragraf artikel
        // persis dibuang host, blok dan hostnya tetap ada
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[\
            {\"k\":\"p\",\"t\":\"Kapal berangkat dari pelabuhan pagi ini.\"},\
            {\"k\":\"embed\",\"t\":\"Kapal berangkat dari pelabuhan pagi ini.\",\"h\":\"peta.contoh.id\"},\
            {\"k\":\"p\",\"t\":\"Penutup artikel yang juga cukup panjang.\"}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        let embed = doc.blocks.iter().find(|b| b.kind == "embed").unwrap();
        assert!(embed.text.is_empty());
        assert_eq!(embed.embed_host, "peta.contoh.id");
        // di atas batas panjang dipotong di batas kata
        // dengan elipsis di host
        let panjang = "kata pendamping ".repeat(40);
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("p", "Pembuka artikel yang cukup panjang buat dibaca."),
            ("embed", panjang.trim()),
        ]))
        .unwrap();
        let embed = doc.blocks.iter().find(|b| b.kind == "embed").unwrap();
        assert!(embed.text.chars().count() <= READER_MAX_EMBED_TEXT_CHARS);
        assert!(embed.text.ends_with('…'));
        assert!(doc.truncated);
        // jumlah blok sematan dibatasi host dan
        // kelebihannya diringkas satu embedextra
        // berjumlah kelebihan, teks/host titipan
        // ringkasannya dibuang
        let mut blocks: Vec<serde_json::Value> = vec![serde_json::json!(
            {"k": "p", "t": "Pembuka artikel yang cukup panjang buat dibaca."}
        )];
        blocks.push(serde_json::json!({
            "k": "embedextra", "t": "titipan halaman",
            "h": "titipan.example", "n": 3
        }));
        for i in 0..(READER_MAX_EMBED_BLOCKS + 5) {
            blocks.push(serde_json::json!({
                "k": "embed",
                "t": format!("Sematan nomor {i}"),
                "h": "sematan.contoh.id"
            }));
        }
        let body = serde_json::json!({
            "cmd": "reader", "id": 7, "token": 42,
            "title": "Judul", "blocks": blocks
        })
        .to_string();
        let (_, _, doc) = parse_reader_payload(&body).unwrap();
        assert_eq!(
            doc.blocks.iter().filter(|b| b.kind == "embed").count(),
            READER_MAX_EMBED_BLOCKS
        );
        let extra: Vec<&ReaderBlock> = doc
            .blocks
            .iter()
            .filter(|b| b.kind == "embedextra")
            .collect();
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].image_count, 8);
        assert!(extra[0].text.is_empty());
        assert!(extra[0].embed_host.is_empty());
        assert!(doc.truncated);
        // ringkasan berjumlah nol dibuang, jumlah raksasa
        // dibatasi host
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[\
            {\"k\":\"p\",\"t\":\"Pembuka artikel yang cukup panjang buat dibaca.\"},\
            {\"k\":\"embedextra\",\"n\":0},\
            {\"k\":\"embedextra\",\"n\":999999}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        let extra: Vec<&ReaderBlock> = doc
            .blocks
            .iter()
            .filter(|b| b.kind == "embedextra")
            .collect();
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].image_count, READER_MAX_EMBED_EXTRA);
        // blok penanda sematan tidak menghitung ambang
        // ketersediaan
        let doc_sematan_saja = ReaderDoc {
            blocks: vec![
                ReaderBlock {
                    kind: "embed".into(),
                    text: "x".repeat(500),
                    embed_host: "contoh.id".into(),
                    ..Default::default()
                },
                ReaderBlock {
                    kind: "embedextra".into(),
                    image_count: 3,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert!(!reader_available(&doc_sematan_saja));
        // sematan di jalur lipatan tidak tampil sebelum
        // dibuka, tampil di posisinya sesudah dibuka
        let body = "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"title\":\"Judul\",\"blocks\":[\
            {\"k\":\"summary\",\"t\":\"Rincian tambahan\",\"fid\":1},\
            {\"k\":\"embed\",\"t\":\"Peta di lipatan\",\"h\":\"peta.contoh.id\",\"f\":[1]}]}";
        let (_, _, doc) = parse_reader_payload(body).unwrap();
        assert_eq!(doc.blocks[1].kind, "embed");
        assert_eq!(doc.blocks[1].fold_path, [1]);
        assert!(!reader_block_visible(&doc.blocks[1], &[]));
        assert!(reader_block_visible(&doc.blocks[1], &[1]));
        // blok penanda sematan di antara dt/dd tidak
        // memutus kelompok definisinya
        let (_, _, doc) = parse_reader_payload(&reader_payload(&[
            ("dt", "Pelabuhan"),
            ("embed", "Peta dermaga"),
            ("dd", "Tempat kapal bersandar dan bongkar muat."),
        ]))
        .unwrap();
        let kinds: Vec<&str> =
            doc.blocks.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(kinds, ["dt", "embed", "dd"]);
    }

    #[test]
    fn mode_baca_sematan_script_berdiri_sendiri_inline_dan_yang_dibuang() {
        // Script ekstraksi: iframe/embed/object ikut
        // dipindai, yang berdiri sendiri jadi blok
        // penanda berlabel UI berhost http/https saja,
        // yang inline jadi penanda teks sebaris
        // induknya, sematan figure menyatu dengan
        // caption sekali, dekoratif/nav/sidebar/
        // promosi/details tertutup dibuang, isi srcdoc/
        // fallback tidak pernah dibaca, skema
        // non-http/https tidak menampilkan host/tautan,
        // tautan di dalam/membungkus sematan tidak jadi
        // baris klik, dan jumlah blok sematan dibatasi
        // dengan ringkasan kelebihan.
        let script = reader_extract_script(7, 42);
        for wajib in [
            "video,audio,iframe,embed,object",
            "embedOk",
            "embedStandalone",
            "embedCompanion",
            "embedInlineText",
            "embedHost",
            "emitEmbed",
            "ownEmbeds",
            "replaceEmbedInClone",
            "doneEmbed",
            "embedCount>=20",
            "k:'embedextra',t:'',n:0",
            "k:'embed',t:t,h:h",
            "hasAttribute('srcdoc')",
            "getAttribute(tag==='object'?'data':'src')",
            "u.protocol!=='http:'&&u.protocol!=='https:'",
            "u.hostname",
            "[sematan: ",
            "a.closest('iframe,embed,object')",
            "aa.closest('iframe,embed,object')",
            "c:(fmedia.length||fembeds.length)?'':fcap.slice(0,2000)",
            "emitEmbed(fembeds[fe],fe===0&&!capForMedia?fcap:'')",
            "figure,img,blockquote,address,hr,video,audio,iframe,embed,object",
            "par.closest('iframe,embed,object')",
        ] {
            assert!(script.contains(wajib), "{wajib}");
        }
        for terlarang in [
            "getAttribute('srcdoc')",
            "mailto",
            "tel:",
        ] {
            assert!(!script.contains(terlarang), "{terlarang}");
        }
    }

    #[test]
    fn pip_parse_status_allowlist_dan_batas_payload() {
        for (teks, status) in [
            ("pip_masuk", PipStatus::Masuk),
            ("pip_keluar", PipStatus::Keluar),
            ("tidak_ada_video", PipStatus::TidakAdaVideo),
            ("ditolak", PipStatus::Ditolak),
            ("bingkai_lain", PipStatus::BingkaiLain),
            ("gagal_mulai", PipStatus::GagalMulai),
            ("tidak_tersedia", PipStatus::TidakTersedia),
        ] {
            let body = format!(
                "{{\"src\":\"tab\",\"id\":7,\"cmd\":\"pip\",\"token\":42,\"status\":\"{teks}\"}}"
            );
            assert_eq!(parse_pip_payload(&body), Some((7, 42, status)), "{teks}");
        }
        // field titipan halaman diabaikan total, host hanya
        // menerima enum status pendek
        assert_eq!(
            parse_pip_payload(
                "{\"cmd\":\"pip\",\"id\":7,\"token\":42,\"status\":\"pip_masuk\",\"url\":\"https://contoh.id/\",\"title\":\"Judul\"}"
            ),
            Some((7, 42, PipStatus::Masuk))
        );
        // status di luar allowlist, cmd lain, token nol,
        // id/token hilang, dan bukan JSON semuanya ditolak
        for body in [
            "{\"cmd\":\"pip\",\"id\":7,\"token\":42,\"status\":\"masuk\"}",
            "{\"cmd\":\"pip\",\"id\":7,\"token\":42,\"status\":\"\"}",
            "{\"cmd\":\"reader\",\"id\":7,\"token\":42,\"status\":\"pip_masuk\"}",
            "{\"cmd\":\"pip\",\"id\":7,\"token\":0,\"status\":\"pip_masuk\"}",
            "{\"cmd\":\"pip\",\"token\":42,\"status\":\"pip_masuk\"}",
            "{\"cmd\":\"pip\",\"id\":7,\"status\":\"pip_masuk\"}",
            "{\"cmd\":\"pip\",\"id\":7,\"token\":42}",
            "bukan json",
        ] {
            assert!(parse_pip_payload(body).is_none(), "{body}");
        }
        // payload raksasa ditolak sebelum parse
        let raksasa = format!(
            "{{\"cmd\":\"pip\",\"id\":7,\"token\":42,\"status\":\"pip_masuk\",\"x\":\"{}\"}}",
            "a".repeat(PIP_MAX_PAYLOAD_BYTES)
        );
        assert!(raksasa.len() > PIP_MAX_PAYLOAD_BYTES);
        assert!(parse_pip_payload(&raksasa).is_none());
    }

    #[test]
    fn pip_hasil_basi_dibuang() {
        let pending = Some((42, 7, "https://contoh.id/video"));
        assert!(pip_result_current(
            pending,
            7,
            42,
            Some("https://contoh.id/video")
        ));
        // token/id beda, URL sudah navigasi, tab sudah
        // tertutup, dan tidak ada permintaan pending: basi
        assert!(!pip_result_current(
            pending,
            7,
            41,
            Some("https://contoh.id/video")
        ));
        assert!(!pip_result_current(
            pending,
            8,
            42,
            Some("https://contoh.id/video")
        ));
        assert!(!pip_result_current(
            pending,
            7,
            42,
            Some("https://contoh.id/lain")
        ));
        assert!(!pip_result_current(pending, 7, 42, None));
        assert!(!pip_result_current(
            None,
            7,
            42,
            Some("https://contoh.id/video")
        ));
        assert!(!pip_result_current(
            Some((0, 7, "https://contoh.id/video")),
            7,
            0,
            Some("https://contoh.id/video")
        ));
    }

    #[test]
    fn pip_label_jujur_dua_bahasa() {
        assert_eq!(
            pip_label(PipStatus::TidakAdaVideo, false),
            Some("Tidak ada video di halaman ini")
        );
        assert_eq!(
            pip_label(PipStatus::TidakAdaVideo, true),
            Some("No video on this page")
        );
        assert_eq!(
            pip_label(PipStatus::Ditolak, false),
            Some("Picture-in-picture tidak diizinkan situs")
        );
        assert_eq!(
            pip_label(PipStatus::Ditolak, true),
            Some("Picture-in-picture is not allowed by this site")
        );
        assert_eq!(
            pip_label(PipStatus::BingkaiLain, false),
            Some(
                "Video di dalam bingkai situs lain tidak bisa dibuka sebagai picture-in-picture dari sini."
            )
        );
        assert!(pip_label(PipStatus::BingkaiLain, true)
            .unwrap()
            .contains("another site's frame"));
        assert_eq!(
            pip_label(PipStatus::GagalMulai, false),
            Some("Picture-in-picture tidak bisa dimulai untuk video ini.")
        );
        assert_eq!(
            pip_label(PipStatus::GagalMulai, true),
            Some("Picture-in-picture could not be started for this video.")
        );
        assert_eq!(
            pip_label(PipStatus::TidakTersedia, false),
            Some("Picture-in-picture tidak tersedia di halaman ini")
        );
        assert_eq!(
            pip_label(PipStatus::TidakTersedia, true),
            Some("Picture-in-picture is not available on this page")
        );
        // masuk/keluar tanpa toast, jendelanya sendiri tampil
        assert_eq!(pip_label(PipStatus::Masuk, false), None);
        assert_eq!(pip_label(PipStatus::Keluar, true), None);
    }

    #[test]
    fn pip_script_toggle_kandidat_dan_tanpa_paksa() {
        let script = pip_script(7, 42);
        assert!(script.contains("var ID=7,TOKEN=42;"));
        assert!(script.contains("window.ipc.postMessage"));
        // toggle: sudah PiP berarti keluar, bukan PiP kedua
        assert!(script.contains("pictureInPictureElement"));
        assert!(script.contains("exitPictureInPicture"));
        assert!(script.contains("requestPictureInPicture"));
        // kandidat diputar/jeda, siap, terlihat, terbesar
        assert!(script.contains("!v.paused&&!v.ended"));
        assert!(script.contains("v.readyState<2"));
        assert!(script.contains("getBoundingClientRect"));
        // disablePictureInPicture dilewati, tidak dipaksa
        assert!(script.contains("v.disablePictureInPicture"));
        // iframe se-origin terbatas, lintas origin tidak
        // ditembus; hasil hanya enum status pendek
        assert!(script.contains("contentDocument"));
        // prioritas kandidat main terlihat, main di luar
        // layar, lalu jeda terlihat; jeda tak terlihat
        // tidak pernah dipilih
        assert!(script.contains(
            "var target=bestPlaying||bestOffscreen||bestPaused;"
        ));
        assert!(script.contains("area>0&&area>bestPausedArea"));
        assert!(script.contains("anyVideo&&!anyLayak&&!crossOrigin"));
        assert!(script.contains("!anyVideo&&crossOrigin"));
        for status in [
            "pip_masuk",
            "pip_keluar",
            "tidak_ada_video",
            "ditolak",
            "bingkai_lain",
            "gagal_mulai",
            "tidak_tersedia",
        ] {
            assert!(script.contains(status), "{status}");
        }
        assert!(script.contains("leavepictureinpicture"));
        // tidak mengunduh, tidak menyalin src, tidak
        // menghapus atribut penolakan situs, tidak mengubah
        // halaman selain PiP itu sendiri
        for terlarang in [
            "fetch",
            "XMLHttpRequest",
            "removeAttribute",
            "disablePictureInPicture=false",
            "disablePictureInPicture = false",
            "innerHTML",
            "appendChild",
            "document.title",
            "location",
            ".src",
        ] {
            assert!(!script.contains(terlarang), "{terlarang}");
        }
    }

    #[test]
    fn pip_menu_state_dan_label_masuk_keluar() {
        // pemilik PiP: label keluar, tetap aktif walau
        // video jeda/selesai (host tidak menutup PiP)
        assert_eq!(
            pip_menu_state("https://contoh.id/video", true, true),
            "active"
        );
        assert_eq!(
            pip_menu_label("active", false),
            "Kembalikan video ke tab (PiP)"
        );
        assert_eq!(
            pip_menu_label("active", true),
            "Bring video back to the tab (PiP)"
        );
        // halaman web hidup: label masuk, tanpa janji ada
        // video (host belum tahu sebelum klik)
        assert_eq!(
            pip_menu_state("https://contoh.id/video", true, false),
            "ok"
        );
        assert_eq!(
            pip_menu_state("file:///C:/video.html", true, false),
            "ok"
        );
        assert_eq!(
            pip_menu_label("ok", false),
            "Tampilkan video melayang (PiP)"
        );
        assert_eq!(
            pip_menu_label("ok", true),
            "Show floating video (PiP)"
        );
        // beranda native dan tab tidur ditolak berlabel,
        // tidak dibangunkan/dibuatkan webview
        assert_eq!(pip_menu_state(HOME_URL, false, false), "home");
        assert!(pip_menu_label("home", false).contains("beranda"));
        assert_eq!(
            pip_menu_state("https://contoh.id/video", false, false),
            "sleeping"
        );
        assert!(pip_menu_label("sleeping", false).contains("tab tidur"));
        assert!(pip_menu_label("sleeping", true).contains("sleeping tab"));
        assert_eq!(
            pip_menu_state("about:blank", true, false),
            "invalid"
        );
        assert!(pip_menu_label("invalid", false)
            .contains("tidak tersedia di halaman ini"));
        // toast penggantian satu PiP aktif, dua bahasa
        assert!(pip_replaced_label(false).contains("kembali ke tabnya"));
        assert!(pip_replaced_label(true).contains("went back to its tab"));
    }

    #[test]
    fn pip_exit_script_satu_pip_aktif() {
        let script = pip_exit_script(9, 77);
        assert!(script.contains("var ID=9,TOKEN=77;"));
        assert!(script.contains("pictureInPictureElement"));
        assert!(script.contains("exitPictureInPicture"));
        assert!(script.contains("pip_keluar"));
        // hanya mengeluarkan PiP lama: tidak meminta PiP
        // baru, tidak mengunduh, tidak menyalin src/judul
        for terlarang in [
            "requestPictureInPicture",
            "fetch",
            "XMLHttpRequest",
            "document.title",
            "location",
            ".src",
            "innerHTML",
        ] {
            assert!(!script.contains(terlarang), "{terlarang}");
        }
    }

    #[test]
    fn info_keamanan_klasifikasi_dan_label() {
        assert_eq!(
            classify_site_security("https://example.com/x", None),
            SiteSecurity::Encrypted
        );
        assert_eq!(
            site_security_label(SiteSecurity::Encrypted, false),
            "Koneksi terenkripsi"
        );
        assert_eq!(
            classify_site_security("http://example.com/", None),
            SiteSecurity::InsecureHttp
        );
        assert_eq!(
            site_security_label(SiteSecurity::InsecureHttp, false),
            "Tidak aman — tidak terenkripsi"
        );
        for url in [
            "http://localhost:8080/",
            "http://app.localhost/",
            "http://127.0.0.1/",
            "http://192.168.1.1/admin",
            "http://10.0.0.5/",
            "http://172.16.0.9/",
            "http://[::1]:3000/",
            "http://[fe80::1]/",
        ] {
            assert_eq!(
                classify_site_security(url, None),
                SiteSecurity::LocalHttp,
                "{url}"
            );
        }
        assert_eq!(
            site_security_label(SiteSecurity::LocalHttp, false),
            "HTTP lokal, tidak terenkripsi"
        );
        // IP publik bukan lokal walau mirip rentang privat.
        assert_eq!(
            classify_site_security("http://172.32.0.1/", None),
            SiteSecurity::InsecureHttp
        );
        assert_eq!(
            classify_site_security("http://8.8.8.8/", None),
            SiteSecurity::InsecureHttp
        );
        // Error sertifikat host menang di HTTPS, kategori
        // disebut; kode asing tanpa kategori karangan.
        assert_eq!(
            classify_site_security("https://example.com/", Some(2)),
            SiteSecurity::InvalidCertificate(2)
        );
        assert_eq!(
            site_security_label(SiteSecurity::InvalidCertificate(2), false),
            "Tidak aman — sertifikat tidak valid (sertifikat kedaluwarsa)"
        );
        assert_eq!(
            site_security_label(SiteSecurity::InvalidCertificate(99), false),
            "Tidak aman — sertifikat tidak valid"
        );
        // Beranda native dan skema lain: tidak tersedia,
        // tidak pernah disebut terenkripsi/aman.
        for url in [HOME_URL, "about:blank", "file:///C:/x.html", ""] {
            assert_eq!(
                classify_site_security(url, None),
                SiteSecurity::NotAvailable,
                "{url}"
            );
        }
        // Origin panel tanpa kredensial userinfo.
        assert_eq!(
            site_origin("https://user:rahasia@example.com:8443/x?y=1"),
            Some("https://example.com:8443".into())
        );
    }

    #[test]
    fn info_keamanan_baris_cookie_tanpa_nilai() {
        let info = CookieInfo {
            name: "sesi".into(),
            domain: ".example.com".into(),
            path: "/".into(),
            expires_unix: Some(1_893_456_000), // 2030-01-01 UTC
            secure: true,
            http_only: true,
            same_site: Some(1),
            session: false,
        };
        let (name, detail) = cookie_row(&info, false);
        assert_eq!(name, "sesi");
        assert_eq!(
            detail,
            ".example.com · / · kedaluwarsa 2030-01-01 · Secure · HttpOnly · SameSite=Lax"
        );
        // Nama panjang terpotong 64, kontrol/override dibuang.
        let panjang = CookieInfo {
            name: format!("{}\u{202e}\njahat", "a".repeat(80)),
            domain: "example.com".into(),
            path: "/".into(),
            expires_unix: None,
            secure: false,
            http_only: false,
            same_site: None,
            session: true,
        };
        let (name, detail) = cookie_row(&panjang, false);
        assert_eq!(name.chars().count(), MAX_COOKIE_NAME_CHARS);
        assert!(!name.contains('\u{202e}') && !name.contains('\n'));
        assert!(detail.contains("sesi"));
        assert_eq!(format_unix_date(0).as_deref(), Some("1970-01-01"));
        assert_eq!(format_unix_date(-1), None);
        assert_eq!(MAX_SITE_COOKIES_SHOWN, 50);
        // Hasil async basi dibuang: token/id/URL harus persis.
        assert!(site_cookies_current(
            Some((7, 3, "https://example.com/")),
            7,
            3,
            3,
            "https://example.com/"
        ));
        assert!(!site_cookies_current(
            Some((7, 3, "https://example.com/")),
            7,
            3,
            3,
            "https://lain.example/"
        ));
        assert!(!site_cookies_current(
            Some((7, 3, "https://example.com/")),
            8,
            3,
            3,
            "https://example.com/"
        ));
        assert!(!site_cookies_current(None, 7, 3, 3, "https://example.com/"));
    }

    #[test]
    fn izin_situs_gerbang_dan_jenis() {
        use SitePermissionKind as K;
        // Kode host dikenal semua, di luar daftar Unknown.
        assert_eq!(K::from_code(2), K::Camera);
        assert_eq!(K::from_code(1), K::Microphone);
        assert_eq!(K::from_code(3), K::Geolocation);
        assert_eq!(K::from_code(4), K::Notifications);
        assert_eq!(K::from_code(0), K::Unknown(0));
        assert_eq!(K::from_code(99), K::Unknown(99));
        assert_eq!(K::Camera.key(), Some("camera"));
        assert_eq!(K::Unknown(99).key(), None);
        assert_eq!(K::from_key("notifications"), Some(K::Notifications));
        assert_eq!(K::from_key("ngawur"), None);
        assert_eq!(K::Camera.label(false), "Kamera");
        assert_eq!(K::Geolocation.label(true), "Location");
        // HTTPS boleh ditanya, origin kanonik peminta
        // (iframe lintas origin kunci origin-nya sendiri).
        assert_eq!(
            permission_gate("https://Example.com:443/jalan?x=1", K::Camera),
            PermissionGate::Ask("https://example.com".into())
        );
        assert_eq!(
            permission_gate("https://embed.lain.example/frame", K::Microphone),
            PermissionGate::Ask("https://embed.lain.example".into())
        );
        // HTTP loopback boleh ditanya.
        for uri in [
            "http://localhost:8080/",
            "http://app.localhost/",
            "http://127.0.0.1:3000/",
            "http://127.5.0.9/",
            "http://[::1]:3000/",
        ] {
            assert!(
                matches!(permission_gate(uri, K::Notifications), PermissionGate::Ask(_)),
                "{uri}"
            );
        }
        // HTTP publik dan IP privat: sensitif ditolak
        // tanpa dialog, termasuk subdomain localhost
        // palsu dan 0.0.0.0.
        for uri in [
            "http://example.com/",
            "http://192.168.1.1/",
            "http://10.0.0.5/",
            "http://172.16.0.9/",
            "http://[fe80::1]/",
            "http://[fd00::1]/",
            "http://localhost.evil.example/",
            "http://0.0.0.0:8080/",
        ] {
            for kind in [K::Camera, K::Microphone, K::Geolocation, K::Notifications] {
                assert_eq!(permission_gate(uri, kind), PermissionGate::Deny, "{uri}");
            }
        }
        // Origin buram/tidak pasti ditolak.
        for uri in [
            "data:text/html,halo",
            "blob:https://example.com/abc",
            "file:///C:/x.html",
            "about:blank",
            "",
            "bukan url",
            "https://",
        ] {
            assert_eq!(permission_gate(uri, K::Camera), PermissionGate::Deny, "{uri}");
        }
        // Jenis ringan serahkan ke bawaan host; jenis
        // tidak dikenal selalu ditolak.
        assert_eq!(
            permission_gate("https://example.com/", K::Autoplay),
            PermissionGate::HostDefault
        );
        assert_eq!(
            permission_gate("http://example.com/", K::LocalFonts),
            PermissionGate::HostDefault
        );
        assert_eq!(
            permission_gate("https://example.com/", K::Unknown(99)),
            PermissionGate::Deny
        );
        assert!(is_loopback_host("localhost"));
        assert!(!is_loopback_host("192.168.1.1"));
        assert_eq!(permission_decision_label(true, false), "Selalu diizinkan");
        assert_eq!(permission_decision_label(false, true), "Always denied");
    }

    #[test]
    fn izin_situs_simpan_cabut_dan_batas() {
        use SitePermissionKind as K;
        let mut s = Settings::default();
        assert_eq!(s.site_permission_peek("https://a.com", K::Camera), None);
        assert!(s.set_site_permission("https://a.com", K::Camera, true));
        assert!(s.set_site_permission("https://a.com", K::Microphone, false));
        assert!(s.set_site_permission("http://localhost:8080", K::Geolocation, true));
        assert_eq!(s.site_permission_peek("https://a.com", K::Camera), Some(true));
        assert_eq!(s.site_permission_peek("https://a.com", K::Microphone), Some(false));
        // Origin/skema/port beda entri beda.
        assert_eq!(s.site_permission_peek("https://www.a.com", K::Camera), None);
        assert_eq!(s.site_permission_peek("http://a.com", K::Camera), None);
        // Keputusan baru menimpa yang lama, jadi paling baru.
        assert!(s.set_site_permission("https://a.com", K::Camera, false));
        assert_eq!(s.site_permission_peek("https://a.com", K::Camera), Some(false));
        assert_eq!(s.site_permissions_list().len(), 3);
        assert_eq!(
            s.site_permissions_list()[0],
            ("https://a.com".into(), K::Camera, false)
        );
        // Yang gerbangnya menolak tidak pernah tersimpan.
        let sebelum = s.site_permissions.clone();
        assert!(!s.set_site_permission("http://a.com", K::Camera, true));
        assert!(!s.set_site_permission("http://192.168.1.1", K::Notifications, true));
        assert!(!s.set_site_permission("https://a.com/", K::Camera, true));
        assert!(!s.set_site_permission("https://a.com", K::Unknown(99), true));
        assert!(!s.set_site_permission("data:text/html,x", K::Camera, true));
        assert_eq!(s.site_permissions, sebelum);
        // Cabut: permintaan berikutnya tanya lagi.
        assert!(s.revoke_site_permission("https://a.com", K::Camera));
        assert_eq!(s.site_permission_peek("https://a.com", K::Camera), None);
        assert!(!s.revoke_site_permission("https://a.com", K::Camera));
        // Batas 500: tertua dibuang, yang baru tetap.
        let mut s = Settings::default();
        for i in 0..505 {
            assert!(s.set_site_permission(
                &format!("https://s{i}.example.com"),
                K::Notifications,
                true
            ));
        }
        assert_eq!(s.site_permissions.len(), SITE_PERMISSION_MAX_ENTRIES);
        assert_eq!(s.site_permission_peek("https://s0.example.com", K::Notifications), None);
        assert_eq!(
            s.site_permission_peek("https://s504.example.com", K::Notifications),
            Some(true)
        );
    }

    #[test]
    fn izin_situs_parse_toleran() {
        use SitePermissionKind as K;
        let json = r#"{"lang":"en","site_permissions":[
            ["https://a.com","camera",true],
            ["https://a.com","camera",false],
            ["http://a.com","camera",true],
            ["https://b.com","jenis-ngawur",true],
            ["https://c.com","microphone","ya"],
            ["https://d.com","geolocation"],
            "rusak",
            42,
            ["http://localhost:3000","notifications",true],
            ["https://e.com","autoplay",false]
        ]}"#;
        let s = parse_settings(json);
        assert_eq!(s.lang, "en");
        // Dobel: terakhir menang. HTTP publik, jenis
        // ngawur, bukan boolean, dan entri rusak dibuang
        // satu-satu; sisanya utuh.
        assert_eq!(s.site_permission_peek("https://a.com", K::Camera), Some(false));
        assert_eq!(s.site_permission_peek("http://a.com", K::Camera), None);
        assert_eq!(
            s.site_permission_peek("http://localhost:3000", K::Notifications),
            Some(true)
        );
        assert_eq!(s.site_permission_peek("https://e.com", K::Autoplay), Some(false));
        assert_eq!(s.site_permissions.len(), 3);
        // Bentuk bukan daftar: kosong, settings lain utuh.
        let s2 = parse_settings(r#"{"lang":"en","site_permissions":{"https://a.com":true}}"#);
        assert_eq!(s2.lang, "en");
        assert!(s2.site_permissions.is_empty());
        // Settings lama tanpa field ini tetap terbaca.
        let lama = parse_settings(r#"{"lang":"id"}"#);
        assert!(lama.site_permissions.is_empty());
        // Bolak-balik JSON utuh.
        let mut s3 = Settings::default();
        assert!(s3.set_site_permission("https://a.com", K::Camera, true));
        let balik = parse_settings(&serde_json::to_string(&s3).unwrap());
        assert_eq!(balik.site_permission_peek("https://a.com", K::Camera), Some(true));
    }

    #[test]
    fn info_situs_izin_origin_aktif_urutan_tetap_dan_cabut() {
        use SitePermissionKind as K;
        let mut s = Settings::default();
        // Disimpan tidak berurutan; panel tetap urutan
        // tetap kamera, mikrofon, lokasi, notifikasi.
        assert!(s.set_site_permission("https://a.com", K::Notifications, false));
        assert!(s.set_site_permission("https://a.com", K::Geolocation, true));
        assert!(s.set_site_permission("https://a.com", K::Camera, true));
        assert!(s.set_site_permission("https://a.com", K::Microphone, false));
        // Origin lain tidak ikut: subdomain, skema, port.
        assert!(s.set_site_permission("https://www.a.com", K::Camera, false));
        assert!(s.set_site_permission("https://a.com:8443", K::Camera, false));
        assert!(s.set_site_permission("http://localhost:8080", K::Camera, true));
        // Kunci panel sama dengan kunci simpan: URL penuh
        // beruserinfo/path/port bawaan menormalisasi ke
        // origin yang sama, bukan kunci kedua.
        assert_eq!(
            s.site_permissions_for_origin(
                "https://user:rahasia@A.com:443/jalan?x=1#frag"
            ),
            vec![
                (K::Camera, true),
                (K::Microphone, false),
                (K::Geolocation, true),
                (K::Notifications, false),
            ]
        );
        assert_eq!(
            s.site_permissions_for_origin("https://www.a.com/"),
            vec![(K::Camera, false)]
        );
        assert!(s.site_permissions_for_origin("https://belum.example/").is_empty());
        assert!(s.site_permissions_for_origin(HOME_URL).is_empty());
        assert!(s.site_permissions_for_origin("file:///C:/x.html").is_empty());
        assert_eq!(site_permission_decision_label(true, false), "Diizinkan");
        assert_eq!(site_permission_decision_label(false, false), "Ditolak");
        assert_eq!(site_permission_decision_label(true, true), "Allowed");
        assert_eq!(site_permission_decision_label(false, true), "Denied");
        assert_eq!(
            site_info_permissions_empty_label(false),
            "Belum ada izin untuk situs ini"
        );
        assert_eq!(
            site_info_revoke_all_label(4, false),
            "Cabut semua izin situs ini (4)"
        );
        // Cabut per baris hanya jenis itu.
        assert!(s.revoke_site_permission("https://a.com", K::Camera));
        assert_eq!(
            s.site_permissions_for_origin("https://a.com/"),
            vec![
                (K::Microphone, false),
                (K::Geolocation, true),
                (K::Notifications, false),
            ]
        );
        // Cabut semua origin ini: origin lain utuh,
        // cabut kedua tidak mengubah apa-apa.
        assert_eq!(s.revoke_site_permissions_for_origin("https://a.com:443/x"), 3);
        assert!(s.site_permissions_for_origin("https://a.com/").is_empty());
        assert_eq!(s.revoke_site_permissions_for_origin("https://a.com/"), 0);
        assert_eq!(
            s.site_permissions_for_origin("https://www.a.com/"),
            vec![(K::Camera, false)]
        );
        assert_eq!(
            s.site_permissions_for_origin("http://localhost:8080/"),
            vec![(K::Camera, true)]
        );
        assert_eq!(s.revoke_site_permissions_for_origin(HOME_URL), 0);
    }

    #[test]
    fn info_situs_izin_data_rusak_dilewati_aman() {
        use SitePermissionKind as K;
        // Entri rusak, jenis asing, origin tidak kanonik,
        // dan keputusan yang gerbangnya menolak dilewati;
        // entri sah lain tetap tampil, dobel terakhir
        // menang. Cabut semua hanya menghapus yang sah
        // milik origin ini.
        let mut s = parse_settings(
            r#"{"site_permissions":[
                ["https://a.com","camera",true],
                "rusak",
                ["https://a.com","ngawur",true],
                ["https://A.com","microphone",true],
                ["http://a.com","camera",true],
                ["https://a.com","notifications","ya"],
                ["https://a.com","camera",false],
                ["https://lain.example","camera",true]
            ]}"#,
        );
        assert_eq!(
            s.site_permissions_for_origin("https://a.com/jalan"),
            vec![(K::Camera, false)]
        );
        assert_eq!(s.revoke_site_permissions_for_origin("https://a.com/"), 1);
        assert!(s.site_permissions_for_origin("https://a.com/").is_empty());
        assert_eq!(
            s.site_permissions_for_origin("https://lain.example/"),
            vec![(K::Camera, true)]
        );
        // Mentah belum sanitasi pun aman dibaca panel.
        let mentah = Settings {
            site_permissions: vec![
                serde_json::json!(["https://a.com", "geolocation", true]),
                serde_json::json!({"bukan": "tripel"}),
                serde_json::json!(["https://a.com", "camera"]),
                serde_json::json!([42, "camera", true]),
            ],
            ..Settings::default()
        };
        assert_eq!(
            mentah.site_permissions_for_origin("https://a.com/"),
            vec![(K::Geolocation, true)]
        );
    }

    #[test]
    fn info_situs_menu_dan_label_keamanan_jujur() {
        // Menu: beranda/tab tidur nonaktif beralasan,
        // privat/sekali pakai halaman web tetap boleh
        // lihat (keadaan tidak bergantung jenis tab).
        assert_eq!(site_info_menu_state(HOME_URL, false), "home");
        assert_eq!(site_info_menu_state(HOME_URL, true), "home");
        assert!(site_info_menu_label("home", false).contains("beranda"));
        assert_eq!(
            site_info_menu_state("https://contoh.id/a", false),
            "sleeping"
        );
        assert!(site_info_menu_label("sleeping", false).contains("tab tidur"));
        assert!(site_info_menu_label("sleeping", true).contains("sleeping tab"));
        assert_eq!(site_info_menu_state("https://contoh.id/a", true), "ok");
        assert_eq!(site_info_menu_state("http://192.168.1.1/", true), "ok");
        assert_eq!(site_info_menu_label("ok", false), "Info situs");
        assert_eq!(site_info_menu_label("ok", true), "Site information");
        for url in ["about:blank", "data:text/html,halo", "file:///C:/a.html"] {
            assert_eq!(site_info_menu_state(url, true), "invalid", "{url}");
        }
        assert!(site_info_menu_label("invalid", false)
            .contains("tidak tersedia di halaman ini"));
        // HTTPS terenkripsi tanpa klaim situs jujur;
        // HTTP dan sertifikat bermasalah melarang data
        // penting; lokal tetap tidak terenkripsi.
        let https = site_security_detail_label(SiteSecurity::Encrypted, false);
        assert!(https.contains("terenkripsi"));
        assert!(https.contains("tidak menjamin situsnya jujur"));
        assert!(site_security_detail_label(SiteSecurity::InsecureHttp, false)
            .contains("Jangan masukkan kata sandi"));
        assert!(site_security_detail_label(SiteSecurity::LocalHttp, false)
            .contains("tetap tidak terenkripsi"));
        assert!(site_security_detail_label(
            SiteSecurity::InvalidCertificate(2),
            false
        )
        .contains("tidak bisa dipastikan aman"));
        // Privat/sekali pakai: izin tidak disimpan, tidak
        // ada izin tersimpan yang ditinjau/dicabut di
        // sini, dan izin profil mana pun tidak disebut.
        assert_eq!(
            site_info_session_permissions_title("private", false),
            Some("Izin situs tidak disimpan")
        );
        assert_eq!(
            site_info_session_permissions_title("sekali-pakai", true),
            Some("Site permissions are not saved")
        );
        assert_eq!(site_info_session_permissions_title("normal", false), None);
        let privat = site_info_session_permissions_label("private", false)
            .expect("privat");
        assert!(privat.contains("hanya berlaku untuk sesi ini"));
        assert!(privat.contains("tidak disimpan"));
        assert!(privat
            .contains("tidak ada izin tersimpan yang bisa ditinjau atau dicabut"));
        assert!(!privat.contains("profil normal"));
        let sekali = site_info_session_permissions_label("sekali-pakai", false)
            .expect("sekali pakai");
        assert!(sekali.contains("hanya berlaku untuk tab ini"));
        assert!(sekali.contains("dibuang saat tab ditutup"));
        assert!(sekali
            .contains("tidak ada izin tersimpan yang bisa ditinjau atau dicabut"));
        assert!(!sekali.contains("profil normal"));
        let privat_en = site_info_session_permissions_label("private", true)
            .expect("private");
        assert!(privat_en.contains("not saved"));
        assert!(privat_en.contains("no saved permissions to review or revoke"));
        assert!(!privat_en.contains("normal profile"));
        assert_eq!(site_info_session_permissions_label("normal", false), None);
    }

    #[test]
    fn info_situs_baris_tanya_dulu_sesudah_cabut() {
        use SitePermissionKind as K;
        use SitePermissionRowState as R;
        let mut s = Settings::default();
        assert!(s.set_site_permission("https://a.com", K::Notifications, false));
        assert!(s.set_site_permission("https://a.com", K::Camera, true));
        assert!(s.set_site_permission("https://a.com", K::Microphone, false));
        assert!(s.set_site_permission("https://a.com", K::Geolocation, true));
        // Cabut satu (Diizinkan): baris tetap tampil
        // Tanya dulu di posisi jenisnya, yang lain utuh,
        // urutan tetap.
        assert!(s.revoke_site_permission("https://a.com", K::Camera));
        let saved = s.site_permissions_for_origin("https://a.com/");
        assert_eq!(
            site_info_permission_rows(&saved, &[K::Camera]),
            vec![
                (K::Camera, R::AskAgain),
                (K::Microphone, R::Denied),
                (K::Geolocation, R::Allowed),
                (K::Notifications, R::Denied),
            ]
        );
        // Cabut izin Ditolak: kembali Tanya dulu, bukan
        // Diizinkan. Cabut berurutan tidak menggeser
        // urutan.
        assert!(s.revoke_site_permission("https://a.com", K::Microphone));
        assert!(s.revoke_site_permission("https://a.com", K::Notifications));
        let saved = s.site_permissions_for_origin("https://a.com/");
        assert_eq!(
            site_info_permission_rows(
                &saved,
                &[K::Camera, K::Microphone, K::Notifications]
            ),
            vec![
                (K::Camera, R::AskAgain),
                (K::Microphone, R::AskAgain),
                (K::Geolocation, R::Allowed),
                (K::Notifications, R::AskAgain),
            ]
        );
        // Cabut semua: semua baris yang memang tercatat
        // tampil Tanya dulu, tidak ada yang hilang dan
        // tidak ada baris karangan.
        assert_eq!(s.revoke_site_permissions_for_origin("https://a.com/"), 1);
        let saved = s.site_permissions_for_origin("https://a.com/");
        assert!(saved.is_empty());
        assert_eq!(
            site_info_permission_rows(
                &saved,
                &[K::Camera, K::Microphone, K::Geolocation, K::Notifications]
            ),
            vec![
                (K::Camera, R::AskAgain),
                (K::Microphone, R::AskAgain),
                (K::Geolocation, R::AskAgain),
                (K::Notifications, R::AskAgain),
            ]
        );
        // Tanpa catatan cabut panel, tidak ada baris:
        // state ini memori panel saja, bukan tersimpan.
        assert!(site_info_permission_rows(&saved, &[]).is_empty());
        // Jenis asing dan dobel tidak mengarang baris;
        // keputusan tersimpan yang masih ada menang atas
        // catatan cabut.
        assert_eq!(
            site_info_permission_rows(
                &[(K::Camera, true)],
                &[K::Camera, K::Camera, K::Unknown(99)]
            ),
            vec![(K::Camera, R::Allowed)]
        );
        // Label persis dua bahasa, bukan "Ditolak".
        assert_eq!(site_permission_ask_again_label(false), "Tanya dulu");
        assert_eq!(site_permission_ask_again_label(true), "Ask again");
        let kamera = site_info_ask_again_detail(K::Camera, false);
        assert!(kamera.contains("situs akan bertanya lagi lain kali"));
        assert!(kamera
            .contains("sesi kamera yang sedang jalan berhenti sesudah halaman dimuat ulang"));
        let mikrofon = site_info_ask_again_detail(K::Microphone, true);
        assert!(mikrofon.contains("the site will ask again next time"));
        assert!(mikrofon.contains(
            "a microphone session already running stops after the page reloads"
        ));
        let lokasi = site_info_ask_again_detail(K::Geolocation, false);
        assert!(lokasi.contains("bertanya lagi lain kali"));
        assert!(!lokasi.contains("dimuat ulang"));
        // Catatan jujur panel: tiga fakta sekaligus.
        let catatan = site_info_revoke_note_label(false);
        assert!(catatan.contains("berlaku permintaan berikutnya"));
        assert!(catatan.contains(
            "sesi kamera atau mikrofon yang sedang jalan berhenti sesudah halaman dimuat ulang"
        ));
        assert!(catatan
            .contains("data yang sudah diterima situs tidak terhapus"));
        let note = site_info_revoke_note_label(true);
        assert!(note.contains("applies from the next request"));
        assert!(note.contains("stops after the page reloads"));
        assert!(note.contains("data the site already received is not deleted"));
        // Sesudah semua dicabut: fakta yang sama, tanpa
        // ajakan klik baris yang sudah tidak tersimpan.
        let sudah = site_info_revoked_note_label(false);
        assert!(sudah.contains("berlaku permintaan berikutnya"));
        assert!(sudah.contains("tidak terhapus"));
        assert!(!sudah.contains("Klik baris"));
        assert!(!site_info_revoked_note_label(true).contains("Click a row"));
    }

    #[test]
    fn info_situs_tanya_dulu_hanya_dari_izin_valid_tercatat() {
        use SitePermissionKind as K;
        use SitePermissionRowState as R;
        // Campuran entri valid, rusak, jenis asing, dan
        // origin lain: cabut semua hanya menghapus yang
        // valid milik origin ini, dan hanya jenis valid
        // tercatat itu yang jadi baris Tanya dulu.
        let mut s = Settings {
            site_permissions: vec![
                serde_json::json!(["https://a.com", "camera", true]),
                serde_json::json!(["https://a.com", "ngawur", true]),
                serde_json::json!(["https://a.com", "microphone", "ya"]),
                serde_json::json!("rusak"),
                serde_json::json!(["https://lain.example", "geolocation", true]),
                serde_json::json!(["https://a.com", "notifications", false]),
            ],
            ..Settings::default()
        };
        let recorded: Vec<K> = s
            .site_permissions_for_origin("https://a.com/")
            .into_iter()
            .map(|(kind, _)| kind)
            .collect();
        assert_eq!(recorded, vec![K::Camera, K::Notifications]);
        assert_eq!(s.revoke_site_permissions_for_origin("https://a.com/"), 2);
        let saved = s.site_permissions_for_origin("https://a.com/");
        assert_eq!(
            site_info_permission_rows(&saved, &recorded),
            vec![(K::Camera, R::AskAgain), (K::Notifications, R::AskAgain)]
        );
        // Origin lain tidak ikut berubah.
        assert_eq!(
            s.site_permissions_for_origin("https://lain.example/"),
            vec![(K::Geolocation, true)]
        );
    }

    #[test]
    fn pdf_keadaan_menu() {
        assert_eq!(pdf_save_state("https://contoh.id/a", true, false), "ok");
        assert_eq!(pdf_save_state("http://localhost:8080/", true, false), "ok");
        assert_eq!(
            pdf_save_state("view-source:https://contoh.id/", true, false),
            "ok"
        );
        assert_eq!(pdf_save_state(HOME_URL, false, false), "home");
        assert_eq!(pdf_save_state(HOME_URL, true, true), "home");
        // Tab tidur tidak dibangunkan diam-diam.
        assert_eq!(pdf_save_state("https://contoh.id/", false, false), "sleeping");
        // Satu job pada satu waktu.
        assert_eq!(pdf_save_state("https://contoh.id/", true, true), "busy");
        for url in ["about:blank", "data:text/html,halo", "file:///C:/x.txt", ""] {
            assert_eq!(pdf_save_state(url, true, false), "invalid", "{url}");
        }
    }

    #[test]
    fn pdf_nama_berkas_aman() {
        let url = "https://user:rahasia@contoh.id:8443/jalur?token=abc123#frag";
        // Judul biasa, karakter terlarang jadi spasi bukan path.
        assert_eq!(pdf_file_name("Halo: Dunia/Bumi?", url), "Halo Dunia Bumi.pdf");
        assert_eq!(pdf_file_name("a\\b|c<d>e\"f*g", url), "a b c d e f g.pdf");
        // Titik/spasi ujung dibuang, .pdf tidak dobel.
        assert_eq!(pdf_file_name("Laporan.  ", url), "Laporan.pdf");
        assert_eq!(pdf_file_name("Laporan.pdf", url), "Laporan.pdf");
        assert_eq!(pdf_file_name("Laporan.PDF.PDF", url), "Laporan.pdf");
        // Nama cadangan Windows diberi garis bawah.
        assert_eq!(pdf_file_name("CON", url), "CON_.pdf");
        assert_eq!(pdf_file_name("com1.txt", url), "com1_.txt.pdf");
        assert_eq!(pdf_file_name("Nul", url), "Nul_.pdf");
        // Judul kosong/emoji/simbol saja jatuh ke host aman:
        // tanpa userinfo, port, path, query, fragment.
        for judul in ["", "   ", "😀😀", "★★★", "..."] {
            assert_eq!(pdf_file_name(judul, url), "contoh.id.pdf", "{judul:?}");
        }
        // Judul berupa URL penuh tidak dipakai (token bocor).
        assert_eq!(
            pdf_file_name("https://contoh.id/a?token=abc123", url),
            "contoh.id.pdf"
        );
        // Host pun tidak ada: halaman.pdf.
        assert_eq!(pdf_file_name("", "about:blank"), "halaman.pdf");
        assert_eq!(pdf_file_name("😀", ""), "halaman.pdf");
        // IPv6 jadi nama aman.
        assert_eq!(pdf_file_name("", "http://[::1]:8080/"), "--1.pdf");
        // Batas ~100 karakter batang, tidak potong karakter
        // gabungan di batas.
        let panjang = "a".repeat(150);
        let nama = pdf_file_name(&panjang, url);
        assert_eq!(nama.chars().count(), PDF_MAX_STEM_CHARS + 4);
        let gabungan = format!("{}e\u{0301}xyz", "b".repeat(99));
        let nama = pdf_file_name(&gabungan, url);
        assert!(nama.contains("e\u{0301}"), "{nama:?}");
        assert!(!nama.contains('x'), "{nama:?}");
    }

    #[test]
    fn pdf_ekstensi_dipaksa_dan_label() {
        assert_eq!(pdf_force_extension("C:\\Unduhan\\laporan"), "C:\\Unduhan\\laporan.pdf");
        assert_eq!(pdf_force_extension("C:\\Unduhan\\laporan.txt"), "C:\\Unduhan\\laporan.pdf");
        assert_eq!(pdf_force_extension("C:\\Unduhan\\laporan.PDF"), "C:\\Unduhan\\laporan.PDF");
        assert_eq!(pdf_force_extension("arsip.tar.gz"), "arsip.tar.pdf");
        assert_eq!(pdf_force_extension(".tersembunyi"), ".tersembunyi.pdf");
        assert_eq!(pdf_force_extension("laporan."), "laporan.pdf");

        assert_eq!(
            pdf_status_label(false, "saved", "laporan.pdf"),
            "PDF tersimpan: laporan.pdf"
        );
        assert_eq!(
            pdf_status_label(false, "failed", "Folder tidak bisa ditulis."),
            "Gagal menyimpan PDF. Folder tidak bisa ditulis."
        );
        assert_eq!(
            pdf_status_label(false, "cancelled", ""),
            "Penyimpanan PDF dibatalkan."
        );
        assert_eq!(
            pdf_status_label(false, "busy", ""),
            "PDF masih disimpan. Tunggu sampai selesai."
        );
        assert_eq!(
            pdf_status_label(false, "tab_gone", ""),
            "Penyimpanan PDF dibatalkan karena tab ditutup atau berpindah halaman."
        );
        assert_eq!(
            pdf_status_label(false, "unavailable", ""),
            "Halaman ini tidak dapat disimpan sebagai PDF. Buka tab aktif terlebih dahulu."
        );
        assert_eq!(
            pdf_status_label(true, "saved", "report.pdf"),
            "PDF saved: report.pdf"
        );
    }

    #[test]
    fn tangkapan_keadaan_menu() {
        assert_eq!(
            screenshot_save_state("https://contoh.id/a", true, false),
            "ok"
        );
        assert_eq!(
            screenshot_save_state("http://localhost:8080/", true, false),
            "ok"
        );
        assert_eq!(
            screenshot_save_state("view-source:https://contoh.id/", true, false),
            "ok"
        );
        // Beranda tidak bisa ditangkap dan tidak membuat
        // WebView2 baru, juga selagi tangkapan lain jalan.
        assert_eq!(screenshot_save_state(HOME_URL, false, false), "home");
        assert_eq!(screenshot_save_state(HOME_URL, true, true), "home");
        // Tab tidur tidak dibangunkan diam-diam.
        assert_eq!(
            screenshot_save_state("https://contoh.id/", false, false),
            "sleeping"
        );
        // Satu tangkapan pada satu waktu.
        assert_eq!(
            screenshot_save_state("https://contoh.id/", true, true),
            "busy"
        );
        for url in ["about:blank", "data:text/html,halo", "file:///C:/x.txt", ""] {
            assert_eq!(screenshot_save_state(url, true, false), "invalid", "{url}");
        }
    }

    #[test]
    fn tangkapan_nama_berkas_dan_host_aman() {
        // Tab normal: hampa-<host>-YYYYMMDD-HHmmss.png,
        // tanpa userinfo, port, path, query, fragment.
        let url = "https://user:rahasia@Contoh.ID:8443/jalur?token=<redacted>#frag";
        assert_eq!(
            screenshot_file_name(url, false, 2026, 12, 28, 17, 1, 5),
            "hampa-contoh.id-20261228-170105.png"
        );
        // Tab privat/sekali pakai: tanpa host sama sekali.
        assert_eq!(
            screenshot_file_name(url, true, 2026, 12, 28, 17, 1, 5),
            "hampa-privat-20261228-170105.png"
        );
        // IPv6 titik duanya jadi strip, kurung siku hilang.
        assert_eq!(
            screenshot_file_name("http://[::1]:8080/", false, 2026, 1, 2, 3, 4, 5),
            "hampa-1-20260102-030405.png"
        );
        assert_eq!(
            screenshot_host("http://[2001:db8::1]/"),
            Some("2001-db8-1".to_string())
        );
        // Karakter aneh di host jadi strip, tidak jadi path.
        assert_eq!(
            screenshot_host("https://a_b~c!.contoh.id/"),
            Some("a_b-c.contoh.id".to_string())
        );
        // Host cadangan Windows tidak berdiri sendiri.
        assert_eq!(screenshot_host("http://con/"), Some("con_".to_string()));
        assert_eq!(
            screenshot_host("http://con.contoh.id/"),
            Some("con-contoh.id".to_string())
        );
        // Host sangat panjang dibatasi, tepi tetap bersih.
        let panjang = format!("https://{}.contoh.id/", "a".repeat(120));
        let host = screenshot_host(&panjang).expect("host panjang");
        assert!(host.chars().count() <= 80, "{host}");
        assert!(!host.ends_with(['.', '-']), "{host}");
        // Tanpa host yang bisa dipakai: halaman, bukan kosong.
        assert_eq!(screenshot_host("about:blank"), None);
        assert_eq!(
            screenshot_file_name("about:blank", false, 2026, 12, 28, 17, 1, 5),
            "hampa-halaman-20261228-170105.png"
        );
    }

    #[test]
    fn tangkapan_ekstensi_label_dan_tanda_tangan() {
        assert_eq!(
            screenshot_force_extension("C:\\Unduhan\\tangkapan"),
            "C:\\Unduhan\\tangkapan.png"
        );
        assert_eq!(
            screenshot_force_extension("C:\\Unduhan\\tangkapan.jpg"),
            "C:\\Unduhan\\tangkapan.png"
        );
        assert_eq!(
            screenshot_force_extension("C:\\Unduhan\\tangkapan.PNG"),
            "C:\\Unduhan\\tangkapan.PNG"
        );
        assert_eq!(
            screenshot_force_extension("arsip.tar.gz"),
            "arsip.tar.png"
        );
        assert_eq!(
            screenshot_force_extension(".tersembunyi"),
            ".tersembunyi.png"
        );

        assert!(screenshot_png_signature_ok(b"\x89PNG\r\n\x1a\nsisa"));
        assert!(!screenshot_png_signature_ok(b"\xff\xd8\xffjpeg"));
        assert!(!screenshot_png_signature_ok(b""));
        assert!(!screenshot_png_signature_ok(b"\x89PNG"));

        assert_eq!(
            screenshot_status_label(false, "saved", "hampa-contoh.id-20261228-170105.png"),
            "Tangkapan layar tersimpan: hampa-contoh.id-20261228-170105.png"
        );
        assert_eq!(
            screenshot_status_label(false, "cancelled", ""),
            "Penyimpanan tangkapan layar dibatalkan."
        );
        assert_eq!(
            screenshot_status_label(false, "busy", ""),
            "Tangkapan layar masih disimpan. Tunggu sampai selesai."
        );
        assert_eq!(
            screenshot_status_label(false, "tab_gone", ""),
            "Penyimpanan tangkapan layar dibatalkan karena tab ditutup atau berpindah halaman."
        );
        assert_eq!(
            screenshot_status_label(false, "unavailable", ""),
            "Halaman ini tidak bisa ditangkap. Buka tab aktif terlebih dahulu."
        );
        assert_eq!(
            screenshot_status_label(false, "failed", "Folder tidak bisa ditulis."),
            "Gagal menyimpan tangkapan layar. Folder tidak bisa ditulis."
        );
        assert_eq!(
            screenshot_status_label(true, "saved", "shot.png"),
            "Screenshot saved: shot.png"
        );
        assert_eq!(
            screenshot_status_label(true, "busy", ""),
            "A screenshot is still being saved. Wait for it to finish."
        );
    }

    #[test]
    fn buka_privat_keadaan_menu() {
        // Hanya tab normal http/https aktif yang boleh (Hel).
        assert_eq!(open_private_state("normal", "https://contoh.id/a", true), "ok");
        assert_eq!(open_private_state("normal", "http://localhost:8080/", true), "ok");
        assert_eq!(open_private_state("normal", HOME_URL, false), "home");
        assert_eq!(open_private_state("private", "https://contoh.id/", true), "private");
        assert_eq!(open_private_state("sekali-pakai", "https://contoh.id/", true), "sekali");
        // Tab tidur tidak dibangunkan diam-diam.
        assert_eq!(open_private_state("normal", "https://contoh.id/", false), "sleeping");
        for url in [
            "about:blank",
            "data:text/html,halo",
            "file:///C:/x.txt",
            "view-source:https://contoh.id/",
            "https://user:rahasia@contoh.id/",
            "https://contoh.id/a b",
            "",
        ] {
            assert_eq!(open_private_state("normal", url, true), "invalid", "{url}");
        }
        assert_eq!(open_private_state("asing", "https://contoh.id/", true), "invalid");
    }

    #[test]
    fn buka_privat_posisi_sisip() {
        let none: Vec<Option<String>> = vec![None, None, None];
        let unpinned = [false, false, false];
        // Tepat di kanan tab asal (Skadi), termasuk ujung.
        assert_eq!(open_private_insert_index(0, &unpinned, &none), 1);
        assert_eq!(open_private_insert_index(2, &unpinned, &none), 3);
        // Tab asal ter-pin: sesudah blok pin, tidak ikut pin (Vali).
        let pinned = [true, true, false];
        assert_eq!(open_private_insert_index(0, &pinned, &none), 2);
        assert_eq!(open_private_insert_index(1, &pinned, &none), 2);
        // Tab asal bergrup: sesudah anggota terakhir grupnya,
        // grup tidak terbelah dan hasil tidak masuk grup (Vali).
        let groups: Vec<Option<String>> = vec![
            Some("kerja".into()),
            Some("kerja".into()),
            None,
        ];
        assert_eq!(open_private_insert_index(0, &unpinned, &groups), 2);
        assert_eq!(open_private_insert_index(1, &unpinned, &groups), 2);
        // Indeks di luar jangkauan mendarat di ujung, bukan panik.
        assert_eq!(open_private_insert_index(9, &unpinned, &none), 3);
    }

    #[test]
    fn buka_privat_label_toast_jujur() {
        // Privat bukan anonimitas (Uzume), dua bahasa.
        assert!(open_private_status_label(true, "opened").contains("not anonymity"));
        assert!(open_private_status_label(false, "opened").contains("bukan anonimitas"));
        assert_eq!(
            open_private_status_label(true, "unavailable"),
            "This page cannot be opened in a private tab."
        );
        assert_eq!(
            open_private_status_label(false, "unavailable"),
            "Halaman ini tidak bisa dibuka di tab privat."
        );
    }

    #[test]
    fn buka_sekali_pakai_keadaan_menu() {
        // Tab normal dan privat boleh (Bragi), termasuk
        // localhost, IPv4/IPv6 loopback, dan *.localhost (Hel).
        for kind in ["normal", "private"] {
            for url in [
                "https://contoh.id/a?token=rahasia",
                "http://localhost:8080/",
                "http://app.localhost/",
                "http://127.0.0.1:3000/x",
                "http://[::1]:8080/x",
                "https://localhost.evil.example/",
            ] {
                assert_eq!(open_disposable_state(kind, url, true), "ok", "{kind} {url}");
            }
            // Beranda dan tab tidur ditolak tanpa dibangunkan.
            assert_eq!(open_disposable_state(kind, HOME_URL, false), "home");
            assert_eq!(
                open_disposable_state(kind, "https://contoh.id/", false),
                "sleeping"
            );
        }
        // Tab sekali pakai sumber ditolak, tidak disalin lagi.
        assert_eq!(
            open_disposable_state("sekali-pakai", "https://contoh.id/", true),
            "sekali"
        );
        assert_eq!(
            open_disposable_state("sekali-pakai", HOME_URL, false),
            "sekali"
        );
        // Skema lain, kredensial, port/host tidak sah, dan
        // karakter kontrol ditolak (Hel).
        for url in [
            "about:blank",
            "data:text/html,halo",
            "blob:https://contoh.id/abc",
            "javascript:alert(1)",
            "file:///C:/x.txt",
            "file://server/share/x.txt",
            "view-source:https://contoh.id/",
            "view-source:data:text/html,halo",
            "https://user:rahasia@contoh.id/",
            "https://contoh.id:99999/",
            "https://contoh.id:abc/",
            "https:///tanpa-host",
            "https://contoh.id/a b",
            "https://contoh.id/a\tb",
            "",
        ] {
            assert_eq!(open_disposable_state("normal", url, true), "invalid", "{url}");
            assert_eq!(open_disposable_state("private", url, true), "invalid", "{url}");
        }
        assert_eq!(open_disposable_state("asing", "https://contoh.id/", true), "invalid");
        // Batas 16.384 byte persis: pas boleh, lewat ditolak
        // utuh sebagai terlalu panjang, tidak dipotong (Hel).
        let base = "https://contoh.id/";
        let pas = format!("{base}{}", "a".repeat(OPEN_DISPOSABLE_MAX_URL_BYTES - base.len()));
        assert_eq!(pas.len(), OPEN_DISPOSABLE_MAX_URL_BYTES);
        assert_eq!(open_disposable_state("normal", &pas, true), "ok");
        let lewat = format!("{pas}a");
        assert_eq!(open_disposable_state("private", &lewat, true), "toolong");
    }

    #[test]
    fn buka_sekali_pakai_label_toast_jujur() {
        // Folder terhapus saat ditutup + hitung mundur
        // disebut, dua bahasa, tanpa janji anonimitas (Hoenir).
        assert!(open_disposable_status_label(true, "opened").contains("data folder is deleted"));
        assert!(open_disposable_status_label(true, "opened").contains("countdown running"));
        assert!(open_disposable_status_label(false, "opened").contains("terhapus saat tab ditutup"));
        assert!(open_disposable_status_label(false, "opened").contains("hitung mundur berjalan"));
        assert_eq!(
            open_disposable_status_label(true, "unavailable"),
            "This address can't open in a disposable tab."
        );
        assert_eq!(
            open_disposable_status_label(false, "unavailable"),
            "Alamat ini tidak bisa dibuka di tab sekali pakai."
        );
    }

    #[test]
    fn bookmark_privat_dua_langkah_klik_pertama_tidak_simpan() {
        // Klik pertama tab privat/sekali pakai hanya
        // peringatan (Sif), klik kedua persis sama baru
        // simpan; tanpa persetujuan tidak pernah simpan.
        for kind in ["private", "sekali-pakai"] {
            assert_eq!(
                private_bookmark_decision(kind, false, None, 7, "https://a.id/", "Utama"),
                PrivateBookmarkAction::Warn,
                "{kind}"
            );
            let armed = PrivateBookmarkPending {
                tab_id: 7,
                kind: kind.into(),
                url: "https://a.id/".into(),
                profile: "Utama".into(),
            };
            assert_eq!(
                private_bookmark_decision(
                    kind,
                    false,
                    Some((&armed, 1)),
                    7,
                    "https://a.id/",
                    "Utama"
                ),
                PrivateBookmarkAction::SaveConfirmed,
                "{kind}"
            );
        }
    }

    #[test]
    fn bookmark_privat_ganti_tab_alamat_jenis_profil_batal() {
        // Persetujuan terikat tab+profil+jenis+alamat
        // persis (Hermod): klik di tab lain (termasuk tab
        // privat lain beralamat sama), alamat berubah
        // termasuk parameter pelacak beda (Urd), jenis
        // beda, atau profil beda semuanya peringatan ulang.
        let armed = PrivateBookmarkPending {
            tab_id: 7,
            kind: "private".into(),
            url: "https://a.id/?utm_source=x".into(),
            profile: "Utama".into(),
        };
        for (tab_id, kind, url, profile) in [
            (8, "private", "https://a.id/?utm_source=x", "Utama"),
            (7, "private", "https://a.id/?utm_source=y", "Utama"),
            (7, "private", "https://b.id/", "Utama"),
            (7, "sekali-pakai", "https://a.id/?utm_source=x", "Utama"),
            (7, "private", "https://a.id/?utm_source=x", "Kerja"),
        ] {
            assert_eq!(
                private_bookmark_decision(kind, false, Some((&armed, 1)), tab_id, url, profile),
                PrivateBookmarkAction::Warn,
                "{tab_id} {kind} {url} {profile}"
            );
        }
    }

    #[test]
    fn bookmark_privat_kedaluwarsa_tiga_puluh_detik() {
        // Tepat sebelum batas masih sah, pas batas dan
        // sesudahnya peringatan ulang (Pangu).
        let armed = PrivateBookmarkPending {
            tab_id: 7,
            kind: "sekali-pakai".into(),
            url: "https://a.id/".into(),
            profile: "Utama".into(),
        };
        let nilai = |elapsed| {
            private_bookmark_decision(
                "sekali-pakai",
                false,
                Some((&armed, elapsed)),
                7,
                "https://a.id/",
                "Utama",
            )
        };
        assert_eq!(nilai(0), PrivateBookmarkAction::SaveConfirmed);
        assert_eq!(
            nilai(PRIVATE_BOOKMARK_CONFIRM_SECS - 1),
            PrivateBookmarkAction::SaveConfirmed
        );
        assert_eq!(nilai(PRIVATE_BOOKMARK_CONFIRM_SECS), PrivateBookmarkAction::Warn);
        assert_eq!(nilai(3600), PrivateBookmarkAction::Warn);
    }

    #[test]
    fn bookmark_hapus_tanpa_peringatan_dan_normal_langsung() {
        // Sudah ter-bookmark: hapus satu klik tanpa
        // peringatan di semua jenis, ada persetujuan atau
        // tidak (Urd). Tab normal belum ter-bookmark:
        // simpan langsung perilaku lama, persetujuan basi
        // dari tab privat tidak menghalangi.
        let armed = PrivateBookmarkPending {
            tab_id: 7,
            kind: "private".into(),
            url: "https://a.id/".into(),
            profile: "Utama".into(),
        };
        for kind in ["normal", "private", "sekali-pakai"] {
            assert_eq!(
                private_bookmark_decision(kind, true, None, 7, "https://a.id/", "Utama"),
                PrivateBookmarkAction::Remove,
                "{kind}"
            );
            assert_eq!(
                private_bookmark_decision(
                    kind,
                    true,
                    Some((&armed, 1)),
                    7,
                    "https://a.id/",
                    "Utama"
                ),
                PrivateBookmarkAction::Remove,
                "{kind}"
            );
        }
        assert_eq!(
            private_bookmark_decision("normal", false, None, 7, "https://a.id/", "Utama"),
            PrivateBookmarkAction::SaveNormal
        );
        assert_eq!(
            private_bookmark_decision(
                "normal",
                false,
                Some((&armed, 1)),
                9,
                "https://a.id/",
                "Utama"
            ),
            PrivateBookmarkAction::SaveNormal
        );
    }

    #[test]
    fn bookmark_privat_label_peringatan_dan_tersimpan() {
        // Teks Sif persis, label jenis dibedakan, dua
        // bahasa, tanpa judul/alamat tab di dalamnya.
        assert_eq!(
            private_bookmark_warning_label(false, "private"),
            "Tab privat: alamat ini akan tersimpan sebagai bookmark di profil dan tetap ada setelah tab ditutup. Klik bintang sekali lagi untuk menyimpan."
        );
        assert_eq!(
            private_bookmark_warning_label(false, "sekali-pakai"),
            "Tab sekali pakai: alamat ini akan tersimpan sebagai bookmark di profil dan tetap ada setelah tab ditutup. Klik bintang sekali lagi untuk menyimpan."
        );
        assert_eq!(
            private_bookmark_warning_label(true, "private"),
            "Private tab: this address will be saved as a bookmark in your profile and will remain after the tab is closed. Click the star again to save it."
        );
        assert_eq!(
            private_bookmark_warning_label(true, "sekali-pakai"),
            "One-time tab: this address will be saved as a bookmark in your profile and will remain after the tab is closed. Click the star again to save it."
        );
        assert_eq!(
            private_bookmark_saved_label(false),
            "Bookmark tersimpan di profil."
        );
        assert_eq!(
            private_bookmark_saved_label(true),
            "Bookmark saved to your profile."
        );
    }

    #[test]
    fn nama_folder_sekali_pakai_persis_pola() {
        for ok in [
            "sekali-pakai-1",
            "sekali-pakai-9",
            "sekali-pakai-42",
            "sekali-pakai-1234567890",
        ] {
            assert!(is_disposable_folder_name(ok), "{ok}");
        }
        for no in [
            "",
            "sekali-pakai-",
            "sekali-pakai-0",
            "sekali-pakai-01",
            "sekali-pakai-12345678901",
            "sekali-pakai--1",
            "sekali-pakai-1a",
            "sekali-pakai-1 ",
            " sekali-pakai-1",
            "Sekali-pakai-1",
            "sekali-pakai-\u{661}",
            "WebView2",
            "profiles",
            "sekali-pakai",
        ] {
            assert!(!is_disposable_folder_name(no), "{no}");
        }
    }

    fn entri_yatim(
        name: &str,
        age_secs: Option<u64>,
        marker: DisposableMarkerState,
        owner: DisposableOwnerState,
    ) -> OrphanDisposableEntry {
        OrphanDisposableEntry {
            name: name.to_string(),
            is_dir: true,
            is_symlink: false,
            age_secs,
            marker,
            owner,
        }
    }

    #[test]
    fn penanda_kepemilikan_bulat_balik_dan_ketat() {
        let marker = DisposableOwnerMarker {
            instance: "0123456789abcdef0123456789abcdef".to_string(),
            pid: 4242,
            process_started: 133_500_000_000_000_000,
        };
        let text = format_disposable_owner_marker(&marker);
        assert_eq!(parse_disposable_owner_marker(&text), Some(marker));
        // Tanpa baris baru terakhir tetap terbaca.
        assert!(parse_disposable_owner_marker(text.trim_end()).is_some());
        for rusak in [
            "",
            "hampa-owner v1\n",
            // Terpotong di tengah penulisan.
            "hampa-owner v1\ninstance=0123456789abcdef0123456789abcdef\npid=42",
            // Versi skema lain tidak ditebak.
            "hampa-owner v2\ninstance=0123456789abcdef0123456789abcdef\npid=4242\nstarted=9\n",
            // Identitas instans harus 32 heksadesimal kecil persis.
            "hampa-owner v1\ninstance=0123\npid=4242\nstarted=9\n",
            "hampa-owner v1\ninstance=0123456789ABCDEF0123456789ABCDEF\npid=4242\nstarted=9\n",
            "hampa-owner v1\ninstance=0123456789abcdef0123456789abcdeg\npid=4242\nstarted=9\n",
            // Nomor proses dan waktu mulai harus masuk akal.
            "hampa-owner v1\ninstance=0123456789abcdef0123456789abcdef\npid=0\nstarted=9\n",
            "hampa-owner v1\ninstance=0123456789abcdef0123456789abcdef\npid=-1\nstarted=9\n",
            "hampa-owner v1\ninstance=0123456789abcdef0123456789abcdef\npid=04242\nstarted=9\n",
            "hampa-owner v1\ninstance=0123456789abcdef0123456789abcdef\npid=4242 \nstarted=9\n",
            "hampa-owner v1\ninstance=0123456789abcdef0123456789abcdef\npid=4294967296\nstarted=9\n",
            "hampa-owner v1\ninstance=0123456789abcdef0123456789abcdef\npid=4242\nstarted=0\n",
            "hampa-owner v1\ninstance=0123456789abcdef0123456789abcdef\npid=4242\nstarted=99999999999999999999\n",
            // Baris tambahan apa pun menolak penanda utuh.
            "hampa-owner v1\ninstance=0123456789abcdef0123456789abcdef\npid=4242\nstarted=9\nextra=1\n",
            "hampa-owner v1\ninstance=0123456789abcdef0123456789abcdef\npid=4242\nstarted=9\n\n",
            // Urutan baris tertukar tidak diterima.
            "hampa-owner v1\npid=4242\ninstance=0123456789abcdef0123456789abcdef\nstarted=9\n",
        ] {
            assert_eq!(parse_disposable_owner_marker(rusak), None, "{rusak:?}");
        }
    }

    #[test]
    fn folder_berpenanda_pemilik_mati_dibuang_segera() {
        // Pemilik terbukti mati: dibuang tanpa menunggu 24 jam,
        // bahkan folder yang baru dibuat atau umurnya tidak
        // terbaca.
        for age in [Some(0), Some(60), None] {
            assert!(orphan_disposable_folder_eligible(&entri_yatim(
                "sekali-pakai-3",
                age,
                DisposableMarkerState::Foreign,
                DisposableOwnerState::Dead,
            )));
        }
        // Pemilik masih hidup: ditahan berapa pun umurnya,
        // termasuk melewati masa tenggang lama.
        for age in [Some(0), Some(ORPHAN_DISPOSABLE_MIN_AGE_SECS + 1)] {
            assert!(!orphan_disposable_folder_eligible(&entri_yatim(
                "sekali-pakai-3",
                age,
                DisposableMarkerState::Foreign,
                DisposableOwnerState::Alive,
            )));
        }
        // Pemilik tidak bisa dipastikan: tahan, jangan buang.
        assert!(!orphan_disposable_folder_eligible(&entri_yatim(
            "sekali-pakai-3",
            Some(ORPHAN_DISPOSABLE_MIN_AGE_SECS + 1),
            DisposableMarkerState::Foreign,
            DisposableOwnerState::Unknown,
        )));
        // Milik instans ini sendiri tidak pernah disapu.
        assert!(!orphan_disposable_folder_eligible(&entri_yatim(
            "sekali-pakai-3",
            Some(ORPHAN_DISPOSABLE_MIN_AGE_SECS + 1),
            DisposableMarkerState::Own,
            DisposableOwnerState::Dead,
        )));
    }

    #[test]
    fn folder_tanpa_penanda_atau_rusak_tetap_aturan_lama() {
        let day = ORPHAN_DISPOSABLE_MIN_AGE_SECS;
        for marker in [
            DisposableMarkerState::Missing,
            DisposableMarkerState::Corrupt,
        ] {
            assert!(orphan_disposable_folder_eligible(&entri_yatim(
                "sekali-pakai-3",
                Some(day),
                marker,
                DisposableOwnerState::Unknown,
            )));
            assert!(orphan_disposable_folder_eligible(&entri_yatim(
                "sekali-pakai-3",
                Some(day + 1),
                marker,
                DisposableOwnerState::Unknown,
            )));
            // Masih dalam masa tenggang: bisa milik instans
            // versi lama yang sedang jalan, jangan disentuh.
            assert!(!orphan_disposable_folder_eligible(&entri_yatim(
                "sekali-pakai-3",
                Some(day - 1),
                marker,
                DisposableOwnerState::Unknown,
            )));
            assert!(!orphan_disposable_folder_eligible(&entri_yatim(
                "sekali-pakai-3",
                Some(0),
                marker,
                DisposableOwnerState::Unknown,
            )));
            // Umur tidak diketahui atau mtime di masa depan.
            assert!(!orphan_disposable_folder_eligible(&entri_yatim(
                "sekali-pakai-3",
                None,
                marker,
                DisposableOwnerState::Unknown,
            )));
        }
    }

    #[test]
    fn symlink_dan_bukan_folder_selalu_ditolak() {
        let day = ORPHAN_DISPOSABLE_MIN_AGE_SECS;
        // Symlink/junction ditolak walau tua dan pemilik mati.
        let mut symlink = entri_yatim(
            "sekali-pakai-3",
            Some(day + 1),
            DisposableMarkerState::Foreign,
            DisposableOwnerState::Dead,
        );
        symlink.is_symlink = true;
        assert!(!orphan_disposable_folder_eligible(&symlink));
        // Berkas biasa ditolak.
        let mut berkas = entri_yatim(
            "sekali-pakai-3",
            Some(day + 1),
            DisposableMarkerState::Foreign,
            DisposableOwnerState::Dead,
        );
        berkas.is_dir = false;
        assert!(!orphan_disposable_folder_eligible(&berkas));
        // Folder profil normal tidak pernah disentuh.
        assert!(!orphan_disposable_folder_eligible(&entri_yatim(
            "WebView2",
            Some(day + 1),
            DisposableMarkerState::Foreign,
            DisposableOwnerState::Dead,
        )));
    }

    #[test]
    fn sapuan_folder_yatim_maks_dua_puluh_tertua_dulu() {
        let day = ORPHAN_DISPOSABLE_MIN_AGE_SECS;
        let mut entries = vec![
            entri_yatim(
                "WebView2",
                Some(day + 5),
                DisposableMarkerState::Foreign,
                DisposableOwnerState::Dead,
            ),
            // Muda tanpa penanda dan symlink tidak memakan jatah.
            entri_yatim(
                "sekali-pakai-1",
                Some(60),
                DisposableMarkerState::Missing,
                DisposableOwnerState::Unknown,
            ),
            entri_yatim(
                "sekali-pakai-2",
                Some(day + 5),
                DisposableMarkerState::Foreign,
                DisposableOwnerState::Dead,
            ),
        ];
        entries[2].is_symlink = true;
        // 30 folder layak dengan umur menaik mengikuti id,
        // campuran pemilik mati dan tanpa penanda tua.
        for id in 10..40u64 {
            let (marker, owner) = if id % 2 == 0 {
                (
                    DisposableMarkerState::Foreign,
                    DisposableOwnerState::Dead,
                )
            } else {
                (
                    DisposableMarkerState::Missing,
                    DisposableOwnerState::Unknown,
                )
            };
            entries.push(entri_yatim(
                &format!("sekali-pakai-{id}"),
                Some(day + id),
                marker,
                owner,
            ));
        }
        let picked = select_orphan_disposable_folders(&entries);
        // Tertua dulu: id terbesar paling tua, batas 20 per
        // mulai, sisanya menunggu mulai berikutnya.
        assert_eq!(picked.len(), ORPHAN_DISPOSABLE_MAX_PER_START);
        assert_eq!(picked.first().map(String::as_str), Some("sekali-pakai-39"));
        assert_eq!(picked.last().map(String::as_str), Some("sekali-pakai-20"));
        assert!(select_orphan_disposable_folders(&[]).is_empty());
        // Umur sama: nama menentukan urutan secara tetap.
        let seri = vec![
            entri_yatim(
                "sekali-pakai-8",
                Some(10),
                DisposableMarkerState::Foreign,
                DisposableOwnerState::Dead,
            ),
            entri_yatim(
                "sekali-pakai-7",
                Some(10),
                DisposableMarkerState::Foreign,
                DisposableOwnerState::Dead,
            ),
        ];
        assert_eq!(
            select_orphan_disposable_folders(&seri),
            vec!["sekali-pakai-7".to_string(), "sekali-pakai-8".to_string()]
        );
    }
}
