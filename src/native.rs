//! UI native Win32 Hampa: toolbar, tab bar, kolom alamat (EDIT),
//! beranda, dan panel digambar GDI langsung. WebView2 hanya untuk
//! isi situs, jadi beranda tidak menyalakan grup proses mesin web.
#![cfg(windows)]

use std::cell::RefCell;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::Foundation::{
    COLORREF, GlobalFree, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, COPYDATASTRUCT, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
    OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_SELECTED};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL,
    VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const CHROME_H: i32 = 88;

/// WM_MOUSELEAVE tidak diekspor windows-sys di fitur yang
/// aktif; nilai Win32-nya tetap 0x02A3.
const WM_MOUSELEAVE: u32 = 0x02A3;
/// WM_NCMOUSELEAVE juga tidak diekspor; nilai Win32 0x02A2.
const WM_NCMOUSELEAVE: u32 = 0x02A2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Panel {
    None,
    Bookmarks,
    History,
    Downloads,
    Settings,
    Extensions,
    /// Cari tab terbuka: bilah alamat jadi kolom saring,
    /// baris panel daftar tab sejenis tab aktif.
    Tabs,
    /// Mode baca: overlay native judul + blok teks polos
    /// hasil ekstraksi DOM tab aktif, dengan daftar isi
    /// heading di awal panel bila headingnya cukup. Halaman
    /// asal tidak diubah, klik daftar isi hanya menggulir
    /// panel ini, Esc/tombol tutup kembali ke halaman asal
    /// di posisi scroll yang sama.
    Reader,
    /// Info keamanan situs: overlay native status koneksi
    /// + daftar cookie situs aktif dari host. Baris daftar
    /// biasa; hanya baris hapus cookie yang bisa diklik.
    SiteInfo,
    /// Izin situs: daftar keputusan tersimpan profil
    /// aktif, klik baris mencabut keputusan itu.
    Permissions,
    /// Pertanyaan izin situs dari host: baris pilihan
    /// izinkan sekali / selalu izinkan / tolak. Menutup
    /// panel ini berarti tolak sekali.
    PermissionAsk,
    /// Daftar bacaan: baris cari, tiga pilihan status,
    /// baris hapus saringan selama saringan aktif, lalu
    /// per hasil tiga baris (judul buat membuka, tandai
    /// dibaca/belum, hapus). Native overlay, nol
    /// renderer baru.
    ReadingList,
    /// Kode QR alamat tab aktif: overlay native kartu
    /// putih QR hitam + alamat bersih + peringatan
    /// pemindaian. Klik isi tidak navigasi; bitmap hanya
    /// di memori selama panel terbuka.
    QrAddress,
}

#[derive(Clone, Debug)]
pub enum Action {
    Activate(usize),
    Close(usize),
    NewTab,
    Back,
    Forward,
    Reload,
    Home,
    Star,
    SleepOthers,
    Downloads,
    Navigate(String),
    PanelRow(usize),
    PanelClose,
    /// Klik judul panel mode baca yang selalu terlihat:
    /// gulir panel kembali ke atas/daftar isi (Uzume),
    /// tanpa tombol atau shortcut baru.
    ReaderScrollTop,
    /// Tombol "Salin" kepala panel mode baca, tepat di
    /// kiri tombol simpan: salin artikel yang sedang
    /// tampil ke clipboard. Tanpa shortcut baru; main
    /// yang menilai artikelnya ada atau tidak.
    ReaderCopyText,
    /// Tombol "Simpan teks" kepala panel mode baca:
    /// simpan artikel yang sedang tampil sebagai berkas
    /// teks lewat dialog simpan native. Tanpa shortcut
    /// baru; main yang menilai artikelnya ada atau tidak.
    ReaderSaveText,
    ImportBookmarks,
    ExportBookmarks,
    /// Tombol "Ekspor riwayat" panel Riwayat: klik
    /// pertama mempersenjatai konfirmasi di tombol yang
    /// sama, klik kedua membuka dialog simpan. Tanpa
    /// shortcut baru (masukan Surtur).
    ExportHistory,
    InstallExtension,
    OpenExtensionsFolder,
    Shortcut(String),
    /// Ganti nama grup: (nama lama, nama baru mentah).
    RenameGroup(String, String),
    /// Enter di editor bookmark (judul lalu alamat, kolom
    /// alamat yang sama): teks tahap ini. Main yang
    /// memutuskan lanjut tahap, simpan, atau tetap di
    /// editor dengan label penolakan.
    BookmarkEditStep(String),
    /// Esc di editor bookmark: batal, tidak ada yang diubah.
    BookmarkEditCancel,
    /// Enter di kolom cari bookmark: selesai mengetik,
    /// saringan tetap berlaku dan panel tetap terbuka;
    /// teks kueri tidak pernah jadi navigasi.
    BookmarkSearchApply,
    /// Esc di kolom cari bookmark: keluar saringan,
    /// panel kembali penuh tanpa navigasi dan tanpa
    /// mengubah bookmark apa pun.
    BookmarkSearchCancel,
    /// Enter di kolom cari riwayat: selesai mengetik,
    /// saringan tetap berlaku dan panel tetap terbuka;
    /// teks kueri tidak pernah jadi navigasi.
    HistorySearchApply,
    /// Esc di kolom cari riwayat: keluar saringan,
    /// panel kembali penuh tanpa navigasi dan tanpa
    /// mengubah riwayat apa pun.
    HistorySearchCancel,
    /// Enter di kolom cari daftar bacaan: selesai
    /// mengetik, saringan kata kunci + status tetap
    /// berlaku dan panel tetap terbuka; teks kueri
    /// tidak pernah jadi navigasi.
    ReadingSearchApply,
    /// Esc di kolom cari daftar bacaan: keluar
    /// saringan, panel kembali penuh tanpa navigasi
    /// dan tanpa mengubah daftar bacaan apa pun.
    ReadingSearchCancel,
    /// Panah atas/bawah di kolom cari tab: hanya sorotan
    /// hasil yang pindah (true = bawah), fokus dan teks
    /// tetap di kolom cari, tab tidur tidak dibangunkan
    /// (masukan Hathor/Frigg).
    TabSearchMove(bool),
    /// Enter di kolom cari tab: lompat ke tab yang sedang
    /// disorot menurut id-nya, panel tutup; teks kueri
    /// tidak pernah jadi navigasi (masukan Khonsu/Hathor).
    TabSearchEnter,
    /// Teks kolom alamat berubah oleh pengguna (ketik, hapus,
    /// tempel, potong): main menghitung saran alamat lokal.
    /// Perubahan programatis tidak pernah mengirim ini.
    AddressEdited(String),
    /// URL dari instans kedua profil sama (single-instance).
    OpenExternal(String),
}

#[derive(Clone, Default)]
pub struct TabSnap {
    pub title: String,
    pub kind: String,
    pub sleeping: bool,
    pub loading: bool,
    pub crashed: bool,
    pub left_secs: Option<u64>,
    pub pinned: bool,
    pub muted: bool,
    /// Favicon 16x16 BGRA premultiplied siap AlphaBlend;
    /// None berarti penanda netral favicon_letter.
    pub favicon: Option<hampa::logic::FaviconPixels>,
    pub favicon_letter: char,
    pub group: Option<String>,
    pub groupable: bool,
    /// Indeks tab asli; snap hanya berisi tab terlihat, grup
    /// terlipat tampil satu label di anggota pertamanya.
    pub real_index: usize,
    /// Some(jumlah anggota) kalau entri ini label grup terlipat.
    pub collapsed_count: Option<usize>,
}

/// Satu saran alamat siap gambar: judul, url, ter-bookmark,
/// dan favicon 16x16 dari cache memori profil aktif bila
/// situsnya sudah dibuka sesi ini. None berarti penanda
/// netral garis abu-abu di slot ikon yang sama (bookmark
/// buat bookmark, jam buat riwayat), bukan unduhan baru.
#[derive(Clone, PartialEq, Eq)]
pub struct SuggestionSnap {
    pub title: String,
    /// URL kanonis xn--: yang diisi ke kolom alamat dan
    /// dibuka saat saran dipilih, dan kunci favicon.
    pub url: String,
    /// Bentuk tampil label saran (unicode IDN aman atau
    /// xn-- bila ragu/sakelar selalu-punycode menyala).
    pub display_url: String,
    /// Host asli bila nama pengguna alamat ini
    /// menyerupai domain tepercaya, dihitung main saat
    /// tampil saja di RAM; label saran menyebutnya
    /// paling depan supaya pemotongan panel sempit
    /// mengorbankan nama pengguna/path lebih dulu.
    pub real_host: Option<String>,
    pub bookmarked: bool,
    pub favicon: Option<hampa::logic::FaviconPixels>,
}

/// Isi panel QR siap gambar: alamat bersih yang persis
/// masuk QR dan matriks modulnya. Hanya ada selama panel
/// QR terbuka; sesudah tutup tidak ada jejak di mana pun.
#[derive(Clone)]
pub struct QrSnap {
    pub address: String,
    pub code: hampa::logic::QrCode,
}

#[derive(Clone)]
pub struct Snap {
    pub tabs: Vec<TabSnap>,
    pub active: usize,
    /// Id tab aktif asli; berubah = ganti tab, teks bilah
    /// alamat wajib mengikuti tab baru walau kolom alamat
    /// sedang fokus (tab baru/beranda memfokuskannya
    /// sebelum sync, URL tab lama tidak boleh tertinggal).
    pub active_id: u64,
    pub url: String,
    /// Ikon keamanan bilah alamat (logic::
    /// address_security_icon): "encrypted" gembok,
    /// "insecure"/"local"/"invalid-cert" peringatan,
    /// "none" tanpa ikon (beranda/skema lain/tab tanpa
    /// webview hidup).
    pub security: String,
    pub ram_mb: u64,
    pub ram_limit_mb: u64,
    pub dark: bool,
    /// Id tema shell aktif (logic::THEMES).
    pub theme: String,
    /// Path wallpaper beranda pilihan user, kosong =
    /// langit prosedural.
    pub wallpaper: String,
    pub lang_en: bool,
    /// Nama profil yang sedang aktif jalan (bukan pilihan
    /// berikutnya di Pengaturan), buat kepala menu.
    pub profile: String,
    pub bookmarked: bool,
    pub home_active: bool,
    pub loading: bool,
    pub crashed_active: bool,
    pub sleeping_tabs: usize,
    pub panel: Panel,
    pub panel_title: String,
    pub panel_rows: Vec<(String, String)>,
    /// Peta daftar isi mode baca: (baris daftar isi,
    /// baris heading tujuannya) buat penanda bagian aktif
    /// mengikuti gulir. Kosong di panel lain. Memori saja.
    pub reader_toc_targets: Vec<(usize, usize)>,
    /// Artikel mode baca sedang tampil dan bisa disalin
    /// atau disimpan sebagai teks: tombol "Salin" dan
    /// "Simpan teks" kepala panel hanya dilukis dan bisa
    /// diklik saat true, jadi keadaan membaca/tidak
    /// tersedia tidak menjanjikan isi yang belum ada.
    pub reader_text_actions: bool,
    /// Baris panel cari tab yang disorot panah atas/bawah;
    /// None di panel lain atau hasil kosong. Main yang
    /// memetakannya dari TabId yang disorot.
    pub panel_highlight: Option<usize>,
    pub downloads_active: usize,
    pub scale: f64,
    /// Saran alamat maks 8 dari bookmark+riwayat profil
    /// aktif, dihitung main sekalian favicon cache-nya.
    /// Kosong di tab privat/sekali pakai dan mode
    /// cari/ganti nama.
    pub suggestions: Vec<SuggestionSnap>,
    /// Keadaan menu "Tambah ke daftar bacaan" tab aktif:
    /// "ok", "private", "sekali", "home", atau "invalid".
    /// Selain ok item menu nonaktif berlabel alasannya,
    /// jadi tab privat/sekali pakai/beranda tidak pernah
    /// masuk daftar persisten tanpa user sadar.
    pub reading_add: String,
    /// Konfirmasi ekspor riwayat sedang dipersenjatai:
    /// tombol panel Riwayat berganti label peringatan
    /// berkas tidak terenkripsi berisi alamat lengkap
    /// profil aktif saja, klik kedua membuka dialog
    /// simpan (masukan Baldur/Surtur).
    pub history_export_armed: bool,
    /// Keadaan menu "Simpan halaman sebagai PDF" tab
    /// aktif: "ok", "home", "sleeping", "busy", atau
    /// "invalid" (logic::pdf_save_state). Selain ok item
    /// menu nonaktif berlabel alasannya; beranda tidak
    /// membuat WebView2 baru dan tab tidur tidak
    /// dibangunkan diam-diam.
    pub pdf_save: String,
    /// Keadaan menu tangkapan layar PNG halaman terlihat
    /// tab aktif: "ok", "home", "sleeping", "busy", atau
    /// "invalid" (logic::screenshot_save_state). Selain
    /// ok item menu nonaktif berlabel alasannya; beranda
    /// tidak membuat WebView2 baru dan tab tidur tidak
    /// dibangunkan diam-diam.
    pub screenshot_save: String,
    /// Keadaan menu "Buka di tab privat" tab aktif: "ok",
    /// "private", "sekali", "home", "sleeping", atau
    /// "invalid" (logic::open_private_state). Selain ok
    /// item menu nonaktif berlabel alasannya; hanya tab
    /// normal http/https aktif yang boleh.
    pub open_private: String,
    /// Keadaan menu "Buka di tab sekali pakai" tab aktif:
    /// "ok", "sekali", "home", "sleeping", "toolong", atau
    /// "invalid" (logic::open_disposable_state). Selain ok
    /// item menu nonaktif berlabel alasannya; tab normal
    /// dan privat http/https aktif yang boleh.
    pub open_disposable: String,
    /// Grup tertutup terakhir yang bisa dipulihkan utuh:
    /// "nama\tjumlah", kosong bila tidak ada. Memori saja.
    pub closed_group: String,
    /// Keadaan menu "Salin judul dan alamat" tab aktif:
    /// "ok", "home", atau "invalid"
    /// (logic::copy_title_address_state). Selain ok item
    /// menu nonaktif berlabel alasannya; tab tidur dan
    /// tab privat/sekali pakai yang alamatnya sah tetap ok.
    pub copy_title_address: String,
    /// Keadaan menu "Salin alamat bersih" tab aktif:
    /// "ok", "home", atau "invalid"
    /// (logic::clean_address_state). Selain ok item menu
    /// nonaktif berlabel alasannya; hanya http/https.
    pub copy_clean_address: String,
    /// Keadaan menu mode baca tab aktif: "ok", "home",
    /// "sleeping", atau "invalid"
    /// (logic::reader_menu_state). Selain ok item menu
    /// nonaktif berlabel alasannya; beranda tidak membuat
    /// WebView2 dan tab tidur tidak dibangunkan.
    pub reader_menu: String,
    /// Keadaan item menu picture-in-picture tab aktif:
    /// "active", "ok", "home", "sleeping", atau "invalid"
    /// (logic::pip_menu_state). Label masuk/keluar berubah
    /// mengikuti status PiP tab aktif; selain ok/active
    /// item nonaktif berlabel alasannya, beranda tidak
    /// membuat WebView2 dan tab tidur tidak dibangunkan.
    pub pip_menu: String,
    /// Keadaan item menu Info situs tab aktif: "ok",
    /// "home", "sleeping", atau "invalid"
    /// (logic::site_info_menu_state). Selain ok item
    /// nonaktif berlabel alasannya; beranda tidak
    /// membuat WebView2 dan tab tidur tidak dibangunkan.
    pub site_info_menu: String,
    /// Keadaan menu QR alamat tab aktif: "ok", "home",
    /// "toolong", atau "invalid" (logic::qr_menu_state).
    /// Selain ok item menu nonaktif berlabel alasannya;
    /// tab tidur dinilai dari alamat tersimpan tanpa
    /// dibangunkan, privat/sekali pakai boleh.
    pub qr_menu: String,
    /// Keadaan menu "Salin tautan Markdown bersih" tab aktif:
    /// "ok", "home", atau "invalid"
    /// (logic::markdown_link_state). Selain ok item menu
    /// nonaktif berlabel alasannya; hanya http/https, tab
    /// tidur dinilai dari alamat tersimpan tanpa dibangunkan.
    pub copy_markdown_link: String,
    /// Keadaan menu "Salin semua tautan tab sebagai
    /// Markdown": "ok", "empty", atau "toomany"
    /// (logic::all_tabs_markdown_state). Selain ok item
    /// menu nonaktif berlabel alasannya; hanya tab normal
    /// http/https yang terhitung, tab tidur dinilai dari
    /// alamat tersimpan tanpa dibangunkan.
    pub copy_all_markdown_links: String,
    /// Isi panel QR selama Panel::QrAddress terbuka.
    pub qr_panel: Option<QrSnap>,
    /// Penanda tetap bilah alamat tab aktif bila nama
    /// pengguna alamatnya menyerupai domain: teks
    /// singkat menyebut host sebenarnya, kosong bila
    /// tidak ada. Dihitung main di memori dari URL
    /// tab aktif tiap sync, jenis tab apa pun
    /// termasuk privat, sekali pakai, dan tidur;
    /// tidak pernah disimpan. Tanpa shortcut baru.
    pub address_warning: String,
}

impl Default for Snap {
    fn default() -> Self {
        Self {
            tabs: Vec::new(),
            active: 0,
            active_id: 0,
            url: String::new(),
            security: "none".to_string(),
            ram_mb: 0,
            ram_limit_mb: 1024,
            dark: true,
            theme: "malam".to_string(),
            wallpaper: String::new(),
            lang_en: false,
            profile: String::new(),
            bookmarked: false,
            home_active: true,
            loading: false,
            crashed_active: false,
            sleeping_tabs: 0,
            panel: Panel::None,
            panel_title: String::new(),
            panel_rows: Vec::new(),
            reader_toc_targets: Vec::new(),
            reader_text_actions: false,
            panel_highlight: None,
            downloads_active: 0,
            scale: 1.0,
            suggestions: Vec::new(),
            reading_add: "invalid".to_string(),
            history_export_armed: false,
            pdf_save: "invalid".to_string(),
            screenshot_save: "invalid".to_string(),
            open_private: "invalid".to_string(),
            open_disposable: "invalid".to_string(),
            closed_group: String::new(),
            copy_title_address: "invalid".to_string(),
            copy_clean_address: "invalid".to_string(),
            reader_menu: "invalid".to_string(),
            pip_menu: "invalid".to_string(),
            site_info_menu: "invalid".to_string(),
            qr_menu: "invalid".to_string(),
            copy_markdown_link: "invalid".to_string(),
            copy_all_markdown_links: "empty".to_string(),
            qr_panel: None,
            address_warning: String::new(),
        }
    }
}

struct Shared {
    snap: Snap,
    actions: Vec<Action>,
    wake: Option<Box<dyn Fn()>>,
    edit: HWND,
    old_proc: isize,
    old_edit_proc: isize,
    /// Daftar saran alamat native (LISTBOX popup) dibuat
    /// sekali di install, disembunyikan sampai ada saran.
    /// Nol proses/renderer baru, fokus tetap di EDIT.
    list: HWND,
    old_list_proc: isize,
    /// Pilihan saran aktif; None = teks ketikan asli.
    suggest_sel: Option<usize>,
    /// Teks ketikan asli sebelum pratinjau panah, dipulihkan
    /// Esc dan panah yang memutar kembali ke awal.
    suggest_query: String,
    /// Daftar boleh tampil hanya sesudah pengguna mengedit
    /// teks; Esc/klik luar/kehilangan fokus mematikannya
    /// supaya daftar tidak muncul lagi tanpa mengetik.
    suggest_armed: bool,
    /// Penekan EN_CHANGE saat teks EDIT diubah programatis
    /// (sync URL, pratinjau panah, pulih Esc, mode cari/
    /// ganti nama): perubahan itu bukan ketikan pengguna.
    suppress_edit_change: bool,
    font: HFONT,
    /// Huruf logo beranda 54px, dibuat sekali di install.
    font_logo: HFONT,
    /// Huruf isi mode baca 18px dan judulnya 30px, dibuat
    /// sekali di install; panel lain tetap font biasa.
    font_reader: HFONT,
    font_reader_title: HFONT,
    brush_field: HBRUSH,
    find_mode: bool,
    /// True selama kolom EDIT asli tinggal di pill
    /// "Cari di web" beranda: klik pill memindahkan
    /// EDIT ke pill (ketikan tampil di pill, Enter
    /// mencari, Esc batal), bukan sekadar lukisan
    /// yang memfokuskan kolom alamat atas.
    home_search: bool,
    /// True selama teks EDIT adalah placeholder semu
    /// ("Cari di web..." di pill/kolom alamat beranda
    /// kosong; cue banner tidak tampil tanpa manifest
    /// comctl32 v6). Ketikan pertama menggantinya,
    /// Enter membacanya sebagai kosong, salin/pilih
    /// semua ditahan, warna teks redup.
    edit_placeholder: bool,
    /// EDIT kosong menurut perubahan terakhir, buat
    /// placeholder muncul lagi sesudah teks dihapus.
    edit_empty: bool,
    /// Kueri cari halaman terakhir, memori saja.
    find_query: String,
    /// Gulir maksimum panel mode baca hasil ukur lukisan
    /// terakhir (tinggi isi membungkus tidak tetap), dipakai
    /// roda mouse dan tombol gulir. Cell karena paint
    /// memegang &Shared.
    reader_scroll_max: std::cell::Cell<i32>,
    /// Area klik baris mode baca yang bisa diklik hasil
    /// lukisan terakhir (tautan artikel dan baris daftar
    /// isi): (nomor baris panel, rect layar). Diisi ulang
    /// tiap paint_reader dari baris yang benar-benar
    /// terlihat, jadi klik tidak pernah menebak geometri
    /// teks membungkus. RefCell karena paint memegang
    /// &Shared.
    reader_click_rects: RefCell<Vec<(usize, RECT)>>,
    /// Posisi y awal tiap baris panel mode baca relatif
    /// terhadap awal isi (sebelum gulir), hasil ukur
    /// lukisan terakhir. Klik daftar isi menggulir ke
    /// posisi baris heading tujuannya dari peta ini;
    /// baris di luar peta = basi, tidak melompat.
    reader_row_tops: RefCell<Vec<i32>>,
    /// Huruf tautan mode baca 18px bergaris bawah, dibuat
    /// sekali di install.
    font_reader_link: HFONT,
    /// Huruf istilah daftar definisi mode baca 18px tebal,
    /// dibuat sekali di install; ketebalannya penanda
    /// buatan UI yang tidak bisa ditiru isi halaman.
    font_reader_bold: HFONT,
    /// Some(nama grup lama) selama kolom alamat dipakai
    /// mengedit nama grup; Enter menerapkan, Esc batal.
    rename_mode: Option<String>,
    /// True selama kolom alamat dipakai mengedit bookmark
    /// (judul lalu alamat). Tahap dan indeksnya milik main;
    /// native hanya menahan saran, menimpa teks, dan
    /// meneruskan Enter/Esc sebagai aksi edit.
    bookmark_edit: bool,
    /// True selama kolom alamat dipakai menyaring panel
    /// Bookmark. Kueri dan hasil milik main; native hanya
    /// menahan saran, meneruskan ketikan sebagai
    /// AddressEdited, Enter sebagai BookmarkSearchApply,
    /// dan Esc sebagai BookmarkSearchCancel.
    bookmark_search: bool,
    /// True selama kolom alamat dipakai menyaring panel
    /// Riwayat. Kueri dan hasil milik main; native hanya
    /// menahan saran, meneruskan ketikan sebagai
    /// AddressEdited, Enter sebagai HistorySearchApply,
    /// dan Esc sebagai HistorySearchCancel.
    history_search: bool,
    /// True selama kolom alamat dipakai menyaring panel
    /// Daftar bacaan. Kueri, status, dan hasil milik
    /// main; native hanya menahan saran, meneruskan
    /// ketikan sebagai AddressEdited, Enter sebagai
    /// ReadingSearchApply, dan Esc sebagai
    /// ReadingSearchCancel.
    reading_search: bool,
    panel_scroll: i32,
    hover: (i32, i32),
    /// Hit-test nonclient terakhir (HTMINBUTTON dan
    /// kawan-kawan) buat hover tombol window yang
    /// digambar sendiri sejajar strip tab; 0 = tidak ada.
    hover_nc: u32,
    /// Jendela aktif; tombol window meredup saat tidak.
    window_active: bool,
    /// Umpan balik singkat di chrome native (mis. "Alamat
    /// tersalin"), hilang sendiri lewat timer, tanpa dialog
    /// dan tanpa WebView2 baru.
    toast: Option<String>,
    /// Cache double-buffer (HDC, HBITMAP, w, h):
    /// bitmap sebesar jendela tidak dialokasi ulang
    /// tiap paint/hover.
    paint_cache: std::cell::Cell<(isize, isize, i32, i32)>,
    /// Cache wallpaper terdecode: (path, ukuran berkas,
    /// mtime nanodetik, bitmap GDI+ sebagai isize).
    /// Didecode sekali (downscale, milik sendiri),
    /// dibuang saat path/ukuran/mtime berubah, saat
    /// wallpaper dikosongkan, dan saat beranda tidak
    /// tampil; gagal decode disimpan sebagai 0 supaya
    /// tidak dicoba tiap paint.
    wallpaper_cache: RefCell<Option<(String, u64, i128, isize)>>,
    /// Cache ikon pintasan terdecode (bitmap GDI+ per
    /// SHORTCUTS, 0 = gagal, huruf fallback). Didecode
    /// sekali dari byte bundel saat beranda tampil,
    /// dibuang saat beranda tidak tampil supaya bitmap
    /// tidak menahan RAM selama browsing.
    shortcut_icon_cache: RefCell<Option<Vec<isize>>>,
}

/// Id timer toast; WM_TIMER lain diteruskan ke proc lama.
const TOAST_TIMER_ID: usize = 0x4841;

thread_local! {
    static SHARED: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain([0]).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

struct Palette {
    bg: COLORREF,
    bg2: COLORREF,
    fg: COLORREF,
    muted: COLORREF,
    line: COLORREF,
    field: COLORREF,
    accent: COLORREF,
}

fn palette_theme(id: &str) -> Palette {
    let t = hampa::logic::theme_palette(id);
    let c = |v: hampa::logic::Rgb| rgb(v.0, v.1, v.2);
    Palette {
        bg: c(t.bg), bg2: c(t.bg2), fg: c(t.fg), muted: c(t.muted),
        line: c(t.line), field: c(t.field), accent: c(t.accent),
    }
}

fn s(scale: f64, v: i32) -> i32 {
    (v as f64 * scale).round() as i32
}

/// Tinggi baris caption/tab dan lebar satu tombol window.
/// Client area diperluas ke caption (WM_NCCALCSIZE), jadi
/// strip tab dan tombol minimize/maximize/close satu
/// baris seperti Chrome, tanpa baris judul terpisah.
const CAPTION_H: i32 = 40;
const CAPTION_BTN_W: i32 = 46;

unsafe fn has_caption(hwnd: HWND) -> bool {
    GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION != 0
}

/// Rect tiga tombol window di ujung kanan baris tab:
/// [minimize, maximize/restore, close].
fn caption_btn_rects(w: i32, scale: f64) -> [RECT; 3] {
    let bw = s(scale, CAPTION_BTN_W);
    let h = s(scale, CAPTION_H);
    [0, 1, 2].map(|i| RECT {
        left: w - bw * (3 - i),
        top: 0,
        right: w - bw * (2 - i),
        bottom: h,
    })
}

/// Ruang kanan strip tab yang ditempati tombol window;
/// layar penuh tanpa caption tidak menyisihkan ruang.
unsafe fn caption_reserve(hwnd: HWND, scale: f64) -> i32 {
    if has_caption(hwnd) { s(scale, CAPTION_BTN_W * 3) } else { 0 }
}

/// Tata letak toolbar satu sumber buat lukisan, klik,
/// dan kolom alamat. Rect tombol: [back, fwd, reload,
/// home, star, ram, dl, menu]; None berarti tombol itu
/// terlipat ke menu pada lebar jendela ini (keputusan
/// logic::toolbar_fold dari lebar area klien dalam DIP),
/// jadi tidak digambar dan tidak bisa diklik, dan kolom
/// alamat memakai ruangnya. Kembali, muat ulang, dan
/// menu selalu ada; tidak ada kontrol/proses baru.
struct ToolbarLayout {
    rects: [Option<RECT>; 8],
    fold: hampa::logic::ToolbarFold,
}

fn toolbar_layout(w: i32, scale: f64) -> ToolbarLayout {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let fold = hampa::logic::toolbar_fold((w as f64 / scale).round() as i32);
    let y = s(scale, 46);
    let h = s(scale, 36);
    let bw = s(scale, 38);
    let mut rects: [Option<RECT>; 8] = [None; 8];
    // Kiri: kembali, maju, muat ulang, beranda yang masih
    // tampil berurutan rapat dari margin kiri.
    let mut x = s(scale, 6);
    for (i, shown) in [true, fold.show_forward, true, fold.show_home].iter().enumerate() {
        if *shown {
            rects[i] = Some(RECT { left: x, top: y, right: x + bw, bottom: y + h });
            x += bw + s(scale, 2);
        }
    }
    // Kanan: menu selalu di ujung, lalu unduhan, meter
    // RAM, bintang yang masih tampil menempel ke kirinya,
    // jadi urutan kiri-ke-kanan bintang, RAM, unduhan,
    // menu tidak berubah saat sebagian terlipat.
    let mut right = w - s(scale, 6);
    for (i, shown, width) in [
        (7usize, true, 38),
        (6, fold.show_downloads, 44),
        (5, fold.show_ram, 118),
        (4, fold.show_star, 38),
    ] {
        if shown {
            let bw = s(scale, width);
            rects[i] = Some(RECT { left: right - bw, top: y, right, bottom: y + h });
            right -= bw;
        }
    }
    ToolbarLayout { rects, fold }
}

/// Lebar chip penanda nama pengguna mirip domain di
/// kiri kolom alamat. Nol bila tidak ada penanda;
/// jendela sempit chip menyusut dan akhirnya hilang
/// supaya kolom alamat tetap bisa dipakai, rincian
/// info situs tetap menyebut host sebenarnya.
fn address_warning_width(w: i32, scale: f64, warning: &str) -> i32 {
    if warning.is_empty() {
        return 0;
    }
    let base = base_edit_rect(w, scale);
    let avail = base.right - base.left;
    let desired = s(
        scale,
        (warning.chars().count() as i32 * 7 + 20).clamp(130, 270),
    );
    let chip = desired.min((avail - s(scale, 140)).max(0));
    if chip < s(scale, 70) {
        0
    } else {
        chip
    }
}

fn base_edit_rect(w: i32, scale: f64) -> RECT {
    let layout = toolbar_layout(w, scale);
    // Alamat di antara tombol kiri terakhir yang tampil
    // dan tombol kanan pertama yang tampil (menu selalu
    // ada), jadi tombol terlipat mengembalikan ruangnya
    // ke alamat dan tidak ada yang tumpang tindih.
    let left_end = layout.rects[..4]
        .iter()
        .flatten()
        .map(|r| r.right)
        .max()
        .unwrap_or(s(scale, 6));
    let right_start = layout.rects[4..]
        .iter()
        .flatten()
        .map(|r| r.left)
        .min()
        .unwrap_or(w - s(scale, 6));
    RECT {
        left: left_end + s(scale, 8),
        top: s(scale, 49),
        right: right_start - s(scale, 4),
        bottom: s(scale, 79),
    }
}

/// Lebar slot ikon keamanan di kiri bilah alamat; nol
/// bila tidak ada ikon (beranda), jadi kolom alamat
/// tidak bergeser tanpa alasan.
fn security_icon_width(scale: f64, security: &str) -> i32 {
    if security == "none" || security.is_empty() {
        0
    } else {
        s(scale, 30)
    }
}

/// Rect slot ikon keamanan: kiri dalam pill bilah
/// alamat, sebelum chip penanda dan kolom EDIT.
fn security_icon_rect(w: i32, scale: f64, security: &str) -> RECT {
    let base = base_edit_rect(w, scale);
    RECT {
        left: base.left,
        top: s(scale, 49),
        right: base.left + security_icon_width(scale, security),
        bottom: s(scale, 79),
    }
}

/// Rect kolom alamat EDIT: digeser kanan selebar slot
/// ikon keamanan dan chip penanda selama keduanya
/// tampil, jadi keduanya tetap terlihat di bilah
/// alamat dan tidak tertutup EDIT.
fn edit_rect(w: i32, scale: f64, warning: &str, security: &str) -> RECT {
    let base = base_edit_rect(w, scale);
    let chip = address_warning_width(w, scale, warning);
    let icon = security_icon_width(scale, security);
    RECT {
        left: base.left
            + if icon > 0 { icon + s(scale, 2) } else { 0 }
            + if chip > 0 { chip + s(scale, 4) } else { 0 },
        ..base
    }
}

/// Lebar tab minimum di strip; di bawah ini tab tidak
/// lagi menyusut, melainkan masuk overflow. Tab selebar
/// ini hanya memuat favicon di tengah: judul dan tombol
/// × disembunyikan (zona klik × selebar 26px akan
/// menelan hampir seluruh tab, klik buat mengaktifkan
/// malah menutup tab).
const TAB_MIN_W: i32 = 28;
/// Tab lebih sempit dari ini tampil favicon saja.
const TAB_NARROW_W: i32 = 64;

/// Tata letak strip tab satu sumber buat lukisan dan
/// klik: tab yang tampil (mulai indeks `start` di
/// snapshot), tombol overflow `»N` bila ada tab yang
/// tidak muat, dan tombol tab baru. Semuanya selalu di
/// dalam jendela; tab aktif selalu tampil.
struct TabStrip {
    start: usize,
    rects: Vec<RECT>,
    hidden: usize,
    overflow: Option<RECT>,
    new_tab: RECT,
}

fn tab_strip(w: i32, n: usize, active: usize, scale: f64, caption_w: i32) -> TabStrip {
    let top = s(scale, 6);
    let bottom = s(scale, 40);
    let new_w = s(scale, 38);
    let gap = if n > 8 { s(scale, 2) } else { s(scale, 4) };
    // Ruang tab: sesudah margin kiri 8, sebelum celah 4,
    // tombol +, dan margin kanan 2 (anggaran yang sama
    // dengan strip lama, jadi jumlah tab yang muat tidak
    // berkurang gara-gara overflow).
    let avail = w - caption_w - s(scale, 8) - s(scale, 4) - new_w - s(scale, 2);
    let fits = hampa::logic::tab_strip_capacity(avail, gap, s(scale, TAB_MIN_W)) >= n;
    let (start, shown, hidden, overflow_w) = if fits {
        (0, n, 0, 0)
    } else {
        // Tombol overflow memakan ruang sendiri selebar
        // labelnya (» + jumlah tersembunyi, maks 4 digit
        // yang digambar), kapasitas dihitung ulang.
        let digits = n.to_string().len().min(4) as i32;
        let ow = s(scale, 26 + digits * 8);
        let cap = hampa::logic::tab_strip_capacity(
            avail - ow - gap,
            gap,
            s(scale, TAB_MIN_W),
        )
        .max(1);
        let (start, end) = hampa::logic::tab_strip_window(n, active, cap);
        (start, end - start, n - (end - start), ow)
    };
    let tab_avail = avail - if hidden > 0 { overflow_w + gap } else { 0 };
    let tw = if shown == 0 {
        0
    } else {
        ((tab_avail - gap * (shown as i32 - 1)) / shown as i32)
            .clamp(1, s(scale, 210))
    };
    let rects: Vec<RECT> = (0..shown)
        .map(|i| RECT {
            left: s(scale, 8) + i as i32 * (tw + gap),
            top,
            right: s(scale, 8) + i as i32 * (tw + gap) + tw,
            bottom,
        })
        .collect();
    let after_tabs = rects.last().map(|r| r.right).unwrap_or(s(scale, 8));
    let overflow = (hidden > 0).then(|| RECT {
        left: after_tabs + gap,
        top,
        right: after_tabs + gap + overflow_w,
        bottom,
    });
    let new_left = overflow.map(|r| r.right).unwrap_or(after_tabs) + s(scale, 4);
    TabStrip {
        start,
        rects,
        hidden,
        overflow,
        new_tab: RECT { left: new_left, top, right: new_left + new_w, bottom },
    }
}

/// Pintasan beranda tetap: nama, alamat, huruf fallback,
/// dan favicon asli situs yang dibundel di exe (total
/// ~6,2 KB, PNG terkompres lossless, piksel persis
/// aslinya). Dibundel, bukan diunduh: beranda tampil
/// utuh seketika dan offline, nol jaringan, nol cache
/// disk yang bisa basi. Decode gagal jatuh ke huruf.
const SHORTCUTS: &[(&str, &str, &str, &[u8])] = &[
    ("YouTube", "https://youtube.com", "Y", include_bytes!("../assets/icons/youtube.png")),
    ("Google", "https://google.com", "G", include_bytes!("../assets/icons/google.png")),
    ("GitHub", "https://github.com", "Gh", include_bytes!("../assets/icons/github.png")),
    ("Wikipedia", "https://id.wikipedia.org", "W", include_bytes!("../assets/icons/wikipedia.png")),
    ("DuckDuckGo", "https://duckduckgo.com", "D", include_bytes!("../assets/icons/duckduckgo.png")),
    ("Instagram", "https://instagram.com", "Ig", include_bytes!("../assets/icons/instagram.png")),
];

/// Rect search pill beranda: kliknya memindahkan kolom
/// EDIT asli masuk ke pill ini (satu kontrol EDIT yang
/// sama, ketikan tampil di pill, Enter mencari).
fn search_rect(w: i32, h: i32, scale: f64) -> RECT {
    let cw = s(scale, 620).min((w - s(scale, 64)).max(s(scale, 200)));
    let hh = (h - s(scale, CHROME_H)).max(1);
    // Jendela pendek: pill naik supaya shortcut + label +
    // status di bawahnya tidak terpotong/tumpang tindih.
    let top = (s(scale, CHROME_H) + hh * 52 / 100)
        .min(h - s(scale, 44 + 88 + 34 + 48))
        .max(s(scale, CHROME_H + 120));
    RECT {
        left: (w - cw) / 2,
        top,
        right: (w + cw) / 2,
        bottom: top + s(scale, 48),
    }
}

/// Shortcut beranda sebaris ikon bulat + label di bawah,
/// di atas horizon. Rect ini area klik/hover utuh
/// (lingkaran + label), satu sumber buat lukisan dan klik.
fn shortcut_rects(w: i32, h: i32, scale: f64) -> Vec<RECT> {
    let cell_w = s(scale, 104).min(((w - s(scale, 16)) / SHORTCUTS.len() as i32).max(s(scale, 48)));
    let total = cell_w * SHORTCUTS.len() as i32;
    let x0 = ((w - total) / 2).max(s(scale, 8));
    let y0 = search_rect(w, h, scale).bottom + s(scale, 34);
    SHORTCUTS
        .iter()
        .enumerate()
        .map(|(i, _)| {
            let cx = x0 + i as i32 * cell_w;
            RECT {
                left: cx,
                top: y0,
                right: cx + cell_w,
                bottom: y0 + s(scale, 88),
            }
        })
        .collect()
}

/// Indeks shortcut beranda di bawah titik, buat hover
/// highlight + kursor tangan. Satu sumber rect yang sama
/// dengan lukisan dan klik, jadi tidak bisa meleset.
fn shortcut_index_at(w: i32, h: i32, scale: f64, x: i32, y: i32) -> Option<usize> {
    shortcut_rects(w, h, scale)
        .iter()
        .position(|r| in_rect(r, x, y))
}

fn panel_row_rects(w: i32, h: i32, n: usize, scale: f64, import_row: bool) -> Vec<RECT> {
    let top = s(scale, CHROME_H) + s(scale, 64) + if import_row { s(scale, 44) } else { 0 };
    (0..n)
        .map(|i| RECT {
            left: s(scale, 24),
            top: top + i as i32 * s(scale, 40),
            right: w - s(scale, 24),
            bottom: (top + (i as i32 + 1) * s(scale, 40)).min(h),
        })
        .collect()
}

fn in_rect(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

unsafe fn fill(hdc: HDC, r: &RECT, color: COLORREF) {
    let brush = CreateSolidBrush(color);
    FillRect(hdc, r, brush);
    DeleteObject(brush as _);
}

unsafe fn round_card(hdc: HDC, r: &RECT, fill_color: COLORREF, line: COLORREF) {
    let brush = CreateSolidBrush(fill_color);
    let pen = CreatePen(PS_SOLID, 1, line);
    let old_b = SelectObject(hdc, brush as _);
    let old_p = SelectObject(hdc, pen as _);
    RoundRect(hdc, r.left, r.top, r.right, r.bottom, 16, 16);
    SelectObject(hdc, old_p);
    SelectObject(hdc, old_b);
    DeleteObject(pen as _);
    DeleteObject(brush as _);
}

/// Elips isi prosedural (bulan, horizon, ikon bulat):
/// nol aset gambar, brush/pen dibuat lalu dibuang.
unsafe fn ellipse_fill(hdc: HDC, r: &RECT, fill_color: COLORREF, line: COLORREF, line_w: i32) {
    let brush = CreateSolidBrush(fill_color);
    let pen = CreatePen(PS_SOLID, line_w.max(1), line);
    let old_b = SelectObject(hdc, brush as _);
    let old_p = SelectObject(hdc, pen as _);
    Ellipse(hdc, r.left, r.top, r.right, r.bottom);
    SelectObject(hdc, old_p);
    SelectObject(hdc, old_b);
    DeleteObject(pen as _);
    DeleteObject(brush as _);
}

unsafe fn frame(hdc: HDC, r: &RECT, color: COLORREF) {
    let pen = CreatePen(PS_SOLID, 1, color);
    let old_pen = SelectObject(hdc, pen as _);
    let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH) as _);
    Rectangle(hdc, r.left, r.top, r.right, r.bottom);
    SelectObject(hdc, old_brush);
    SelectObject(hdc, old_pen);
    DeleteObject(pen as _);
}

unsafe fn text(hdc: HDC, r: &RECT, txt: &str, color: COLORREF, flags: u32) {
    SetTextColor(hdc, color);
    SetBkMode(hdc, TRANSPARENT as i32);
    let mut w = wide(txt);
    let mut rr = *r;
    DrawTextW(hdc, w.as_mut_ptr(), -1, &mut rr, flags);
}

/// Gambar favicon 16x16 (BGRA premultiplied) di rect ikon tab
/// lewat DIB section + AlphaBlend. DIB dibuat per gambar dan
/// langsung dibuang; tidak ada bitmap yang disimpan native.
unsafe fn draw_favicon(hdc: HDC, r: &RECT, pixels: &[u8; 16 * 16 * 4]) {
    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = 16;
    bmi.bmiHeader.biHeight = -16; // top-down
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let dib = CreateDIBSection(
        hdc,
        &bmi,
        DIB_RGB_COLORS,
        &mut bits,
        std::ptr::null_mut(),
        0,
    );
    if dib.is_null() || bits.is_null() {
        if !dib.is_null() {
            DeleteObject(dib as _);
        }
        return;
    }
    std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
    let src = CreateCompatibleDC(hdc);
    let old = SelectObject(src, dib as _);
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    AlphaBlend(
        hdc,
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        src,
        0,
        0,
        16,
        16,
        blend,
    );
    SelectObject(src, old);
    DeleteDC(src);
    DeleteObject(dib as _);
}

fn clock_text(lang_en: bool) -> String {
    unsafe {
        let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut t);
        let days_id = ["Minggu", "Senin", "Selasa", "Rabu", "Kamis", "Jumat", "Sabtu"];
        let days_en = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
        let months_id = ["Januari", "Februari", "Maret", "April", "Mei", "Juni", "Juli", "Agustus", "September", "Oktober", "November", "Desember"];
        let months_en = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
        let (days, months) = if lang_en { (days_en, months_en) } else { (days_id, months_id) };
        // Pemisah garis tegak, bukan titik tengah: glyph
        // titik tengah di font kecil terbaca koma menempel
        // jam ("1,1:09" padahal 11:09).
        format!(
            "{} {} {} | {:02}:{:02}",
            days[(t.wDayOfWeek as usize) % 7],
            t.wDay,
            months[((t.wMonth.max(1) - 1) as usize) % 12],
            t.wHour,
            t.wMinute
        )
    }
}

/// Ikon keamanan bilah alamat digambar GDI dari nol
/// (glyph emoji gembok belum tentu ada di font chrome):
/// gembok tertutup buat HTTPS terenkripsi, segitiga
/// peringatan buat HTTP/sertifikat bermasalah. Warna
/// mengikuti keadaan, bukan hiasan: terenkripsi aksen,
/// HTTP lokal amber, tidak aman/sertifikat merah.
unsafe fn draw_security_icon(hdc: HDC, slot: &RECT, security: &str, scale: f64, p: &Palette) {
    let cx = (slot.left + slot.right) / 2;
    let cy = (slot.top + slot.bottom) / 2;
    let color = match security {
        "encrypted" => p.accent,
        "local" => rgb(217, 119, 6),
        _ => rgb(220, 38, 38),
    };
    if security == "encrypted" {
        // Lengkung gembok: setengah lingkaran atas.
        let pen = CreatePen(PS_SOLID, s(scale, 2).max(1), color);
        let old_pen = SelectObject(hdc, pen as _);
        let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH) as _);
        Arc(
            hdc,
            cx - s(scale, 5),
            cy - s(scale, 9),
            cx + s(scale, 5),
            cy + s(scale, 1),
            cx + s(scale, 5),
            cy - s(scale, 4),
            cx - s(scale, 5),
            cy - s(scale, 4),
        );
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
        DeleteObject(pen as _);
        // Badan gembok + lubang kunci.
        let body = RECT {
            left: cx - s(scale, 7),
            top: cy - s(scale, 4),
            right: cx + s(scale, 7),
            bottom: cy + s(scale, 8),
        };
        round_card(hdc, &body, color, color);
        let hole = RECT {
            left: cx - s(scale, 2),
            top: cy - s(scale, 1),
            right: cx + s(scale, 2),
            bottom: cy + s(scale, 4),
        };
        fill(hdc, &hole, p.field);
    } else {
        // Segitiga peringatan + tanda seru.
        let pen = CreatePen(PS_SOLID, s(scale, 2).max(1), color);
        let old_pen = SelectObject(hdc, pen as _);
        let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH) as _);
        let pts = [
            windows_sys::Win32::Foundation::POINT { x: cx, y: cy - s(scale, 9) },
            windows_sys::Win32::Foundation::POINT { x: cx + s(scale, 9), y: cy + s(scale, 7) },
            windows_sys::Win32::Foundation::POINT { x: cx - s(scale, 9), y: cy + s(scale, 7) },
        ];
        Polygon(hdc, pts.as_ptr(), pts.len() as i32);
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
        DeleteObject(pen as _);
        let mark = RECT {
            left: cx - s(scale, 4),
            top: cy - s(scale, 4),
            right: cx + s(scale, 4),
            bottom: cy + s(scale, 7),
        };
        text(hdc, &mark, "!", color, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
    }
}

unsafe fn paint(hwnd: HWND, sh: &Shared) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut client);
    let (w, h) = (client.right, client.bottom);
    // Double buffer dari cache: bitmap/DC dipakai
    // ulang selama ukuran jendela sama.
    let (cached_dc, cached_bmp, cached_w, cached_h) = sh.paint_cache.get();
    let (mem, bmp) = if cached_dc != 0 && cached_w == w.max(1) && cached_h == h.max(1) {
        (cached_dc as HDC, cached_bmp as HBITMAP)
    } else {
        if cached_dc != 0 {
            DeleteObject(cached_bmp as _);
            DeleteDC(cached_dc as HDC);
        }
        let mem = CreateCompatibleDC(hdc);
        let bmp = CreateCompatibleBitmap(hdc, w.max(1), h.max(1));
        SelectObject(mem, bmp as _);
        sh.paint_cache.set((mem as isize, bmp as isize, w.max(1), h.max(1)));
        (mem, bmp)
    };
    let _ = bmp;
    SelectClipRgn(mem, std::ptr::null_mut());
    let snap = &sh.snap;
    let p = palette_theme(&snap.theme);
    let scale = snap.scale;
    // Paint clip: lukisan dibatasi rcPaint, strip chrome
    // tidak menggambar ulang beranda/panel dan sebaliknya.
    let paint_rect = ps.rcPaint;
    IntersectClipRect(mem, paint_rect.left, paint_rect.top, paint_rect.right, paint_rect.bottom);
    fill(mem, &client, p.bg);
    SelectObject(mem, sh.font as _);

    // tab bar: hanya jendela tab yang muat digambar,
    // sisanya di balik tombol overflow »N (panel cari
    // tab), tombol + selalu di dalam jendela.
    let strip = tab_strip(w, snap.tabs.len(), snap.active, scale, caption_reserve(hwnd, scale));
    for (i, (tab, r)) in snap
        .tabs
        .iter()
        .enumerate()
        .skip(strip.start)
        .zip(strip.rects.iter())
        .map(|((i, tab), r)| (i, (tab, r)))
    {
        let hovered = in_rect(r, sh.hover.0, sh.hover.1);
        // Tab aktif harus terbaca sekilas: isian lebih terang
        // dan garis aksen, tab lain menyatu latar. Sebelumnya
        // semua tab isian sama, bedanya cuma garis atas tipis.
        let (fill_c, line_c) = if i == snap.active {
            (p.field, p.accent)
        } else if hovered {
            (p.bg2, p.line)
        } else {
            (p.bg, p.line)
        };
        round_card(mem, r, fill_c, line_c);
        if i == snap.active {
            let top = RECT { left: r.left + s(scale, 8), right: r.right - s(scale, 8), bottom: r.top + s(scale, 3), ..*r };
            fill(mem, &top, p.accent);
        }
        // Label grup menempel di tab anggota pertama dan
        // seterusnya sebagai awalan nama grup; bukan chip
        // terpisah, jadi lebar tab bar tidak berubah dan
        // lompat tab tetap menghitung tab saja.
        let mut label = match (&tab.group, tab.collapsed_count) {
            (Some(g), Some(n)) => {
                if snap.lang_en {
                    format!("[{g}] {n} tabs collapsed")
                } else {
                    format!("[{g}] {n} tab terlipat")
                }
            }
            (Some(g), None) => format!("[{g}] {}", tab.title),
            _ => tab.title.clone(),
        };
        if tab.collapsed_count.is_none() && tab.pinned {
            // teks, bukan emoji pin: glyph emoji belum tentu ada
            // di font tab, akhiran teks sama seperti Privat/tidur
            label.push_str(" · Pin");
        }
        if tab.collapsed_count.is_none() && tab.muted {
            label.push_str(if snap.lang_en { " · muted" } else { " · bisu" });
        }
        if tab.collapsed_count.is_none() && tab.crashed {
            label.push_str(" · crash");
        } else if tab.collapsed_count.is_none() && tab.loading {
            label.push_str(if snap.lang_en { " · loading" } else { " · memuat" });
        } else if tab.collapsed_count.is_none() && tab.sleeping {
            label.push_str(if snap.lang_en { " · asleep" } else { " · tidur" });
        }
        if tab.collapsed_count.is_none() && tab.kind == "private" {
            label.push_str(if snap.lang_en { " · Private" } else { " · Privat" });
        }
        if let Some(left) = tab.left_secs {
            label.push_str(&format!(" · {}:{:02}", left / 60, left % 60));
        }
        let color = if i == snap.active { p.fg } else { p.muted };
        // Slot favicon 16px di kiri judul, judul geser. Label
        // grup terlipat selalu penanda netral: ikon anggota
        // pertama menyesatkan buat label banyak tab. Tab
        // sempit (< TAB_NARROW_W) favicon saja di tengah:
        // judul tidak muat dan × akan menelan tabnya.
        let narrow = r.right - r.left < s(scale, TAB_NARROW_W);
        let icon = if narrow {
            let half = s(scale, 8).min((r.right - r.left) / 2).max(1);
            let cx = (r.left + r.right) / 2;
            RECT {
                left: cx - half,
                top: (r.top + r.bottom) / 2 - s(scale, 8),
                right: cx + half,
                bottom: (r.top + r.bottom) / 2 + s(scale, 8),
            }
        } else {
            RECT {
                left: r.left + s(scale, 10),
                top: (r.top + r.bottom) / 2 - s(scale, 8),
                right: r.left + s(scale, 26),
                bottom: (r.top + r.bottom) / 2 + s(scale, 8),
            }
        };
        match (&tab.favicon, tab.collapsed_count) {
            (Some(pixels), None) => draw_favicon(mem, &icon, pixels),
            _ => {
                round_card(mem, &icon, p.field, p.line);
                let letter = if tab.collapsed_count.is_some() || tab.favicon_letter == '\0' {
                    "H".to_string()
                } else {
                    tab.favicon_letter.to_string()
                };
                text(mem, &icon, &letter, p.muted, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
            }
        }
        if !narrow {
            // tab ter-pin tidak bisa ditutup: tidak ada tombol ×
            let tr = RECT {
                left: icon.right + s(scale, 6),
                right: r.right
                    - if tab.pinned || tab.collapsed_count.is_some() {
                        s(scale, 10)
                    } else {
                        s(scale, 26)
                    },
                ..*r
            };
            text(mem, &tr, &label, color, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
            if !tab.pinned && tab.collapsed_count.is_none() {
                let xr = RECT { left: r.right - s(scale, 26), ..*r };
                text(mem, &xr, "×", p.muted, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
            }
        }
    }
    if let Some(ov) = strip.overflow {
        if in_rect(&ov, sh.hover.0, sh.hover.1) {
            round_card(mem, &ov, p.field, p.line);
        }
        text(
            mem,
            &ov,
            &format!("»{}", strip.hidden),
            p.fg,
            DT_SINGLELINE | DT_VCENTER | DT_CENTER,
        );
    }
    if !snap.tabs.is_empty() {
        text(mem, &strip.new_tab, "+", p.fg, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
    }

    // Tombol window digambar sendiri sejajar strip tab di
    // ujung kanan; klik/hover/snap layout tetap urusan
    // sistem lewat WM_NCHITTEST HTMIN/MAX/CLOSE.
    if has_caption(hwnd) {
        let glyphs = ["\u{2014}", if IsZoomed(hwnd) != 0 { "\u{2750}" } else { "\u{25a1}" }, "\u{2715}"];
        let hits = [HTMINBUTTON, HTMAXBUTTON, HTCLOSE];
        for (i, r) in caption_btn_rects(w, scale).iter().enumerate() {
            let hovered = sh.hover_nc == hits[i];
            if hovered {
                fill(mem, r, if i == 2 { rgb(232, 17, 35) } else { p.bg2 });
            }
            let color = if hovered && i == 2 {
                rgb(255, 255, 255)
            } else if sh.window_active {
                p.fg
            } else {
                p.muted
            };
            text(mem, r, glyphs[i], color, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
        }
    }

    // toolbar
    let bar = RECT { left: 0, top: s(scale, 40), right: w, bottom: s(scale, CHROME_H) };
    fill(mem, &bar, p.bg2);
    let rects = toolbar_layout(w, scale).rects;
    // Ikon toolbar pakai font 18px: glyph 14px terbaca
    // mungil di area klik 38px dan kalah dari chip RAM.
    // Tombol terlipat (None) tidak digambar; aksinya ada
    // di menu tiga titik yang selalu tampil.
    SelectObject(mem, sh.font_reader as _);
    let glyphs = ["←", "→", if snap.loading { "✕" } else { "↻" }, "⌂"];
    for (i, g) in glyphs.iter().enumerate() {
        if let Some(r) = &rects[i] {
            if in_rect(r, sh.hover.0, sh.hover.1) {
                round_card(mem, r, p.field, p.line);
            }
            text(mem, r, g, p.fg, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
        }
    }
    SelectObject(mem, sh.font as _);
    let er = base_edit_rect(w, scale);
    let pill = RECT { left: er.left - s(scale, 6), top: s(scale, 46), right: er.right + s(scale, 2), bottom: s(scale, 82) };
    round_card(mem, &pill, p.field, p.line);
    // Ikon keamanan di kiri bilah alamat; kliknya membuka
    // Info situs yang sama dengan menu tiga titik.
    let icon_w = security_icon_width(scale, &snap.security);
    if icon_w > 0 {
        let slot = security_icon_rect(w, scale, &snap.security);
        if in_rect(&slot, sh.hover.0, sh.hover.1) {
            round_card(mem, &slot, p.bg2, p.line);
        }
        draw_security_icon(mem, &slot, &snap.security, scale, &p);
    }
    // Penanda nama pengguna mirip domain: chip amber
    // tetap di kiri bilah alamat selama tab aktif,
    // kolom EDIT digeser kanan selebar chip ini
    // (edit_rect), jadi penanda tidak tertutup teks
    // alamat dan tidak hilang sesaat seperti toast.
    let chip_w = address_warning_width(w, scale, &snap.address_warning);
    if chip_w > 0 {
        let chip_left = er.left + if icon_w > 0 { icon_w + s(scale, 2) } else { 0 };
        let chip = RECT {
            left: chip_left,
            top: s(scale, 50),
            right: chip_left + chip_w,
            bottom: s(scale, 78),
        };
        round_card(mem, &chip, rgb(146, 64, 14), rgb(217, 119, 6));
        let chip_text = RECT {
            left: chip.left + s(scale, 8),
            right: chip.right - s(scale, 6),
            ..chip
        };
        text(
            mem,
            &chip_text,
            &snap.address_warning,
            rgb(255, 244, 214),
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
        );
    }
    if let Some(r) = &rects[4] {
        SelectObject(mem, sh.font_reader as _);
        text(
            mem,
            r,
            if snap.bookmarked { "★" } else { "☆" },
            if snap.bookmarked { p.accent } else { p.fg },
            DT_SINGLELINE | DT_VCENTER | DT_CENTER,
        );
    }
    if let Some(r) = &rects[5] {
        SelectObject(mem, sh.font as _);
        round_card(mem, r, p.bg2, p.line);
        // Meter RAM informasi latar, bukan aksi: teks redup
        // supaya tidak jadi elemen paling mencolok di toolbar.
        // Meter ini yang pertama hilang saat jendela sempit;
        // klik tidurkan tab lain tetap ada di menu.
        text(
            mem,
            r,
            &format!("RAM {} MB", snap.ram_mb),
            p.muted,
            DT_SINGLELINE | DT_VCENTER | DT_CENTER,
        );
    }
    SelectObject(mem, sh.font_reader as _);
    if let Some(r) = &rects[6] {
        let dl = if snap.downloads_active > 0 {
            format!("↓ {}", snap.downloads_active)
        } else {
            "↓".to_string()
        };
        text(mem, r, &dl, p.fg, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
    }
    if let Some(r) = &rects[7] {
        text(mem, r, "⋮", p.fg, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
    }
    SelectObject(mem, sh.font as _);

    if paint_rect.bottom > s(scale, CHROME_H) {
        if snap.panel != Panel::None {
            paint_panel(mem, w, h, sh, &p);
        } else if snap.home_active {
            paint_home(mem, w, h, sh, &p);
        } else {
            // Beranda tidak tampil: bitmap wallpaper dan
            // ikon pintasan tidak menahan RAM selama
            // browsing; kembali ke beranda decode ulang
            // sekali.
            evict_wallpaper_cache(sh);
            evict_shortcut_icon_cache(sh);
        }
    }

    if snap.loading {
        // Indikator muat: garis aksen di bawah toolbar,
        // segmen bergerak dari waktu sistem (tick sync
        // 1 detik + repaint hover menggerakkannya).
        let mut lt: windows_sys::Win32::Foundation::SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut lt);
        let phase = ((lt.wSecond as i32 * 1000 + lt.wMilliseconds as i32) % 1200) as f64 / 1200.0;
        let seg = (w as f64 * 0.28) as i32;
        let x = ((w + seg) as f64 * phase) as i32 - seg;
        let bar = RECT { left: x.max(0), top: s(scale, CHROME_H) - s(scale, 3), right: (x + seg).min(w), bottom: s(scale, CHROME_H) };
        if bar.right > bar.left { fill(mem, &bar, p.accent); }
    }
    if snap.crashed_active && snap.panel == Panel::None && !snap.home_active {
        // Layar crash native: tab tanpa webview karena
        // pemulihan otomatis berhenti tidak lagi kosong
        // berlabel tidur.
        let top = s(scale, CHROME_H);
        fill(mem, &RECT { left: 0, top, right: w, bottom: h }, p.bg);
        SelectObject(mem, sh.font_reader_title as _);
        let title = if snap.lang_en { "This tab crashed" } else { "Tab ini crash" };
        text(mem, &RECT { left: s(scale, 40), top: top + s(scale, 70), right: w - s(scale, 40), bottom: top + s(scale, 120) }, title, p.fg, DT_SINGLELINE | DT_CENTER);
        SelectObject(mem, sh.font_reader as _);
        let body = if snap.lang_en { "Automatic recovery stopped. Press Ctrl+R to reload this tab." } else { "Pemulihan otomatis berhenti. Tekan Ctrl+R buat memuat ulang tab ini." };
        text(mem, &RECT { left: s(scale, 40), top: top + s(scale, 130), right: w - s(scale, 40), bottom: top + s(scale, 190) }, body, p.muted, DT_WORDBREAK | DT_CENTER);
        SelectObject(mem, sh.font as _);
    }

    // Toast di strip tab bar chrome native: di bawah chrome
    // ada WebView2 anak yang menutupi lukisan jendela induk,
    // jadi umpan balik harus tinggal di strip chrome ini.
    if let Some(toast) = &sh.toast {
        let tr = toast_rect(w, scale, toast);
        round_card(mem, &tr, p.field, p.accent);
        let inner = RECT { left: tr.left + s(scale, 10), right: tr.right - s(scale, 10), ..tr };
        text(mem, &inner, toast, p.fg, DT_WORDBREAK | DT_VCENTER | DT_CENTER);
    }

    BitBlt(
        hdc, paint_rect.left, paint_rect.top,
        paint_rect.right - paint_rect.left,
        paint_rect.bottom - paint_rect.top,
        mem, paint_rect.left, paint_rect.top, SRCCOPY,
    );
    EndPaint(hwnd, &ps);
}

/// GDI+ dimulai sekali per proses.
unsafe fn ensure_gdiplus() {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    static GDIPLUS: std::sync::Once = std::sync::Once::new();
    GDIPLUS.call_once(|| {
        let input = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
        let mut token = 0usize;
        let _ = GdiplusStartup(&mut token, &input, std::ptr::null_mut());
    });
}

/// Buang bitmap hasil decode_image_owned.
pub unsafe fn dispose_image(ptr: isize) {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    if ptr != 0 {
        let _ = GdipDisposeImage(ptr as *mut GpImage);
    }
}

/// Decode gambar dari byte memori jadi bitmap yang
/// pikselnya milik sendiri: bitmap GDI+ dari stream
/// menahan stream-nya dan decode-nya malas, jadi
/// menyimpan bitmap itu sesudah stream mati adalah
/// use-after-free. Di sini gambar digambar ulang penuh
/// (decode dipaksa, berkas terpotong gagal di sini)
/// ke bitmap baru berukuran cache
/// (logic::wallpaper_cache_dims), lalu bitmap sumber
/// dan stream dibuang sebelum kembali. Hasil
/// (bitmap sebagai isize, lebar asli, tinggi asli);
/// bitmap 0 berarti gagal/ditolak (dimensi di luar
/// batas 8192 per sisi / 24 megapiksel ikut ditolak
/// sebelum decode penuh). Pemanggil membuang bitmap
/// dengan dispose_image.
pub unsafe fn decode_image_owned(bytes: &[u8]) -> (isize, u32, u32) {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    if bytes.is_empty() {
        return (0, 0, 0);
    }
    ensure_gdiplus();
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows_core::Interface;
    let hglobal: HGLOBAL = match GlobalAlloc(GMEM_MOVEABLE, bytes.len()) {
        std::result::Result::Ok(h) => h,
        std::result::Result::Err(_) => return (0, 0, 0),
    };
    let dst = GlobalLock(hglobal);
    if dst.is_null() {
        let _ = windows::Win32::Foundation::GlobalFree(Some(hglobal));
        return (0, 0, 0);
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst as *mut u8, bytes.len());
    let _ = GlobalUnlock(hglobal);
    let stream = match CreateStreamOnHGlobal(hglobal, true) {
        std::result::Result::Ok(stream) => stream,
        std::result::Result::Err(_) => {
            let _ = windows::Win32::Foundation::GlobalFree(Some(hglobal));
            return (0, 0, 0);
        }
    };
    let mut src: *mut GpBitmap = std::ptr::null_mut();
    if GdipCreateBitmapFromStream(stream.as_raw(), &mut src) != Ok || src.is_null() {
        return (0, 0, 0);
    }
    let (mut iw, mut ih) = (0u32, 0u32);
    let dims_ok = GdipGetImageWidth(src as *mut GpImage, &mut iw) == Ok
        && GdipGetImageHeight(src as *mut GpImage, &mut ih) == Ok
        && iw > 0 && ih > 0 && iw <= 8192 && ih <= 8192
        && (iw as u64) * (ih as u64) <= 24_000_000;
    if !dims_ok {
        let _ = GdipDisposeImage(src as *mut GpImage);
        return (0, iw, ih);
    }
    let (cw, ch) = hampa::logic::wallpaper_cache_dims(iw, ih);
    // PixelFormat32bppARGB; windows-sys tidak mengekspor
    // konstantanya.
    const PIXEL_FORMAT_32BPP_ARGB: i32 = 2498570;
    let mut owned: *mut GpBitmap = std::ptr::null_mut();
    let mut graphics: *mut GpGraphics = std::ptr::null_mut();
    let drawn = GdipCreateBitmapFromScan0(
        cw as i32, ch as i32, 0, PIXEL_FORMAT_32BPP_ARGB,
        std::ptr::null(), &mut owned,
    ) == Ok
        && !owned.is_null()
        && GdipGetImageGraphicsContext(owned as *mut GpImage, &mut graphics) == Ok
        && !graphics.is_null()
        && {
            let _ = GdipSetInterpolationMode(
                graphics, InterpolationModeHighQualityBicubic,
            );
            GdipDrawImageRectRect(
                graphics, src as *mut GpImage,
                0.0, 0.0, cw as f32, ch as f32,
                0.0, 0.0, iw as f32, ih as f32,
                UnitPixel, std::ptr::null(), 0, std::ptr::null_mut(),
            ) == Ok
        };
    if !graphics.is_null() {
        let _ = GdipDeleteGraphics(graphics);
    }
    // Sumber dan stream mati di sini; yang disimpan
    // hanya bitmap milik sendiri di atas.
    let _ = GdipDisposeImage(src as *mut GpImage);
    drop(stream);
    if drawn {
        (owned as isize, iw, ih)
    } else {
        if !owned.is_null() {
            let _ = GdipDisposeImage(owned as *mut GpImage);
        }
        (0, iw, ih)
    }
}

/// Buang cache ikon pintasan terdecode bila ada.
unsafe fn evict_shortcut_icon_cache(sh: &Shared) {
    if let Some(old) = sh.shortcut_icon_cache.borrow_mut().take() {
        for ptr in old {
            dispose_image(ptr);
        }
    }
}

/// Buang cache wallpaper terdecode bila ada.
unsafe fn evict_wallpaper_cache(sh: &Shared) {
    if let Some((_, _, _, old)) = sh.wallpaper_cache.borrow_mut().take() {
        dispose_image(old);
    }
}

/// Wallpaper beranda pilihan user: didecode sekali
/// lewat GDI+ bawaan Windows lalu di-cache di Shared,
/// digambar cover + lapisan warna tema supaya teks
/// tetap terbaca. Berkas hilang/rusak/terlalu besar:
/// false, pemanggil jatuh ke langit prosedural.
/// Nol crate gambar, nol proses baru.
unsafe fn paint_wallpaper(hdc: HDC, w: i32, top: i32, h: i32, sh: &Shared, p: &Palette) -> bool {
    use std::io::Read;
    use windows_sys::Win32::Graphics::GdiPlus::*;
    let path = sh.snap.wallpaper.clone();
    let meta = if path.is_empty() {
        None
    } else {
        std::fs::metadata(&path).ok()
    };
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    // Kunci cache ikut mtime: berkas diganti dengan
    // ukuran sama persis tetap terdecode ulang.
    let mtime: i128 = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i128)
        .unwrap_or(0);
    if path.is_empty() || size == 0 || size > 12 * 1024 * 1024 {
        // Buang cache juga di jalur ini: bitmap lama
        // tidak boleh menahan apa pun sesudah wallpaper
        // dikosongkan atau berkasnya hilang.
        evict_wallpaper_cache(sh);
        return false;
    }
    let mut cache = sh.wallpaper_cache.borrow_mut();
    let stale = !matches!(
        &*cache,
        Some((cp, cs, cm, _)) if *cp == path && *cs == size && *cm == mtime
    );
    if stale {
        if let Some((_, _, _, old)) = cache.take() {
            dispose_image(old);
        }
        // Baca dibatasi ukuran maksimum + 1 (berkas bisa
        // tumbuh sesudah metadata), format dicek magic
        // bytes, decode jadi bitmap milik sendiri yang
        // sudah downscale: stream tidak pernah ditahan.
        let bytes = std::fs::File::open(&path)
            .and_then(|f| {
                let mut buf = Vec::with_capacity(size as usize);
                f.take(12 * 1024 * 1024 + 1).read_to_end(&mut buf)?;
                std::result::Result::Ok(buf)
            })
            .unwrap_or_default();
        let ptr = if bytes.len() > 12 * 1024 * 1024
            || hampa::logic::wallpaper_format_from_magic(&bytes).is_none()
        {
            0
        } else {
            decode_image_owned(&bytes).0
        };
        *cache = Some((path, size, mtime, ptr));
    }
    let bitmap = match &*cache {
        Some((_, _, _, ptr)) if *ptr != 0 => *ptr as *mut GpBitmap,
        _ => return false,
    };
    let (mut iw, mut ih) = (0u32, 0u32);
    if GdipGetImageWidth(bitmap as *mut GpImage, &mut iw) != Ok
        || GdipGetImageHeight(bitmap as *mut GpImage, &mut ih) != Ok
        || iw == 0 || ih == 0
    {
        return false;
    }
    let mut graphics: *mut GpGraphics = std::ptr::null_mut();
    if GdipCreateFromHDC(hdc, &mut graphics) != Ok || graphics.is_null() {
        return false;
    }
    // Cover: potong tengah gambar ke rasio area beranda.
    let (dw, dh) = (w.max(1) as f64, (h - top).max(1) as f64);
    let scale = (dw / iw as f64).max(dh / ih as f64);
    let (sw, shh) = (dw / scale, dh / scale);
    let (sx, sy) = ((iw as f64 - sw) / 2.0, (ih as f64 - shh) / 2.0);
    let drawn = GdipDrawImageRectRect(
        graphics, bitmap as *mut GpImage,
        0.0, top as f32, dw as f32, dh as f32,
        sx as f32, sy as f32, sw as f32, shh as f32,
        UnitPixel, std::ptr::null(), 0, std::ptr::null_mut(),
    ) == Ok;
    if drawn {
        // Lapisan warna latar tema 80%: wallpaper tetap
        // terasa, teks logo/status tetap kontras.
        // COLORREF = 0x00BBGGRR; susun ARGB eksplisit.
        let (r, g, b) = (p.bg & 0xff, (p.bg >> 8) & 0xff, (p.bg >> 16) & 0xff);
        let argb = (205u32 << 24) | (r << 16) | (g << 8) | b;
        let mut brush: *mut GpSolidFill = std::ptr::null_mut();
        if GdipCreateSolidFill(argb, &mut brush) == Ok && !brush.is_null() {
            let _ = GdipFillRectangleI(graphics, brush as *mut GpBrush, 0, top, w, h - top);
            let _ = GdipDeleteBrush(brush as *mut GpBrush);
        }
    }
    let _ = GdipDeleteGraphics(graphics);
    drawn
}

/// Bitmap ikon pintasan ke-i dari cache; decode sekali
/// dari byte bundel pada paint beranda pertama.
unsafe fn shortcut_icon(sh: &Shared, i: usize) -> isize {
    let mut cache = sh.shortcut_icon_cache.borrow_mut();
    if cache.is_none() {
        *cache = Some(
            SHORTCUTS
                .iter()
                .map(|(_, _, _, png)| decode_image_owned(png).0)
                .collect(),
        );
    }
    cache.as_ref().and_then(|v| v.get(i).copied()).unwrap_or(0)
}

/// Gambar ikon pintasan di tengah lingkaran. false bila
/// bitmap tidak ada/gagal, pemanggil menggambar huruf.
unsafe fn draw_shortcut_icon(hdc: HDC, circ: &RECT, ptr: isize) -> bool {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    if ptr == 0 {
        return false;
    }
    let bitmap = ptr as *mut GpBitmap;
    let (mut iw, mut ih) = (0u32, 0u32);
    if GdipGetImageWidth(bitmap as *mut GpImage, &mut iw) != Ok
        || GdipGetImageHeight(bitmap as *mut GpImage, &mut ih) != Ok
        || iw == 0 || ih == 0
    {
        return false;
    }
    let mut graphics: *mut GpGraphics = std::ptr::null_mut();
    if GdipCreateFromHDC(hdc, &mut graphics) != Ok || graphics.is_null() {
        return false;
    }
    let _ = GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
    // Ikon ~60% diameter lingkaran, rasio asli dipertahankan.
    let d = (circ.right - circ.left) as f32;
    let side = d * 0.60;
    let (dw, dh) = if iw >= ih {
        (side, side * ih as f32 / iw as f32)
    } else {
        (side * iw as f32 / ih as f32, side)
    };
    let cx = (circ.left + circ.right) as f32 / 2.0;
    let cy = (circ.top + circ.bottom) as f32 / 2.0;
    let drawn = GdipDrawImageRectRect(
        graphics, bitmap as *mut GpImage,
        cx - dw / 2.0, cy - dh / 2.0, dw, dh,
        0.0, 0.0, iw as f32, ih as f32,
        UnitPixel, std::ptr::null(), 0, std::ptr::null_mut(),
    ) == Ok;
    let _ = GdipDeleteGraphics(graphics);
    drawn
}

/// Galaksi prosedural tema Void: cakram pipih miring
/// bercahaya di void hitam, digambar elips GDI+ berlapis
/// alfa (inti putih terang, lengan biru pudar, jalur debu
/// gelap di bawah inti). Seirama referensi user, digambar
/// ulang kode, nol aset gambar, nol matahari.
unsafe fn paint_void_galaxy(hdc: HDC, w: i32, top: i32, hh: i32) {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    // Pastikan GDI+ hidup walau wallpaper tidak pernah dipakai.
    ensure_gdiplus();
    let mut graphics: *mut GpGraphics = std::ptr::null_mut();
    if GdipCreateFromHDC(hdc, &mut graphics) != Ok || graphics.is_null() {
        return;
    }
    let _ = GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
    let cx = w as f32 / 2.0;
    let cy = top as f32 + hh as f32 * 0.54;
    let _ = GdipTranslateWorldTransform(graphics, cx, cy, MatrixOrderPrepend);
    let _ = GdipRotateWorldTransform(graphics, -8.0, MatrixOrderPrepend);
    let gw = w as f32 * 0.80;
    let gh = (hh as f32 * 0.22).max(40.0);
    // Satu brush dipakai ulang semua lapisan: alokasi
    // per lapisan menaikkan heap privat beranda.
    let mut brush: *mut GpSolidFill = std::ptr::null_mut();
    if GdipCreateSolidFill(0, &mut brush) != Ok || brush.is_null() {
        let _ = GdipDeleteGraphics(graphics);
        return;
    }
    let fill_ellipse = |x: f32, y: f32, ew: f32, eh: f32, argb: u32| {
        let _ = GdipSetSolidFillColor(brush, argb);
        let _ = GdipFillEllipse(graphics, brush as *mut GpBrush, x, y, ew, eh);
    };
    // Pijar luar ke inti: lapisan menyusut, alfa naik,
    // warna biru pudar ke putih.
    for i in 0..56 {
        let t = i as f32 / 55.0;
        let ew = gw * (1.0 - t * 0.86);
        let eh = gh * (1.0 - t * 0.80);
        let alpha = (3.0 + t * t * 46.0) as u32;
        let (r, g, b) = (
            (120.0 + t * 135.0) as u32,
            (140.0 + t * 115.0) as u32,
            255u32,
        );
        fill_ellipse(-ew / 2.0, -eh / 2.0, ew, eh, (alpha << 24) | (r << 16) | (g << 8) | b);
    }
    // Inti terang padat.
    fill_ellipse(-gw * 0.11, -gh * 0.16, gw * 0.22, gh * 0.32, (190u32 << 24) | 0xF4F7FF);
    fill_ellipse(-gw * 0.055, -gh * 0.09, gw * 0.11, gh * 0.18, (235u32 << 24) | 0xFFFFFF);
    // Jalur debu gelap memotong bawah inti, ciri galaksi
    // pipih dilihat dari samping.
    for i in 0..10 {
        let t = i as f32 / 9.0;
        let ew = gw * (0.92 - t * 0.30);
        let eh = gh * (0.16 - t * 0.08);
        let alpha = (28.0 + t * 70.0) as u32;
        fill_ellipse(-ew / 2.0, gh * 0.06, ew, eh, (alpha << 24) | 0x05070F);
    }
    let _ = GdipDeleteBrush(brush as *mut GpBrush);
    let _ = GdipDeleteGraphics(graphics);
}

/// Beranda hidup Hampa: langit tema yang bereaksi jam
/// lokal dan RAM terukur (logic::home_scene). Bintang
/// memudar saat RAM penuh, pijar horizon naik, cincin
/// segmen di bulan sabit logo menunjukkan porsi RAM,
/// benda langit berjalan mengikuti jam. Wallpaper
/// pilihan user menggantikan langit bila ada. Semua
/// GDI/GDI+ kode, nol aset gambar bawaan. Search pill
/// kliknya memfokuskan kolom alamat asli; shortcut
/// klik navigasi.
unsafe fn paint_home(hdc: HDC, w: i32, h: i32, sh: &Shared, p: &Palette) {
    use hampa::logic::{home_scene, mix_rgb, theme_palette};
    let snap = &sh.snap;
    let scale = snap.scale;
    let top = s(scale, CHROME_H);
    let hh = (h - top).max(1);
    let tp = theme_palette(&snap.theme);
    let mut lt: windows_sys::Win32::Foundation::SYSTEMTIME = std::mem::zeroed();
    GetLocalTime(&mut lt);
    let scene = home_scene(lt.wHour, lt.wMinute, snap.ram_mb, snap.ram_limit_mb);
    // Void: hitam pekat kosong, langit tidak berubah jam,
    // tidak ada matahari, tidak ada horizon.
    let void = snap.theme == "void";
    let has_wallpaper = paint_wallpaper(hdc, w, top, h, sh, p);
    if !has_wallpaper {
        // Langit: gradasi tema ditint fase jam. Tint
        // dibatasi supaya identitas tema dan kontras
        // teks tidak pernah kalah oleh jam.
        let phase_tint: hampa::logic::Rgb = match scene.phase {
            "fajar" => (255, 190, 130),
            "senja" => (255, 140, 90),
            "siang" => (170, 215, 255),
            _ => tp.sky_top,
        };
        let tint = if void { 0 } else if snap.dark { 220 } else { 140 };
        let sky_top = mix_rgb(tp.sky_top, phase_tint, if scene.phase == "malam" || void { 0 } else { tint });
        let sky_bottom = mix_rgb(tp.sky_bottom, phase_tint, if scene.phase == "malam" || void { 0 } else { tint + 120 });
        let bands: i32 = 28;
        for i in 0..bands {
            let t = (i * 1000 / (bands - 1)) as u16;
            let c = mix_rgb(sky_top, sky_bottom, t);
            let r = RECT {
                left: 0,
                top: top + hh * i / bands,
                right: w,
                bottom: top + hh * (i + 1) / bands + 1,
            };
            fill(hdc, &r, rgb(c.0, c.1, c.2));
        }
        // Bintang deterministik: jumlah + terang mengikuti
        // star_permille (fase jam dan RAM). Tema terang
        // tetap dapat bintang redup di fajar/senja.
        let star_total = if void { 46 } else { 170u32 * scene.star_permille as u32 / 1000 };
        let milky_total = if void { 0 } else { 340u32 * scene.star_permille as u32 / 1000 };
        let star_target = if snap.dark { tp.fg } else { (255, 255, 255) };
        let star_color = mix_rgb(sky_bottom, star_target, 350 + scene.star_permille * 3 / 5);
        let milky_color = mix_rgb(sky_bottom, tp.accent, 200 + scene.star_permille / 3);
        let mut seed: u32 = 987654321;
        let mut rnd = move || {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            (seed >> 8) as i32
        };
        for i in 0..170u32 {
            let x = rnd().rem_euclid(w.max(1));
            let y = top + rnd().rem_euclid(hh);
            let sz = if rnd() % 9 == 0 { 3 } else { 2 };
            if i < star_total {
                let r = RECT { left: x, top: y, right: x + sz, bottom: y + sz };
                fill(hdc, &r, rgb(star_color.0, star_color.1, star_color.2));
            }
        }
        for i in 0..340u32 {
            let t = (rnd().rem_euclid(1000)) as f64 / 1000.0;
            let spread = (rnd().rem_euclid(181) - 90) as f64 * scale;
            let x = (w as f64 * (0.52 + 0.46 * t) + spread) as i32;
            let y = top + (hh as f64 * 0.62 * t + spread * 0.4) as i32;
            let sz = if rnd() % 11 == 0 { 2 } else { 1 };
            if i < milky_total && x >= 0 && x < w && y >= top && y < h {
                let r = RECT { left: x, top: y, right: x + sz, bottom: y + sz };
                fill(hdc, &r, rgb(milky_color.0, milky_color.1, milky_color.2));
            }
        }
        // Matahari mengikuti jam di fajar/siang/senja.
        // Malam tidak ada bulan penuh kedua: sabit logo
        // adalah bulannya, langit malam cukup bintang.
        if void {
            paint_void_galaxy(hdc, w, top, hh);
        }
        if !void && scene.phase != "malam" {
            let cx = w * scene.celestial_x_permille as i32 / 1000;
            let cy = top + hh * scene.celestial_y_permille as i32 / 1000;
            let cr = s(scale, 26);
            let body = RECT { left: cx - cr, top: cy - cr, right: cx + cr, bottom: cy + cr };
            for (grow, mix) in [(22, 180u16), (12, 320)] {
                let halo = RECT {
                    left: body.left - s(scale, grow), top: body.top - s(scale, grow),
                    right: body.right + s(scale, grow), bottom: body.bottom + s(scale, grow),
                };
                let hc = mix_rgb(sky_bottom, tp.accent, mix);
                ellipse_fill(hdc, &halo, rgb(hc.0, hc.1, hc.2), rgb(hc.0, hc.1, hc.2), 1);
            }
            ellipse_fill(hdc, &body, rgb(255, 214, 120), rgb(255, 190, 90), 1);
        }
        if !void {
        // Pijar horizon: pita aksen di atas horizon yang
        // tingginya naik mengikuti porsi RAM.
        let glow_h = s(scale, 6) + (hh / 6) * scene.horizon_glow_permille as i32 / 1000;
        let glow_bands: i32 = 8;
        for i in 0..glow_bands {
            // Pijar paling kuat di pita terbawah dekat
            // horizon, memudar ke atas.
            let t = ((glow_bands - 1 - i) * 1000 / glow_bands) as u16;
            let c = mix_rgb(tp.accent, sky_bottom, 250 + t * 3 / 4);
            let r = RECT {
                left: 0,
                top: h - s(scale, 64) - glow_h + glow_h * i / glow_bands,
                right: w,
                bottom: h - s(scale, 64) - glow_h + glow_h * (i + 1) / glow_bands + 1,
            };
            if r.bottom > top {
                fill(hdc, &r, rgb(c.0, c.1, c.2));
            }
        }
        // Horizon bumi: elips raksasa bawah + tepi aksen.
        let horizon = RECT {
            left: -w / 4,
            top: h - s(scale, 64),
            right: w + w / 4,
            bottom: h + s(scale, 300),
        };
        ellipse_fill(hdc, &horizon, rgb(tp.horizon.0, tp.horizon.1, tp.horizon.2), p.accent, s(scale, 2));
        }
    }

    // Bulan sabit kecil di atas logo + cincin RAM,
    // kecuali Void: tema itu hanya galaksi + bintang
    // minim, tanpa bulan/sabit dan tanpa cincin
    // (keputusan user). Angka RAM tetap di status
    // bawah dan meter toolbar.
    let cx = w / 2;
    let logo_top = (top + hh * 30 / 100).min(search_rect(w, h, scale).top - s(scale, 124)).max(top + s(scale, 76));
    if !void {
        let cres = RECT {
            left: cx - s(scale, 13),
            top: logo_top - s(scale, 52),
            right: cx + s(scale, 13),
            bottom: logo_top - s(scale, 26),
        };
        if !has_wallpaper {
            ellipse_fill(hdc, &cres, p.fg, p.fg, 1);
        }
        let bite = RECT {
            left: cres.left + s(scale, 9),
            top: cres.top - s(scale, 3),
            right: cres.right + s(scale, 9),
            bottom: cres.bottom - s(scale, 3),
        };
        if has_wallpaper {
            // Di atas foto tidak ada warna langit buat
            // gigitan: sabit digambar ulang sebagai busur
            // tebal warna teks, tanpa cakram asing.
            let pen = CreatePen(PS_SOLID, s(scale, 5).max(2), p.fg);
            let old_p = SelectObject(hdc, pen as _);
            let old_b = SelectObject(hdc, GetStockObject(NULL_BRUSH) as _);
            Arc(hdc, cres.left, cres.top, cres.right, cres.bottom,
                cres.right, cres.top, cres.right, cres.bottom);
            SelectObject(hdc, old_b);
            SelectObject(hdc, old_p);
            DeleteObject(pen as _);
        } else {
            // Warna gigitan = langit setempat termasuk tint
            // fase, dihitung dari posisi sabit di gradasi.
            let frac = ((cres.top - top).max(0) as u32 * 1000 / hh.max(1) as u32).min(1000) as u16;
            let phase_tint: hampa::logic::Rgb = match scene.phase {
                "fajar" => (255, 190, 130),
                "senja" => (255, 140, 90),
                "siang" => (170, 215, 255),
                _ => tp.sky_top,
            };
            let tint = if void || scene.phase == "malam" { 0 } else if snap.dark { 220 } else { 140 };
            let sky_top = mix_rgb(tp.sky_top, phase_tint, tint);
            let sky_bottom = mix_rgb(tp.sky_bottom, phase_tint, if scene.phase == "malam" || void { 0 } else { tint + 120 });
            let bite_rgb = mix_rgb(sky_top, sky_bottom, frac);
            let bite_c = rgb(bite_rgb.0, bite_rgb.1, bite_rgb.2);
            ellipse_fill(hdc, &bite, bite_c, bite_c, 1);
        }
        let ring_cx = (cres.left + cres.right) / 2;
        let ring_cy = (cres.top + cres.bottom) / 2;
        let ring_r = s(scale, 24) as f64;
        for i in 0..24u8 {
            let ang = (i as f64 / 24.0) * std::f64::consts::TAU - std::f64::consts::FRAC_PI_2;
            let x = ring_cx + (ring_r * ang.cos()).round() as i32;
            let y = ring_cy + (ring_r * ang.sin()).round() as i32;
            let lit = i < scene.ring_segments;
            let d = if lit { s(scale, 4) } else { s(scale, 3) };
            let dot = RECT { left: x - d / 2, top: y - d / 2, right: x - d / 2 + d, bottom: y - d / 2 + d };
            ellipse_fill(hdc, &dot, if lit { p.accent } else { p.line }, if lit { p.accent } else { p.line }, 1);
        }
    }

    // Logo tengah, tanpa tagline (keputusan user).
    SelectObject(hdc, sh.font_logo as _);
    let logo_r = RECT { left: 0, top: logo_top, right: w, bottom: logo_top + s(scale, 72) };
    text(hdc, &logo_r, "Hampa", p.fg, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
    SelectObject(hdc, sh.font as _);

    // Search pill: kaca pembesar prosedural + placeholder.
    let sr = search_rect(w, h, scale);
    let hover_search = sh.home_search || in_rect(&sr, sh.hover.0, sh.hover.1);
    let brush = CreateSolidBrush(p.field);
    let pen = CreatePen(PS_SOLID, 1, if hover_search { p.accent } else { p.line });
    let old_b = SelectObject(hdc, brush as _);
    let old_p = SelectObject(hdc, pen as _);
    RoundRect(hdc, sr.left, sr.top, sr.right, sr.bottom, s(scale, 48), s(scale, 48));
    SelectObject(hdc, old_p);
    SelectObject(hdc, old_b);
    DeleteObject(pen as _);
    DeleteObject(brush as _);
    let mag_cx = sr.left + s(scale, 28);
    let mag_cy = (sr.top + sr.bottom) / 2;
    let mag = RECT {
        left: mag_cx - s(scale, 7),
        top: mag_cy - s(scale, 7),
        right: mag_cx + s(scale, 7),
        bottom: mag_cy + s(scale, 7),
    };
    let pen = CreatePen(PS_SOLID, s(scale, 2).max(1), p.muted);
    let old_p = SelectObject(hdc, pen as _);
    let old_b = SelectObject(hdc, GetStockObject(NULL_BRUSH) as _);
    Ellipse(hdc, mag.left, mag.top, mag.right, mag.bottom);
    MoveToEx(hdc, mag_cx + s(scale, 5), mag_cy + s(scale, 5), std::ptr::null_mut());
    LineTo(hdc, mag_cx + s(scale, 11), mag_cy + s(scale, 11));
    SelectObject(hdc, old_b);
    SelectObject(hdc, old_p);
    DeleteObject(pen as _);
    // Selama form pill aktif EDIT asli yang tampil di
    // sini (cue banner-nya placeholder yang sama);
    // placeholder lukisan hanya saat form belum dibuka.
    if !sh.home_search {
        let ph = if snap.lang_en { "Search the web" } else { "Cari di web" };
        let ph_r = RECT { left: sr.left + s(scale, 48), top: sr.top, right: sr.right - s(scale, 16), bottom: sr.bottom };
        text(hdc, &ph_r, ph, p.muted, DT_SINGLELINE | DT_VCENTER);
    }

    // Shortcut bulat sebaris + label.
    let rects = shortcut_rects(w, h, scale);
    for (i, ((name, _, icon, _), r)) in SHORTCUTS.iter().zip(rects.iter()).enumerate() {
        let hovered = in_rect(r, sh.hover.0, sh.hover.1);
        let d = s(scale, 56).min((r.right - r.left - s(scale, 12)).max(s(scale, 36)));
        let circ = RECT {
            left: (r.left + r.right) / 2 - d / 2,
            top: r.top,
            right: (r.left + r.right) / 2 + d / 2,
            bottom: r.top + d,
        };
        // Lingkaran putih selalu: ikon asli (GitHub hitam,
        // Wikipedia hitam) tetap kontras di tema gelap.
        ellipse_fill(
            hdc,
            &circ,
            rgb(255, 255, 255),
            if hovered { p.accent } else { p.line },
            if hovered { 2 } else { 1 },
        );
        if !draw_shortcut_icon(hdc, &circ, shortcut_icon(sh, i)) {
            SelectObject(hdc, sh.font_reader as _);
            text(hdc, &circ, icon, p.accent, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
            SelectObject(hdc, sh.font as _);
        }
        let nr = RECT { left: r.left, top: circ.bottom + s(scale, 6), right: r.right, bottom: r.bottom };
        text(hdc, &nr, name, p.fg, DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_END_ELLIPSIS);
    }

    // Status kecil satu baris di horizon: jam + RAM + tab.
    let status = format!(
        "{}  |  RAM {}/{} MB  |  {} {}  |  {} {}",
        clock_text(snap.lang_en),
        snap.ram_mb,
        snap.ram_limit_mb,
        snap.tabs.len(),
        if snap.lang_en { "tabs" } else { "tab" },
        snap.sleeping_tabs,
        if snap.lang_en { "asleep" } else { "tidur" },
    );
    let st_r = RECT { left: 0, top: h - s(scale, 34), right: w, bottom: h - s(scale, 8) };
    text(hdc, &st_r, &status, p.fg, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
}

/// Tinggi teks membungkus pada lebar kolom mode baca,
/// diukur DrawText DT_CALCRECT dengan font yang sedang
/// terpilih di hdc.
unsafe fn wrapped_text_height(hdc: HDC, width: i32, txt: &str) -> i32 {
    let mut r = RECT { left: 0, top: 0, right: width.max(1), bottom: 0 };
    let mut wide_txt = wide(txt);
    DrawTextW(
        hdc,
        wide_txt.as_mut_ptr(),
        -1,
        &mut r,
        DT_WORDBREAK | DT_CALCRECT | DT_NOPREFIX,
    );
    (r.bottom - r.top).max(1)
}

/// Jenis baris mode baca bisa membawa kedalaman lipatan
/// details sesudah tanda pagar (mis. "p#1" isi lipatan
/// tingkat pertama, "summary#1" judul lipatan bersarang):
/// indentasi tambahannya 18px per tingkat dibatasi 4
/// tingkat, penanda buatan UI yang tidak bisa ditiru isi
/// halaman.
fn reader_kind_depth(kind: &str) -> (&str, usize) {
    match kind.rsplit_once('#') {
        Some((base, depth)) => {
            (base, depth.parse::<usize>().unwrap_or(0).min(4))
        }
        None => (kind, 0),
    }
}

/// Indentasi baris mode baca menurut jenisnya: li/
/// blockquote/tautan/penanda dan isi catatan 18px,
/// baris sumber qcite 36px (lebih dalam dari kutipannya
/// dan berlabel buatan UI, jadi atribusi jelas menempel
/// kutipan yang diatribusikannya dan isi halaman tidak
/// bisa meniru labelnya),
/// definisi dd 24px (istilah dt rata kiri tebal, jadi
/// pasangan istilah-definisi jelas dan penandanya buatan
/// UI), kepala+isi blok kontak address/addresshead 18px
/// (labelnya buatan UI di baris sendiri di luar isi,
/// baris-baris kontaknya dipertahankan di bawahnya),
/// caption+baris tabel tablecaption/tablerow/tablehead
/// 18px (caption isi halaman di atas tabelnya, baris
/// header tebal, garis kiri aksen yang sama mengikat
/// satu tabel utuh), kepala+isi catatan samping
/// asidehead/aside 18px (label kecilnya buatan UI di
/// baris sendiri di atas isi, isinya sebaris kolom teks
/// tanpa lebar tetap, garis kiri aksen yang sama),
/// kepala+isi rumus mathhead/math 18px (label kecilnya
/// buatan UI di baris sendiri di atas isi rumus, isinya
/// sebaris kolom teks membungkus tanpa gulir mendatar,
/// garis kiri aksen yang sama),
/// kepala+isi penanda media mediahead/media 18px
/// (label jujur tidak dimuatnya buatan UI di baris
/// sendiri di atas teks pendampingnya, garis kiri
/// aksen yang sama, tanpa tombol putar/poster/pemutar
/// semu dan tidak pernah jadi area klik),
/// kepala+isi penanda sematan embedhead/embed 18px
/// (label persis tidak dimuatnya buatan UI di baris
/// sendiri di atas host tujuan teks polos dan teks
/// pendampingnya, garis kiri aksen yang sama, tanpa
/// tombol putar/klik memuat dan tidak pernah jadi
/// area klik atau tautan),
/// kepala+isi penanda grafis graphichead/graphic 18px
/// (label jujur tidak digambarnya buatan UI di baris
/// sendiri di atas teks pendampingnya, garis kiri
/// aksen yang sama, tanpa gambar/tombol dan tidak
/// pernah jadi area klik),
/// pemisah hr 0px (garisnya selebar
/// kolom teks, hanya menjorok sedalam lipatannya),
/// entri daftar isi toc0-toc3
/// 14px per langkah relatif terdangkal (maks 42px, Frigg),
/// sisanya rata kiri kolom.
fn reader_row_indent(kind: &str, scale: f64) -> i32 {
    match kind {
        "qcite" => s(scale, 36),
        "dd" => s(scale, 24),
        "li" | "blockquote" | "a" | "fnref" | "fn" | "summary"
        | "address" | "addresshead" | "tablecaption" | "tablerow"
        | "tablehead" | "aside" | "asidehead" | "math" | "mathhead" | "media" | "mediahead" | "embed" | "embedhead" | "graphic" | "graphichead" => s(scale, 18),
        "toc1" => s(scale, 14),
        "toc2" => s(scale, 28),
        "toc3" => s(scale, 42),
        _ => 0,
    }
}

/// Jarak tegak sebelum baris mode baca: baris sumber
/// qcite rapat 6px menempel kutipannya, isi blok kontak
/// address rapat 6px menempel label kepalanya, isi
/// catatan samping aside rapat 6px menempel label
/// kecilnya, isi rumus math rapat 6px menempel label
/// kecilnya, teks pendamping media rapat 6px menempel
/// label tidak dimuatnya, host/teks pendamping sematan
/// rapat 6px menempel label tidak dimuatnya, teks
/// pendamping grafis rapat 6px menempel label tidak
/// digambarnya, baris tabel
/// tablerow/tablehead rapat 6px
/// menempel caption dan baris sebelumnya jadi satu tabel
/// utuh, baris
/// lain 18px. Baris hr sendiri tingginya tetap 12px
/// dengan garis 2px di tengahnya, jadi jarak total
/// pemisah tematik dari isi sebelum/sesudahnya simetris.
fn reader_row_gap(kind: &str, scale: f64) -> i32 {
    if kind == "qcite"
        || kind == "address"
        || kind == "aside"
        || kind == "math"
        || kind == "media"
        || kind == "embed"
        || kind == "graphic"
        || kind == "tablerow"
        || kind == "tablehead"
    {
        s(scale, 6)
    } else {
        s(scale, 18)
    }
}

/// Baris daftar isi yang sedang aktif menurut gulir panel:
/// heading terakhir yang awalnya sudah dilewati posisi
/// baca (sedikit di bawah tepi atas isi, sama seperti
/// posisi mendarat klik daftar isi); di gulir maksimum
/// heading terakhir aktif walau tidak bisa mencapai atas
/// panel, tanpa overscroll paksa (Hodr). None bila belum
/// ada heading yang dilewati.
fn reader_active_toc_row(
    targets: &[(usize, usize)],
    row_tops: &[i32],
    scroll: i32,
    max_scroll: i32,
    scale: f64,
) -> Option<usize> {
    if targets.is_empty() {
        return None;
    }
    if max_scroll > 0 && scroll >= max_scroll {
        return targets.last().map(|(row, _)| *row);
    }
    let batas = scroll + s(scale, 12);
    targets
        .iter()
        .filter(|(_, target)| {
            row_tops.get(*target).is_some_and(|top| *top <= batas)
        })
        .last()
        .map(|(row, _)| *row)
}

/// Lukisan mode baca: kolom tengah maks 680px (di bawah
/// batas 720px dan kira-kira 68 karakter huruf isi 18px),
/// padding samping minimal 24px, judul 30px, subjudul
/// aksen, isi 18px rata kiri satu kolom. Baris panel =
/// (teks, jenis): title/h1 font judul, h2-h6 aksen, li
/// berpenanda titik, blockquote garis kiri + redup,
/// qcite baris sumber menjorok lebih dalam + garis kiri
/// yang sama + redup + jarak rapat menempel kutipannya, pre
/// dan note redup, a tautan aksen bergaris bawah yang
/// area kliknya dicatat buat on_click, tochead kepala
/// daftar isi aksen yang bisa diklik buat melipat, dan
/// toc0-toc3 entri daftar isi aksen bergaris bawah
/// berindentasi relatif yang kliknya menggulir panel ini
/// ke heading-nya, fnref penanda catatan aksen bergaris
/// bawah yang kliknya menggulir ke isi catatannya di
/// daftar catatan akhir panel (notehead kepalanya), dan
/// fn isi catatan yang kliknya kembali ke penanda asal
/// persisnya, addresshead label kepala blok kontak
/// address tebal aksen di baris sendiri di luar isi dan
/// address baris-baris kontaknya menjorok bergaris kiri
/// yang sama (label buatan UI, isi halaman tidak bisa
/// menirunya; tautan di dalamnya baris a tersendiri,
/// mailto/tel tetap teks biasa tidak bisa diklik),
/// asidehead label kecil (14px) catatan samping aside
/// buatan UI aksen di barisnya sendiri di atas isi dan
/// aside isinya redup menjorok sebaris kolom teks tanpa
/// lebar tetap bergaris kiri yang sama, jarak tegaknya
/// wajar dan rapat ke labelnya (label buatan UI, isi
/// halaman tidak bisa menirunya dan judul tidak dikarang
/// dari isi halaman; tautan di dalamnya baris a
/// tersendiri, mailto/tel tetap teks biasa tidak bisa
/// diklik),
/// mathhead label kecil (14px) rumus MathML buatan UI
/// aksen di barisnya sendiri di atas isi dan math isinya
/// menjorok sebaris kolom teks membungkus bergaris kiri
/// yang sama, jarak tegaknya rapat ke labelnya (label
/// buatan UI, isi halaman tidak bisa menirunya; rumus
/// hanya-gambar berlabel UI tidak terbaca tanpa memuat
/// sumber luar, tautan/annotation di dalam rumus teks
/// saja tidak bisa diklik),
/// mediahead label kecil (14px) penanda media buatan UI
/// aksen jujur tidak dimuat di mode baca di barisnya
/// sendiri di atas media teks pendampingnya yang redup
/// menjorok sebaris kolom teks membungkus bergaris kiri
/// yang sama, jarak tegaknya rapat ke labelnya (tanpa
/// tombol putar, poster, atau pemutar semu dan tidak
/// pernah jadi area klik, jadi kliknya tidak memuat
/// media dari sumber luar; ringkasan mediaextra tampil
/// sebagai baris mediahead berlabel jumlah buatan UI),
/// embedhead label kecil (14px) penanda sematan buatan
/// UI aksen persis tidak dimuat di mode baca di barisnya
/// sendiri di atas embed host tujuan teks polos dan
/// teks pendampingnya yang redup menjorok sebaris kolom
/// teks membungkus bergaris kiri yang sama, jarak
/// tegaknya rapat ke labelnya (tanpa tombol putar/klik
/// memuat, favicon, thumbnail, atau tautan dan tidak
/// pernah jadi area klik, jadi kliknya tidak memuat
/// sumber luar; ringkasan embedextra tampil sebagai
/// baris embedhead berlabel jumlah buatan UI),
/// graphichead label kecil (14px) penanda grafis
/// buatan UI aksen jujur tidak digambar di mode baca
/// di barisnya sendiri di atas graphic teks
/// pendampingnya yang redup menjorok sebaris kolom
/// teks membungkus bergaris kiri yang sama, jarak
/// tegaknya rapat ke labelnya (tanpa gambar, tombol,
/// atau area klik, jadi kliknya tidak menggambar/
/// memuat apa pun; ringkasan graphicextra tampil
/// sebagai baris graphichead berlabel jumlah buatan
/// UI),
/// tablecaption caption tabel isi halaman di atas
/// tabelnya lebih kecil (14px) dan redup rata kiri
/// menjorok bergaris kiri yang sama, bukan label sistem,
/// tablerow baris sel-sel tabel urutan kolom aslinya
/// dengan penanda kosong buatan UI di posisi sel kosong,
/// tablehead baris header-nya tebal jadi th beda dari td
/// (th di baris campuran berkurung sudut buatan UI di
/// labelnya; tautan di sel baris a tersendiri, mailto/
/// tel tetap teks sel biasa tidak bisa diklik),
/// summary judul lipatan details tebal aksen
/// bergaris kiri yang kliknya membuka/menutup isinya di
/// panel ini (chevron di labelnya buatan UI, isi lipatan
/// menjorok per kedalaman lewat akhiran #kedalaman jenis
/// barisnya), dt istilah daftar definisi tebal rata kiri
/// dan dd definisinya menjorok 24px (penanda buatan UI,
/// isi halaman tidak bisa menirunya), hr pemisah
/// tematik berupa garis redup buatan UI selebar kolom
/// teksnya (menjorok hanya sedalam lipatannya, tanpa
/// teks/label halaman dan tidak bisa diklik); entri aktif
/// mengikuti gulir diberi
/// garis kiri aksen, bukan cuma beda warna (Hathor).
/// Tombol Tutup
/// berlabel jelas, area klik
/// 88x44, tetap di kanan atas tidak ikut gulir.
/// Semua teks polos dari host yang sudah disanitasi; tidak
/// ada HTML yang digambar. Gulir maksimum hasil ukur
/// disimpan buat roda mouse/tombol gulir.
/// Rect kepala panel mode baca satu sumber buat lukisan
/// dan klik: judul kiri (klik balik ke atas), lalu di
/// kanan berurutan tombol "Salin", tombol "Simpan teks",
/// dan tombol Tutup 88x44 (Bixia). Salin dan Simpan
/// hanya saat artikelnya ada. Panel sempit judulnya
/// yang menyusut sampai habis; tombol-tombolnya tidak
/// hilang dan tidak bergeser dari tepi kanan.
fn reader_header_rects(
    w: i32,
    scale: f64,
    actions: bool,
) -> (RECT, Option<RECT>, Option<RECT>, RECT) {
    let close_r = RECT { left: w - s(scale, 112), top: s(scale, CHROME_H) + s(scale, 8), right: w - s(scale, 24), bottom: s(scale, CHROME_H) + s(scale, 52) };
    let save_r = actions.then(|| RECT {
        left: w - s(scale, 240),
        top: s(scale, CHROME_H) + s(scale, 8),
        right: w - s(scale, 120),
        bottom: s(scale, CHROME_H) + s(scale, 52),
    });
    let copy_r = actions.then(|| RECT {
        left: w - s(scale, 320),
        top: s(scale, CHROME_H) + s(scale, 8),
        right: w - s(scale, 248),
        bottom: s(scale, CHROME_H) + s(scale, 52),
    });
    let title_right = if actions {
        w - s(scale, 336)
    } else {
        w - s(scale, 128)
    };
    let title_r = RECT { left: s(scale, 24), top: s(scale, CHROME_H) + s(scale, 12), right: title_right.max(s(scale, 24)), bottom: s(scale, CHROME_H) + s(scale, 48) };
    (title_r, copy_r, save_r, close_r)
}

unsafe fn paint_reader(hdc: HDC, w: i32, h: i32, sh: &Shared, p: &Palette) {
    let snap = &sh.snap;
    let scale = snap.scale;
    let area = RECT { left: 0, top: s(scale, CHROME_H), right: w, bottom: h };
    fill(hdc, &area, p.bg2);
    let (title_r, copy_r, save_r, close_r) =
        reader_header_rects(w, scale, snap.reader_text_actions);
    text(hdc, &title_r, &snap.panel_title, p.fg, DT_SINGLELINE | DT_VCENTER);
    if let Some(copy_r) = copy_r {
        text(hdc, &copy_r, if snap.lang_en { "Copy" } else { "Salin" }, p.accent, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
    }
    if let Some(save_r) = save_r {
        text(hdc, &save_r, if snap.lang_en { "Save text" } else { "Simpan teks" }, p.accent, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
    }
    text(hdc, &close_r, if snap.lang_en { "Close" } else { "Tutup" }, p.muted, DT_SINGLELINE | DT_VCENTER | DT_CENTER);

    let col_w = s(scale, 680).min(w - s(scale, 48)).max(s(scale, 120));
    let x0 = (w - col_w) / 2;
    let top = s(scale, CHROME_H) + s(scale, 64);
    let gap = s(scale, 18);
    let gaps: Vec<i32> = snap
        .panel_rows
        .iter()
        .map(|(_, kind)| reader_row_gap(reader_kind_depth(kind).0, scale))
        .collect();
    // Ukur dulu semua blok buat gulir maksimum yang jujur,
    // baru gambar yang masuk layar.
    let mut heights: Vec<i32> = Vec::with_capacity(snap.panel_rows.len());
    for (main, kind) in &snap.panel_rows {
        let (base_kind, depth) = reader_kind_depth(kind);
        let big = matches!(base_kind, "title" | "h1");
        SelectObject(
            hdc,
            if big {
                sh.font_reader_title
            } else if base_kind == "dt"
                || base_kind == "summary"
                || base_kind == "addresshead"
                || base_kind == "tablehead"
            {
                sh.font_reader_bold
            } else if base_kind == "tablecaption" || base_kind == "asidehead" || base_kind == "mathhead" || base_kind == "mediahead" || base_kind == "embedhead" || base_kind == "graphichead" {
                sh.font
            } else {
                sh.font_reader
            } as _,
        );
        let indent = reader_row_indent(base_kind, scale)
            + s(scale, 18 * depth as i32);
        // Pemisah hr bukan teks: tinggi tetap buat garis
        // visualnya di tengah, teks barisnya selalu kosong.
        heights.push(if base_kind == "hr" {
            s(scale, 12)
        } else {
            wrapped_text_height(hdc, col_w - indent, main)
        });
    }
    let content_h: i32 = heights.iter().sum::<i32>()
        + gaps.iter().skip(1).sum::<i32>();
    let view_h = (h - top - s(scale, 24)).max(0);
    let max_scroll = (content_h - view_h).max(0);
    sh.reader_scroll_max.set(max_scroll);
    let scroll = sh.panel_scroll.clamp(0, max_scroll);
    // Peta posisi y tiap baris buat lompatan daftar isi
    // dan penanda aktif, dari ukur yang sama persis dengan
    // lukisan ini.
    let mut row_tops: Vec<i32> = Vec::with_capacity(heights.len());
    let mut awal = 0i32;
    for (i, height) in heights.iter().enumerate() {
        row_tops.push(awal);
        awal += height + gaps.get(i + 1).copied().unwrap_or(gap);
    }
    let active_toc_row = reader_active_toc_row(
        &snap.reader_toc_targets,
        &row_tops,
        scroll,
        max_scroll,
        scale,
    );
    *sh.reader_row_tops.borrow_mut() = row_tops;

    sh.reader_click_rects.borrow_mut().clear();
    let mut y = top - scroll;
    for (row, ((main, kind), height)) in
        snap.panel_rows.iter().zip(heights.iter()).enumerate()
    {
        let bottom = y + height;
        if bottom >= top && y < h {
            let (base_kind, depth) = reader_kind_depth(kind);
            let depth_indent = s(scale, 18 * depth as i32);
            let big = matches!(base_kind, "title" | "h1");
            let toc_entry = matches!(base_kind, "toc0" | "toc1" | "toc2" | "toc3");
            SelectObject(
                hdc,
                if big {
                    sh.font_reader_title
                } else if base_kind == "dt"
                    || base_kind == "summary"
                    || base_kind == "addresshead"
                    || base_kind == "tablehead"
                {
                    sh.font_reader_bold
                } else if base_kind == "tablecaption" || base_kind == "asidehead" || base_kind == "mathhead" || base_kind == "mediahead" || base_kind == "embedhead" || base_kind == "graphichead" {
                    sh.font
                } else if base_kind == "a" || base_kind == "fnref" || toc_entry {
                    sh.font_reader_link
                } else {
                    sh.font_reader
                } as _,
            );
            let indent = reader_row_indent(base_kind, scale) + depth_indent;
            if base_kind == "li" {
                let dot = RECT {
                    left: x0 + depth_indent,
                    top: y,
                    right: x0 + indent,
                    bottom,
                };
                text(hdc, &dot, "•", p.accent, DT_SINGLELINE);
            }
            if base_kind == "blockquote"
                || base_kind == "qcite"
                || base_kind == "summary"
                || base_kind == "address"
                || base_kind == "addresshead"
                || base_kind == "aside"
                || base_kind == "asidehead"
                || base_kind == "math"
                || base_kind == "mathhead"
                || base_kind == "media"
                || base_kind == "mediahead"
                || base_kind == "embed"
                || base_kind == "embedhead"
                || base_kind == "graphic"
                || base_kind == "graphichead"
                || base_kind == "tablecaption"
                || base_kind == "tablerow"
                || base_kind == "tablehead"
            {
                let bar = RECT {
                    left: x0 + depth_indent,
                    top: y,
                    right: x0 + depth_indent + s(scale, 3),
                    bottom,
                };
                fill(hdc, &bar, p.accent);
            }
            if active_toc_row == Some(row) {
                // Penanda aktif daftar isi: garis kiri
                // aksen di samping entri, terlihat lagi
                // saat daftar isi digulir kembali ke atas.
                let bar = RECT {
                    left: x0 + indent - s(scale, 10),
                    top: y,
                    right: x0 + indent - s(scale, 7),
                    bottom,
                };
                fill(hdc, &bar, p.accent);
            }
            let color = match base_kind {
                "h2" | "h3" | "h4" | "h5" | "h6" | "a" | "tochead" | "toc0"
                | "toc1" | "toc2" | "toc3" | "fnref" | "notehead"
                | "summary" | "addresshead" | "asidehead" | "mathhead" | "mediahead" | "embedhead" | "graphichead" => p.accent,
                "blockquote" | "qcite" | "pre" | "note" | "tablecaption" | "aside" | "media" | "embed" | "graphic" => p.muted,
                _ => p.fg,
            };
            let r = RECT { left: x0 + indent, top: y, right: x0 + col_w, bottom };
            if base_kind == "a" || base_kind == "tochead"
                || base_kind == "fnref" || base_kind == "fn"
                || base_kind == "summary" || toc_entry
            {
                // Area klik persis rect lukisan baris ini;
                // main memetakan nomor barisnya ke alamat
                // tautan atau tujuan daftar isi.
                sh.reader_click_rects.borrow_mut().push((row, r));
            }
            if base_kind == "hr" {
                // Garis pemisah visual buatan UI selebar
                // kolom teksnya: dari indentasi lipatannya
                // sampai tepi kanan kolom, 2px redup di
                // tengah tinggi baris tetapnya. Bukan teks
                // tanda hubung atau label dari halaman, dan
                // barisnya tidak pernah jadi area klik.
                let line_h = s(scale, 2).max(1);
                let line = RECT {
                    left: x0 + depth_indent,
                    top: y + (height - line_h) / 2,
                    right: x0 + col_w,
                    bottom: y + (height - line_h) / 2 + line_h,
                };
                fill(hdc, &line, p.muted);
            } else {
                text(hdc, &r, main, color, DT_WORDBREAK | DT_NOPREFIX);
            }
        }
        y = bottom + gaps.get(row + 1).copied().unwrap_or(gap);
        if y >= h && scroll > 0 {
            // Blok sesudah layar tidak perlu digambar; ukur
            // di atas sudah menghitung gulir maksimumnya.
            break;
        }
    }
    SelectObject(hdc, sh.font as _);
}

/// Lukisan panel QR: kartu putih selalu (termasuk tema
/// gelap) berisi modul hitam persis, quiet zone 4 modul
/// di semua sisi, tanpa logo/warna aksen (eir). Ukuran
/// modul bilangan bulat terbesar yang muat sesudah alamat
/// bersih lengkap (membungkus, tidak dipotong) dan
/// peringatan pemindaian di bawahnya. Nol proses,
/// renderer, dan fetch baru; matriks dari memori panel.
unsafe fn paint_qr(hdc: HDC, w: i32, h: i32, sh: &Shared, p: &Palette) {
    let snap = &sh.snap;
    let scale = snap.scale;
    let area = RECT { left: 0, top: s(scale, CHROME_H), right: w, bottom: h };
    fill(hdc, &area, p.bg2);
    let title_r = RECT { left: s(scale, 24), top: s(scale, CHROME_H) + s(scale, 12), right: w - s(scale, 80), bottom: s(scale, CHROME_H) + s(scale, 48) };
    text(hdc, &title_r, &snap.panel_title, p.fg, DT_SINGLELINE | DT_VCENTER);
    let close_r = RECT { left: w - s(scale, 64), top: s(scale, CHROME_H) + s(scale, 12), right: w - s(scale, 24), bottom: s(scale, CHROME_H) + s(scale, 48) };
    text(hdc, &close_r, "×", p.muted, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
    let Some(qr) = &snap.qr_panel else {
        let r = RECT { left: s(scale, 24), top: s(scale, CHROME_H) + s(scale, 70), right: w - s(scale, 24), bottom: s(scale, CHROME_H) + s(scale, 110) };
        text(hdc, &r, if snap.lang_en { "Empty" } else { "Kosong" }, p.muted, DT_SINGLELINE | DT_VCENTER);
        return;
    };
    let warning = hampa::logic::qr_panel_warning(snap.lang_en);
    let text_w = s(scale, 720).min(w - s(scale, 48)).max(s(scale, 120));
    let addr_h = wrapped_text_height(hdc, text_w, &qr.address);
    let warn_h = wrapped_text_height(hdc, text_w, warning);
    let top = s(scale, CHROME_H) + s(scale, 56);
    let gap = s(scale, 12);
    let avail_h = h - top - gap - addr_h - gap - warn_h - s(scale, 16);
    let avail_w = w - s(scale, 48);
    // Modul utuh saja: skala pecahan mengaburkan tepi dan
    // menyulitkan pemindaian.
    let total = (qr.code.size + 8) as i32;
    let module = (avail_w.min(avail_h) / total).max(1);
    let card = module * total;
    let x0 = (w - card) / 2;
    let y0 = top;
    let card_r = RECT { left: x0, top: y0, right: x0 + card, bottom: y0 + card };
    fill(hdc, &card_r, rgb(255, 255, 255));
    // Satu brush hitam buat semua modul gelap, dibuang
    // sesudah lukisan; tidak ada bitmap yang disimpan.
    let brush = CreateSolidBrush(rgb(0, 0, 0));
    for y in 0..qr.code.size {
        for x in 0..qr.code.size {
            if qr.code.is_dark(x, y) {
                let r = RECT {
                    left: x0 + (x as i32 + 4) * module,
                    top: y0 + (y as i32 + 4) * module,
                    right: x0 + (x as i32 + 5) * module,
                    bottom: y0 + (y as i32 + 5) * module,
                };
                FillRect(hdc, &r, brush);
            }
        }
    }
    DeleteObject(brush as _);
    let text_x = (w - text_w) / 2;
    let addr_r = RECT {
        left: text_x,
        top: y0 + card + gap,
        right: text_x + text_w,
        bottom: y0 + card + gap + addr_h,
    };
    text(hdc, &addr_r, &qr.address, p.fg, DT_WORDBREAK | DT_NOPREFIX);
    let warn_r = RECT {
        left: text_x,
        top: addr_r.bottom + gap,
        right: text_x + text_w,
        bottom: addr_r.bottom + gap + warn_h,
    };
    text(hdc, &warn_r, warning, p.muted, DT_WORDBREAK | DT_NOPREFIX);
}

unsafe fn paint_panel(hdc: HDC, w: i32, h: i32, sh: &Shared, p: &Palette) {
    let snap = &sh.snap;
    let scroll = sh.panel_scroll;
    let hover = sh.hover;
    if snap.panel == Panel::Reader {
        paint_reader(hdc, w, h, sh, p);
        return;
    }
    if snap.panel == Panel::QrAddress {
        paint_qr(hdc, w, h, sh, p);
        return;
    }
    let scale = snap.scale;
    let area = RECT { left: 0, top: s(scale, CHROME_H), right: w, bottom: h };
    fill(hdc, &area, p.bg2);
    let title_r = RECT { left: s(scale, 24), top: s(scale, CHROME_H) + s(scale, 12), right: w - s(scale, 80), bottom: s(scale, CHROME_H) + s(scale, 48) };
    text(hdc, &title_r, &snap.panel_title, p.fg, DT_SINGLELINE | DT_VCENTER);
    let close_r = RECT { left: w - s(scale, 64), top: s(scale, CHROME_H) + s(scale, 12), right: w - s(scale, 24), bottom: s(scale, CHROME_H) + s(scale, 48) };
    text(hdc, &close_r, "×", p.muted, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
    // Baris tombol atas panel: Bookmark/Ekstensi dua
    // tombol separuh lebar, Riwayat satu tombol ekspor
    // selebar panel (masukan Surtur). Tombol ekspor
    // yang dipersenjatai berganti label konfirmasi yang
    // wajib menyebut berkas tidak terenkripsi berisi
    // alamat lengkap profil aktif saja (masukan Baldur).
    let import_row = matches!(
        snap.panel,
        Panel::Bookmarks | Panel::Extensions | Panel::History
    );
    if import_row {
        let mid = w / 2;
        let labels: &[&str] = match (snap.panel, snap.lang_en, snap.history_export_armed) {
            (Panel::Extensions, true, _) => &["Install extension from folder (pick manifest.json)…", "Open extensions folder"],
            (Panel::Extensions, false, _) => &["Pasang ekstensi dari folder (pilih manifest.json)…", "Buka folder ekstensi"],
            (Panel::History, true, true) => &["Click again to export this profile's history — unencrypted file with full addresses…"],
            (Panel::History, false, true) => &["Klik lagi untuk ekspor riwayat profil ini — berkas tidak terenkripsi berisi alamat lengkap…"],
            (Panel::History, true, false) => &["Export history to HTML…"],
            (Panel::History, false, false) => &["Ekspor riwayat ke HTML…"],
            (_, true, _) => &["Import bookmarks (Chrome/Firefox HTML)…", "Export bookmarks to HTML…"],
            (_, false, _) => &["Impor bookmark (HTML Chrome/Firefox)…", "Ekspor bookmark ke HTML…"],
        };
        let single = labels.len() == 1;
        for (i, label) in labels.iter().enumerate() {
            let r = RECT {
                left: if single || i == 0 { s(scale, 24) } else { mid + s(scale, 6) },
                top: s(scale, CHROME_H) + s(scale, 56),
                right: if single || i == 1 { w - s(scale, 24) } else { mid - s(scale, 6) },
                bottom: s(scale, CHROME_H) + s(scale, 96),
            };
            frame(hdc, &r, p.accent);
            let lr = RECT { left: r.left + s(scale, 12), ..r };
            text(hdc, &lr, label, p.accent, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
        }
    }
    if snap.panel_rows.is_empty() {
        let r = RECT { left: s(scale, 24), top: s(scale, CHROME_H) + s(scale, 70), right: w, bottom: s(scale, CHROME_H) + s(scale, 110) };
        text(hdc, &r, if snap.lang_en { "Empty" } else { "Kosong" }, p.muted, DT_SINGLELINE | DT_VCENTER);
    }
    let rects = panel_row_rects(w, h, snap.panel_rows.len(), scale, import_row);
    for (row, ((main, sub), r0)) in snap.panel_rows.iter().zip(rects.iter()).enumerate() {
        let r = &RECT { top: r0.top - scroll, bottom: r0.bottom - scroll, ..*r0 };
        if r.bottom < s(scale, CHROME_H) + s(scale, 100) {
            continue;
        }
        if r.top >= h {
            break;
        }
        // Baris tersorot panah panel cari tab digambar
        // kartu yang sama seperti hover, jadi tujuan
        // Enter terlihat walau fokus tetap di kolom cari.
        if in_rect(r, hover.0, hover.1) || snap.panel_highlight == Some(row) {
            let card = RECT { left: r.left - s(scale, 6), top: r.top + s(scale, 1), right: r.right + s(scale, 6), bottom: r.bottom - s(scale, 1) };
            round_card(hdc, &card, p.field, p.line);
        }
        let mr = RECT { left: r.left + s(scale, 8), top: r.top + s(scale, 2), right: r.right - s(scale, 8), bottom: r.top + s(scale, 22) };
        text(hdc, &mr, main, p.fg, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
        if !sub.is_empty() {
            let sr = RECT { left: r.left + s(scale, 8), top: r.top + s(scale, 21), right: r.right - s(scale, 8), bottom: r.bottom };
            text(hdc, &sr, sub, p.muted, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
        }
        let line = RECT { left: r.left, top: r.bottom - 1, right: r.right, bottom: r.bottom };
        fill(hdc, &line, p.line);
    }
}

fn push_action(action: Action) {
    SHARED.with(|cell| {
        if let Some(sh) = cell.borrow_mut().as_mut() {
            sh.actions.push(action);
            if let Some(wake) = &sh.wake {
                wake();
            }
        }
    });
}

/// Teks EDIT saat ini. Borrow SHARED tidak boleh dipegang
/// pemanggil: GetWindowTextW mengirim WM_GETTEXT ke edit_proc.
unsafe fn edit_text(edit: HWND) -> String {
    // Ukuran ikut panjang teks sebenarnya: alamat panjang
    // (>4.095 karakter) tidak terpotong diam-diam.
    let len = GetWindowTextLengthW(edit).max(0) as usize;
    let mut buf = vec![0u16; len + 1];
    let n = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Ubah teks EDIT secara programatis tanpa memicu saran:
/// EN_CHANGE yang dikirim SetWindowTextW ditekan flag ini.
unsafe fn set_edit_text(edit: HWND, text: &str) {
    SHARED.with(|cell| {
        if let Some(sh) = cell.borrow_mut().as_mut() {
            sh.suppress_edit_change = true;
            sh.edit_empty = text.is_empty();
        }
    });
    SetWindowTextW(edit, wide(text).as_ptr());
    SHARED.with(|cell| {
        if let Some(sh) = cell.borrow_mut().as_mut() {
            sh.suppress_edit_change = false;
        }
    });
}

/// Sembunyikan daftar saran. disarm=true juga mematikan izin
/// tampil sampai pengguna mengedit teks lagi (Esc, klik
/// luar, kehilangan fokus, Enter, klik saran, mode cari/
/// ganti nama); daftar kosong karena tidak ada yang cocok
/// tidak perlu disarm, ketikan berikutnya menghidupkan lagi.
unsafe fn hide_suggestions(disarm: bool) {
    let list = SHARED.with(|cell| {
        cell.borrow_mut().as_mut().map(|sh| {
            if disarm {
                sh.suggest_armed = false;
            }
            sh.suggest_sel = None;
            sh.list
        })
    });
    if let Some(list) = list {
        if !list.is_null() && IsWindowVisible(list) != 0 {
            ShowWindow(list, SW_HIDE);
        }
    }
}

/// Label satu baris saran: bintang bookmark, judul, url.
/// Tab/newline judul diratakan supaya satu saran satu baris.
fn suggestion_label(
    title: &str,
    url: &str,
    bookmarked: bool,
    real_host: Option<&str>,
    en: bool,
) -> String {
    let clean: String = title
        .chars()
        .map(|c| if matches!(c, '\t' | '\r' | '\n') { ' ' } else { c })
        .collect();
    let star = if bookmarked { "\u{2605} " } else { "" };
    // Nama pengguna mirip domain tepercaya: host asli
    // paling depan (frigg, khonsu), jadi pemotongan
    // kanan panel sempit mengorbankan judul, nama
    // pengguna, dan path lebih dulu, bukan host asli.
    if let Some(host) = real_host {
        let head = if en {
            format!("{star}\u{26a0} Real host: {host}")
        } else {
            format!("{star}\u{26a0} Host asli: {host}")
        };
        if clean.trim().is_empty() || clean == url {
            return format!("{head} \u{b7} {url}");
        }
        return format!("{head} \u{2014} {clean} \u{b7} {url}");
    }
    if clean.trim().is_empty() || clean == url {
        format!("{star}{url}")
    } else {
        format!("{star}{clean} \u{2014} {url}")
    }
}

/// Penanda netral saran yang faviconnya belum ada di cache
/// sesi ini: garis abu-abu (muted) di slot ikon tetap yang
/// sama dengan favicon, jadi teks tidak pernah bergeser
/// saat ikon asli muncul (masukan Bixia/Sif). Bookmark
/// berbentuk pita bookmark, riwayat berbentuk jam, supaya
/// penanda tidak menyiratkan situs riwayat ter-bookmark.
/// Digambar GDI dari nol: nol unduhan, nol berkas ikon.
unsafe fn draw_suggestion_neutral(hdc: HDC, icon: &RECT, bookmarked: bool, color: COLORREF, scale: f64) {
    let pen = CreatePen(PS_SOLID, s(scale, 1).max(1), color);
    let old_pen = SelectObject(hdc, pen as _);
    let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH) as _);
    if bookmarked {
        let l = icon.left + s(scale, 3);
        let r = icon.right - s(scale, 3);
        let t = icon.top + s(scale, 1);
        let b = icon.bottom - s(scale, 1);
        let mid_x = (l + r) / 2;
        let notch_y = b - s(scale, 4);
        let pts = [
            windows_sys::Win32::Foundation::POINT { x: l, y: t },
            windows_sys::Win32::Foundation::POINT { x: r, y: t },
            windows_sys::Win32::Foundation::POINT { x: r, y: b },
            windows_sys::Win32::Foundation::POINT { x: mid_x, y: notch_y },
            windows_sys::Win32::Foundation::POINT { x: l, y: b },
        ];
        Polygon(hdc, pts.as_ptr(), pts.len() as i32);
    } else {
        let inset = s(scale, 1);
        Ellipse(
            hdc,
            icon.left + inset,
            icon.top + inset,
            icon.right - inset,
            icon.bottom - inset,
        );
        let cx = (icon.left + icon.right) / 2;
        let cy = (icon.top + icon.bottom) / 2;
        MoveToEx(hdc, cx, cy, std::ptr::null_mut());
        LineTo(hdc, cx, icon.top + s(scale, 4));
        MoveToEx(hdc, cx, cy, std::ptr::null_mut());
        LineTo(hdc, icon.right - s(scale, 4), cy + s(scale, 2));
    }
    SelectObject(hdc, old_brush);
    SelectObject(hdc, old_pen);
    DeleteObject(pen as _);
}

/// Gambar satu baris saran (owner-draw LISTBOX): latar,
/// slot ikon tetap 16x16 logis sejak awal, lalu label.
/// Ikon adalah snapshot Arc dari cache saat daftar dibuat;
/// panah hanya memindahkan sorotan lewat LB_SETCURSEL dan
/// menggambar ulang baris terdampak, daftar dan ikon tidak
/// dibangun/dicari ulang (masukan Daikoku/Sif).
unsafe fn draw_suggestion_item(dis: *const DRAWITEMSTRUCT) {
    if dis.is_null() {
        return;
    }
    let dis = &*dis;
    let got = SHARED.with(|cell| {
        cell.borrow().as_ref().and_then(|sh| {
            if dis.hwndItem != sh.list {
                return None;
            }
            Some((
                sh.snap.suggestions.get(dis.itemID as usize).cloned(),
                sh.snap.scale,
                sh.snap.theme.clone(),
                sh.snap.lang_en,
                sh.font,
            ))
        })
    });
    let Some((suggestion, scale, theme, en, font)) = got else { return };
    let p = palette_theme(&theme);
    let selected = dis.itemState & ODS_SELECTED != 0;
    let (bg, fg) = if selected {
        (GetSysColor(COLOR_HIGHLIGHT), GetSysColor(COLOR_HIGHLIGHTTEXT))
    } else {
        (p.field, p.fg)
    };
    fill(dis.hDC, &dis.rcItem, bg);
    let Some(suggestion) = suggestion else { return };
    let icon_size = s(scale, 16);
    let icon = RECT {
        left: dis.rcItem.left + s(scale, 8),
        top: (dis.rcItem.top + dis.rcItem.bottom - icon_size) / 2,
        right: dis.rcItem.left + s(scale, 8) + icon_size,
        bottom: (dis.rcItem.top + dis.rcItem.bottom - icon_size) / 2 + icon_size,
    };
    match &suggestion.favicon {
        Some(pixels) => draw_favicon(dis.hDC, &icon, pixels),
        None => draw_suggestion_neutral(
            dis.hDC,
            &icon,
            suggestion.bookmarked,
            if selected { fg } else { p.muted },
            scale,
        ),
    }
    SelectObject(dis.hDC, font as _);
    let label = suggestion_label(
        &suggestion.title,
        &suggestion.display_url,
        suggestion.bookmarked,
        suggestion.real_host.as_deref(),
        en,
    );
    let text_rect = RECT {
        left: icon.right + s(scale, 8),
        right: dis.rcItem.right - s(scale, 8),
        ..dis.rcItem
    };
    text(
        dis.hDC,
        &text_rect,
        &label,
        fg,
        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
    );
}

/// Posisikan daftar saran tepat di bawah kolom alamat,
/// selebar kolomnya, tinggi per item diskala. show=true
/// menampilkannya tanpa mengambil fokus; show=false hanya
/// memindahkan yang sudah tampil (resize). Rect sama dan
/// sudah tampil: tidak disentuh, sync berkala tidak berkedip.
unsafe fn layout_suggestions(hwnd: HWND, show: bool) {
    let got = SHARED.with(|cell| {
        cell.borrow().as_ref().map(|sh| {
            (
                sh.list,
                sh.snap.scale,
                sh.snap.suggestions.len(),
                sh.snap.address_warning.clone(),
                sh.snap.security.clone(),
                sh.home_search && sh.snap.home_active && sh.snap.panel == Panel::None,
            )
        })
    });
    let Some((list, scale, count, warning, security, home_search)) = got else { return };
    if list.is_null() || count == 0 {
        return;
    }
    let visible = IsWindowVisible(list) != 0;
    if !show && !visible {
        return;
    }
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut client);
    let er = if home_search {
        search_rect(client.right, client.bottom, scale)
    } else {
        edit_rect(client.right, scale, &warning, &security)
    };
    let mut pt = windows_sys::Win32::Foundation::POINT {
        x: er.left,
        y: er.bottom + s(scale, 2),
    };
    ClientToScreen(hwnd, &mut pt);
    let w = (er.right - er.left).max(40);
    let h = s(scale, 28) * count as i32 + 2;
    if visible {
        let mut cur: RECT = std::mem::zeroed();
        GetWindowRect(list, &mut cur);
        if cur.left == pt.x && cur.top == pt.y && cur.right - cur.left == w && cur.bottom - cur.top == h {
            return;
        }
    }
    SetWindowPos(
        list,
        HWND_TOP,
        pt.x,
        pt.y,
        w,
        h,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
}

/// Label menu tambah daftar bacaan: polos bila tab aktif
/// boleh disimpan, beralasan jujur (dan nonaktif) bila
/// tab privat/sekali pakai/beranda/halaman tidak sah.
fn reading_add_label(lang_en: bool, state: &str) -> String {
    match (lang_en, state) {
        (true, "private") => "Add to reading list (private tab is not saved)".into(),
        (false, "private") => "Tambah ke daftar bacaan (tab privat tidak disimpan)".into(),
        (true, "sekali") => "Add to reading list (single-use tab is not saved)".into(),
        (false, "sekali") => "Tambah ke daftar bacaan (tab sekali pakai tidak disimpan)".into(),
        (true, "home") => "Add to reading list (home page is not saved)".into(),
        (false, "home") => "Tambah ke daftar bacaan (beranda tidak disimpan)".into(),
        (true, "ok") => "Add to reading list".into(),
        (false, "ok") => "Tambah ke daftar bacaan".into(),
        (true, _) => "Add to reading list (this page cannot be saved)".into(),
        (false, _) => "Tambah ke daftar bacaan (halaman ini tidak bisa disimpan)".into(),
    }
}

/// Label menu simpan PDF: polos bila tab aktif boleh
/// disimpan, beralasan jujur (dan nonaktif) bila beranda,
/// tab tidur, job PDF lain jalan, atau halaman tidak sah.
/// Tanpa shortcut keyboard, menu saja.
fn pdf_save_label(lang_en: bool, state: &str) -> String {
    match (lang_en, state) {
        (true, "home") => "Save page as PDF (home page cannot be saved)".into(),
        (false, "home") => "Simpan halaman sebagai PDF (beranda tidak bisa disimpan)".into(),
        (true, "sleeping") => "Save page as PDF (sleeping tab is not woken)".into(),
        (false, "sleeping") => "Simpan halaman sebagai PDF (tab tidur tidak dibangunkan)".into(),
        (true, "busy") => "Save page as PDF (another PDF is still being saved)".into(),
        (false, "busy") => "Simpan halaman sebagai PDF (PDF lain masih disimpan)".into(),
        (true, "ok") => "Save page as PDF".into(),
        (false, "ok") => "Simpan halaman sebagai PDF".into(),
        (true, _) => "Save page as PDF (this page cannot be saved)".into(),
        (false, _) => "Simpan halaman sebagai PDF (halaman ini tidak bisa disimpan)".into(),
    }
}

/// Label menu tangkapan layar: menyebut jujur hanya
/// halaman yang terlihat (bukan halaman penuh), polos
/// bila tab aktif boleh ditangkap, beralasan jujur (dan
/// nonaktif) bila beranda, tab tidur, tangkapan lain
/// jalan, atau halaman tidak sah. Tanpa shortcut
/// keyboard, menu saja.
fn screenshot_save_label(lang_en: bool, state: &str) -> String {
    match (lang_en, state) {
        (true, "home") => "Save screenshot of visible page (PNG) (home page cannot be captured)".into(),
        (false, "home") => "Simpan tangkapan layar halaman terlihat (PNG) (beranda tidak bisa ditangkap)".into(),
        (true, "sleeping") => "Save screenshot of visible page (PNG) (sleeping tab is not woken)".into(),
        (false, "sleeping") => "Simpan tangkapan layar halaman terlihat (PNG) (tab tidur tidak dibangunkan)".into(),
        (true, "busy") => "Save screenshot of visible page (PNG) (another screenshot is still being saved)".into(),
        (false, "busy") => "Simpan tangkapan layar halaman terlihat (PNG) (tangkapan layar lain masih disimpan)".into(),
        (true, "ok") => "Save screenshot of visible page (PNG)".into(),
        (false, "ok") => "Simpan tangkapan layar halaman terlihat (PNG)".into(),
        (true, _) => "Save screenshot of visible page (PNG) (this page cannot be captured)".into(),
        (false, _) => "Simpan tangkapan layar halaman terlihat (PNG) (halaman ini tidak bisa ditangkap)".into(),
    }
}


/// Label menu buka di tab privat: polos bila tab aktif
/// boleh dibuka ulang di tab privat, beralasan jujur
/// (dan nonaktif) bila beranda, tab privat/sekali pakai,
/// tab tidur, atau halaman tidak sah. Tanpa shortcut
/// keyboard, menu saja.
fn open_private_label(lang_en: bool, state: &str) -> String {
    match (lang_en, state) {
        (true, "private") => "Open in private tab (already a private tab)".into(),
        (false, "private") => "Buka di tab privat (sudah tab privat)".into(),
        (true, "sekali") => "Open in private tab (single-use tab stays single-use)".into(),
        (false, "sekali") => "Buka di tab privat (tab sekali pakai tetap sekali pakai)".into(),
        (true, "home") => "Open in private tab (home page cannot be opened privately)".into(),
        (false, "home") => "Buka di tab privat (beranda tidak bisa dibuka privat)".into(),
        (true, "sleeping") => "Open in private tab (sleeping tab is not woken)".into(),
        (false, "sleeping") => "Buka di tab privat (tab tidur tidak dibangunkan)".into(),
        (true, "ok") => "Open in private tab".into(),
        (false, "ok") => "Buka di tab privat".into(),
        (true, _) => "Open in private tab (this page cannot be opened privately)".into(),
        (false, _) => "Buka di tab privat (halaman ini tidak bisa dibuka privat)".into(),
    }
}

/// Label menu buka di tab sekali pakai: polos bila tab
/// aktif (normal atau privat) boleh dibuka ulang di tab
/// sekali pakai, beralasan jujur (dan nonaktif) bila
/// beranda, tab sekali pakai, tab tidur, alamat terlalu
/// panjang, atau alamat tidak sah. Tanpa shortcut
/// keyboard, menu saja.
fn open_disposable_label(lang_en: bool, state: &str) -> String {
    match (lang_en, state) {
        (true, "sekali") => "Open in disposable tab (already a disposable tab)".into(),
        (false, "sekali") => "Buka di tab sekali pakai (sudah tab sekali pakai)".into(),
        (true, "home") => {
            "Open in disposable tab (home page cannot be opened in a disposable tab)".into()
        }
        (false, "home") => {
            "Buka di tab sekali pakai (beranda tidak bisa dibuka di tab sekali pakai)".into()
        }
        (true, "sleeping") => "Open in disposable tab (sleeping tab is not woken)".into(),
        (false, "sleeping") => "Buka di tab sekali pakai (tab tidur tidak dibangunkan)".into(),
        (true, "toolong") => {
            "Open in disposable tab (address too long for a disposable tab)".into()
        }
        (false, "toolong") => {
            "Buka di tab sekali pakai (alamat terlalu panjang untuk tab sekali pakai)".into()
        }
        (true, "ok") => "Open in disposable tab".into(),
        (false, "ok") => "Buka di tab sekali pakai".into(),
        (true, _) => {
            "Open in disposable tab (this address cannot be opened in a disposable tab)".into()
        }
        (false, _) => {
            "Buka di tab sekali pakai (alamat ini tidak bisa dibuka di tab sekali pakai)".into()
        }
    }
}

/// Label menu salin judul dan alamat: polos bila alamat
/// tab aktif boleh disalin, beralasan jujur (dan nonaktif)
/// bila beranda atau alamat internal yang tidak bisa
/// disalin. Tanpa shortcut keyboard, menu saja.
fn copy_title_address_label(lang_en: bool, state: &str) -> String {
    match (lang_en, state) {
        (true, "home") => "Copy title and address (home page has no web address)".into(),
        (false, "home") => "Salin judul dan alamat (beranda tidak punya alamat web)".into(),
        (true, "ok") => "Copy title and address".into(),
        (false, "ok") => "Salin judul dan alamat".into(),
        (true, _) => "Copy title and address (this address cannot be copied)".into(),
        (false, _) => "Salin judul dan alamat (alamat ini tidak bisa disalin)".into(),
    }
}

/// Label menu salin alamat bersih: polos bila alamat
/// tab aktif http/https, beralasan jujur (dan nonaktif)
/// bila beranda atau alamat bukan http/https. Tanpa
/// shortcut keyboard, menu saja.
fn copy_clean_address_label(lang_en: bool, state: &str) -> String {
    match (lang_en, state) {
        (true, "home") => "Copy clean address (home page has no web address)".into(),
        (false, "home") => "Salin alamat bersih (beranda tidak punya alamat web)".into(),
        (true, "ok") => "Copy clean address".into(),
        (false, "ok") => "Salin alamat bersih".into(),
        (true, _) => "Copy clean address (only web addresses can be cleaned)".into(),
        (false, _) => "Salin alamat bersih (hanya alamat web yang bisa dibersihkan)".into(),
    }
}

/// Label menu mode baca: polos bila tab aktif boleh,
/// beralasan jujur (dan nonaktif) di beranda native, tab
/// tidur, atau halaman yang tidak bisa dibaca. Tanpa
/// shortcut keyboard, menu tiga titik saja.
fn reader_label(lang_en: bool, state: &str) -> String {
    match (lang_en, state) {
        (true, "home") => "Reader mode (not available on the home page)".into(),
        (false, "home") => "Mode baca (tidak tersedia di beranda)".into(),
        (true, "sleeping") => {
            "Reader mode (sleeping tab \u{2014} open the tab first)".into()
        }
        (false, "sleeping") => {
            "Mode baca (tab tidur \u{2014} aktifkan tab dulu untuk mode baca)".into()
        }
        (true, "ok") => "Reader mode".into(),
        (false, "ok") => "Mode baca".into(),
        (true, _) => "Reader mode (not available on this page)".into(),
        (false, _) => "Mode baca (tidak tersedia di halaman ini)".into(),
    }
}

unsafe fn show_menu(hwnd: HWND, x: i32, y: i32, lang_en: bool, close_others: usize, close_right: usize, group_items: Vec<(String, String)>, reading_add: &str, pdf_save: &str, screenshot_save: &str, open_private: &str, open_disposable: &str, closed_group: &str, copy_title_address: &str, copy_clean_address: &str, reader_menu: &str, pip_menu: &str, site_info_menu: &str, qr_menu: &str, copy_markdown_link: &str, copy_all_markdown_links: &str, fold: hampa::logic::ToolbarFold, bookmarked: bool, downloads_active: usize) {
    let menu = CreatePopupMenu();
    // Label tutup massal menyebut jumlah persis yang akan
    // tertutup (Baldur); nol target itemnya tidak ditampilkan.
    let others_label = if lang_en {
        format!("Close {close_others} other tabs")
    } else {
        format!("Tutup {close_others} tab lain")
    };
    let right_label = if lang_en {
        format!("Close {close_right} tabs to the right")
    } else {
        format!("Tutup {close_right} tab di kanan")
    };
    let (cg_name, cg_count) = closed_group
        .rsplit_once('\t')
        .map(|(n, c)| (n, c.parse::<usize>().unwrap_or(0)))
        .unwrap_or(("", 0));
    let restore_group_item = (
        hampa::logic::restore_closed_group_label(cg_name, cg_count, lang_en),
        "restoreGroup".to_string(),
        209u32,
        cg_count > 0,
    );
    let mut items: Vec<(String, String, u32, bool)> = if lang_en {
        vec![
            ("New tab\tCtrl+T".into(), "new".into(), 219, true),
            ("New single-use tab\tCtrl+Shift+E".into(), "newSekaliPakai".into(), 1, true),
            ("New private tab\tCtrl+Shift+N".into(), "newPriv".into(), 2, true),
            (open_private_label(lang_en, open_private), "openPrivate".into(), 208, open_private == "ok"),
            (open_disposable_label(lang_en, open_disposable), "openDisposable".into(), 215, open_disposable == "ok"),
            ("Reopen closed tab\tCtrl+Shift+T".into(), "reopen".into(), 14, true),
            restore_group_item.clone(),
            ("Bookmarks\tCtrl+Shift+O".into(), "bookmarks".into(), 3, true),
            ("Bookmark all tabs\tCtrl+Shift+D".into(), "bookmarkAll".into(), 16, true),
            ("History\tCtrl+H".into(), "history".into(), 4, true),
            ("Downloads\tCtrl+J".into(), "downloads".into(), 5, true),
            ("Search open tabs\tCtrl+Shift+A".into(), "tabSearch".into(), 30, true),
            (reader_label(lang_en, reader_menu), "reader".into(), 200, reader_menu == "ok"),
            (hampa::logic::pip_menu_label(pip_menu, lang_en).into(), "pip".into(), 201, pip_menu == "ok" || pip_menu == "active"),
            (hampa::logic::site_info_menu_label(site_info_menu, lang_en).into(), "siteInfo".into(), 202, site_info_menu == "ok"),
            ("Site permissions".into(), "sitePermissions".into(), 203, true),
            (reading_add_label(lang_en, reading_add), "addReadingList".into(), 204, reading_add == "ok"),
            ("Reading list".into(), "readingList".into(), 205, true),
            ("Find in page\tCtrl+F".into(), "find".into(), 6, true),
            ("Zoom in".into(), "zoomIn".into(), 7, true),
            ("Zoom out".into(), "zoomOut".into(), 8, true),
            ("Zoom 100%".into(), "zoomReset".into(), 9, true),
            ("Reload\tCtrl+R".into(), "reload".into(), 23, true),
            ("Reload bypassing cache\tCtrl+Shift+R".into(), "hardReload".into(), 24, true),
            ("Stop loading\tEsc".into(), "stop".into(), 25, true),
            ("Copy address\tCtrl+Shift+C".into(), "copyAddress".into(), 26, true),
            (copy_title_address_label(lang_en, copy_title_address), "copyTitleAddress".into(), 210, copy_title_address == "ok"),
            (copy_clean_address_label(lang_en, copy_clean_address), "copyCleanAddress".into(), 211, copy_clean_address == "ok"),
            (hampa::logic::qr_menu_label(qr_menu, lang_en).into(), "showQrAddress".into(), 212, qr_menu == "ok"),
            (hampa::logic::markdown_link_label(copy_markdown_link, lang_en).into(), "copyMarkdownLink".into(), 213, copy_markdown_link == "ok"),
            (hampa::logic::all_tabs_markdown_label(copy_all_markdown_links, lang_en).into(), "copyAllMarkdownLinks".into(), 214, copy_all_markdown_links == "ok"),
            ("Paste and go\tCtrl+Shift+V".into(), "pasteGo".into(), 29, true),
            ("View source\tCtrl+U".into(), "viewSource".into(), 20, true),
            ("Mute tab\tCtrl+M".into(), "mute".into(), 17, true),
            ("Previous tab\tCtrl+PageUp".into(), "cyclePrev".into(), 27, true),
            ("Next tab\tCtrl+PageDown".into(), "cycle".into(), 28, true),
            ("Move tab left\tCtrl+Shift+PageUp".into(), "moveLeft".into(), 21, true),
            ("Move tab right\tCtrl+Shift+PageDown".into(), "moveRight".into(), 22, true),
            ("Print\tCtrl+P".into(), "print".into(), 10, true),
            (pdf_save_label(lang_en, pdf_save), "savePdf".into(), 206, pdf_save == "ok"),
            (screenshot_save_label(lang_en, screenshot_save), "saveScreenshot".into(), 207, screenshot_save == "ok"),
            ("Sleep other tabs".into(), "sleepOthers".into(), 11, true),
            ("Translate page".into(), "translate".into(), 13, true),
            ("Extensions".into(), "extensions".into(), 15, true),
            ("Settings".into(), "settings".into(), 12, true),
        ]
    } else {
        vec![
            ("Tab baru\tCtrl+T".into(), "new".into(), 219, true),
            ("Tab Sekali Pakai baru\tCtrl+Shift+E".into(), "newSekaliPakai".into(), 1, true),
            ("Tab privat baru\tCtrl+Shift+N".into(), "newPriv".into(), 2, true),
            (open_private_label(lang_en, open_private), "openPrivate".into(), 208, open_private == "ok"),
            (open_disposable_label(lang_en, open_disposable), "openDisposable".into(), 215, open_disposable == "ok"),
            ("Pulihkan tab tertutup\tCtrl+Shift+T".into(), "reopen".into(), 14, true),
            restore_group_item,
            ("Bookmark\tCtrl+Shift+O".into(), "bookmarks".into(), 3, true),
            ("Bookmark semua tab\tCtrl+Shift+D".into(), "bookmarkAll".into(), 16, true),
            ("Riwayat\tCtrl+H".into(), "history".into(), 4, true),
            ("Unduhan\tCtrl+J".into(), "downloads".into(), 5, true),
            ("Cari tab terbuka\tCtrl+Shift+A".into(), "tabSearch".into(), 30, true),
            (reader_label(lang_en, reader_menu), "reader".into(), 200, reader_menu == "ok"),
            (hampa::logic::pip_menu_label(pip_menu, lang_en).into(), "pip".into(), 201, pip_menu == "ok" || pip_menu == "active"),
            (hampa::logic::site_info_menu_label(site_info_menu, lang_en).into(), "siteInfo".into(), 202, site_info_menu == "ok"),
            ("Izin situs".into(), "sitePermissions".into(), 203, true),
            (reading_add_label(lang_en, reading_add), "addReadingList".into(), 204, reading_add == "ok"),
            ("Daftar bacaan".into(), "readingList".into(), 205, true),
            ("Cari di halaman\tCtrl+F".into(), "find".into(), 6, true),
            ("Zoom masuk".into(), "zoomIn".into(), 7, true),
            ("Zoom keluar".into(), "zoomOut".into(), 8, true),
            ("Zoom 100%".into(), "zoomReset".into(), 9, true),
            ("Muat ulang\tCtrl+R".into(), "reload".into(), 23, true),
            ("Muat ulang lewati cache\tCtrl+Shift+R".into(), "hardReload".into(), 24, true),
            ("Hentikan muatan\tEsc".into(), "stop".into(), 25, true),
            ("Salin alamat\tCtrl+Shift+C".into(), "copyAddress".into(), 26, true),
            (copy_title_address_label(lang_en, copy_title_address), "copyTitleAddress".into(), 210, copy_title_address == "ok"),
            (copy_clean_address_label(lang_en, copy_clean_address), "copyCleanAddress".into(), 211, copy_clean_address == "ok"),
            (hampa::logic::qr_menu_label(qr_menu, lang_en).into(), "showQrAddress".into(), 212, qr_menu == "ok"),
            (hampa::logic::markdown_link_label(copy_markdown_link, lang_en).into(), "copyMarkdownLink".into(), 213, copy_markdown_link == "ok"),
            (hampa::logic::all_tabs_markdown_label(copy_all_markdown_links, lang_en).into(), "copyAllMarkdownLinks".into(), 214, copy_all_markdown_links == "ok"),
            ("Tempel dan jalan\tCtrl+Shift+V".into(), "pasteGo".into(), 29, true),
            ("Lihat sumber\tCtrl+U".into(), "viewSource".into(), 20, true),
            ("Bisukan tab\tCtrl+M".into(), "mute".into(), 17, true),
            ("Tab sebelumnya\tCtrl+PageUp".into(), "cyclePrev".into(), 27, true),
            ("Tab berikutnya\tCtrl+PageDown".into(), "cycle".into(), 28, true),
            ("Geser tab ke kiri\tCtrl+Shift+PageUp".into(), "moveLeft".into(), 21, true),
            ("Geser tab ke kanan\tCtrl+Shift+PageDown".into(), "moveRight".into(), 22, true),
            ("Cetak\tCtrl+P".into(), "print".into(), 10, true),
            (pdf_save_label(lang_en, pdf_save), "savePdf".into(), 206, pdf_save == "ok"),
            (screenshot_save_label(lang_en, screenshot_save), "saveScreenshot".into(), 207, screenshot_save == "ok"),
            ("Tidurkan tab lain".into(), "sleepOthers".into(), 11, true),
            ("Terjemahkan halaman".into(), "translate".into(), 13, true),
            ("Ekstensi".into(), "extensions".into(), 15, true),
            ("Pengaturan".into(), "settings".into(), 12, true),
        ]
    };
    // Tombol toolbar yang terlipat karena jendela sempit
    // masuk menu ini dengan label utuh, hanya saat
    // terlipat: maju, beranda, tambah/hapus bookmark.
    // Unduhan dan tidurkan tab lain (klik meter RAM)
    // sudah jadi item tetap di atas, jadi tidak dobel.
    // Id 216-218, di atas item tetap terakhir 215.
    let mut folded_items: Vec<(String, String, u32, bool)> = Vec::new();
    if !fold.show_forward {
        folded_items.push((
            if lang_en { "Forward".into() } else { "Maju".into() },
            "forward".into(),
            216,
            true,
        ));
    }
    if !fold.show_home {
        folded_items.push((
            if lang_en { "Home".into() } else { "Beranda".into() },
            "home".into(),
            217,
            true,
        ));
    }
    if !fold.show_star {
        folded_items.push((
            match (lang_en, bookmarked) {
                (true, true) => "Remove bookmark".into(),
                (true, false) => "Add bookmark".into(),
                (false, true) => "Hapus bookmark".into(),
                (false, false) => "Tambah bookmark".into(),
            },
            "bookmark".into(),
            218,
            true,
        ));
    }
    for (i, item) in folded_items.into_iter().enumerate() {
        items.insert(i, item);
    }
    // Tombol unduhan terlipat membawa jumlah unduhan
    // aktifnya ke label menu, jadi unduhan jalan tidak
    // hilang diam-diam di jendela sempit.
    if !fold.show_downloads && downloads_active > 0 {
        if let Some(item) = items.iter_mut().find(|(_, action, _, _)| action == "downloads") {
            item.0 = if lang_en {
                format!("Downloads ({downloads_active} active)\tCtrl+J")
            } else {
                format!("Unduhan ({downloads_active} aktif)\tCtrl+J")
            };
        }
    }
    // Item grup tab dinamis sesudah item tetap: buat grup,
    // masuk grup yang ada, keluar, bubarkan. Id mulai 31
    // (1-29 item tetap lama, 30 cari tab terbuka, 200 mode
    // baca, 201 picture-in-picture, 202 info keamanan
    // situs, 203 izin situs, 204 tambah daftar bacaan,
    // 205 daftar bacaan, 206 simpan PDF, 207 tangkapan
    // layar PNG, 208 buka di tab privat, 209 pulihkan grup
    // tertutup, 210 salin judul dan alamat, 211 salin
    // alamat bersih, 212 kode QR alamat, 213 salin
    // tautan Markdown, 214 salin semua tautan tab
    // sebagai Markdown, dan 215 buka di tab sekali pakai
    // jauh di atas jangkauan grup
    // dinamis).
    for (i, (label, action)) in group_items.into_iter().enumerate() {
        items.push((label, action, 31 + i as u32, true));
    }
    if close_right > 0 {
        items.insert(3, (right_label, "closeRight".into(), 19, true));
    }
    if close_others > 0 {
        items.insert(3, (others_label, "closeOthers".into(), 18, true));
    }
    // Kepala menu: profil aktif yang sedang jalan, supaya
    // user selalu tahu sedang di profil mana (Chrome
    // menampilkannya di toolbar). Nonaktif, bukan aksi.
    let profile = SHARED.with(|cell| {
        cell.borrow().as_ref().map(|sh| sh.snap.profile.clone()).unwrap_or_default()
    });
    if !profile.is_empty() {
        let head = if lang_en { format!("Profile: {profile}") } else { format!("Profil aktif: {profile}") };
        AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, wide(&head).as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    }
    // Menu utama ringkas berkelompok submenu: daftar
    // datar 44+ item wajib gulir dan tidak enak dilihat.
    // Aksi/id tidak berubah, hanya susunan tampilnya.
    // Item terlipat toolbar (216-218) dan aksi tab baru
    // tetap di permukaan, sisanya masuk kelompok logis.
    let append = |parent: HMENU, label: &str, id: u32, enabled: bool| {
        let flags = if enabled { MF_STRING } else { MF_STRING | MF_GRAYED };
        AppendMenuW(parent, flags, id as usize, wide(label).as_ptr());
    };
    let by_id = |want: u32| items.iter().find(|(_, _, id, _)| *id == want);
    let append_id = |parent: HMENU, want: u32| {
        if let Some((label, _, id, enabled)) = by_id(want) {
            append(parent, label, *id, *enabled);
        }
    };
    let submenu = |label: &str, ids: &[u32]| {
        let sub = CreatePopupMenu();
        for want in ids {
            append_id(sub, *want);
        }
        AppendMenuW(menu, MF_STRING | MF_POPUP, sub as usize, wide(label).as_ptr());
    };
    for want in [216, 217, 218, 219, 2, 1, 14, 209] {
        append_id(menu, want);
    }
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    // Submenu Tab termasuk item grup dinamis (id >= 31).
    {
        let sub = CreatePopupMenu();
        for want in [208, 215, 30, 17, 27, 28, 21, 22, 11, 18, 19] {
            append_id(sub, want);
        }
        let group: Vec<_> = items.iter().filter(|(_, _, id, _)| *id >= 31 && *id < 200).collect();
        if !group.is_empty() {
            AppendMenuW(sub, MF_SEPARATOR, 0, std::ptr::null());
            for (label, _, id, enabled) in group {
                append(sub, label, *id, *enabled);
            }
        }
        AppendMenuW(menu, MF_STRING | MF_POPUP, sub as usize,
            wide(if lang_en { "Tab" } else { "Tab" }).as_ptr());
    }
    submenu(if lang_en { "Library" } else { "Pustaka" }, &[3, 16, 4, 5, 205, 204]);
    submenu(if lang_en { "Page" } else { "Halaman" },
        &[6, 7, 8, 9, 23, 24, 25, 200, 201, 13, 20, 29]);
    submenu(if lang_en { "Copy && share" } else { "Salin && bagikan" },
        &[26, 210, 211, 212, 213, 214]);
    submenu(if lang_en { "Print && save" } else { "Cetak && simpan" }, &[10, 206, 207]);
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    append_id(menu, 202);
    append_id(menu, 203);
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    append_id(menu, 15);
    append_id(menu, 12);
    let mut pt = windows_sys::Win32::Foundation::POINT { x, y };
    ClientToScreen(hwnd, &mut pt);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN,
        pt.x,
        pt.y,
        0,
        hwnd,
        std::ptr::null(),
    );
    DestroyMenu(menu);
    if cmd > 0 {
        if let Some((_, action, _, _)) = items.iter().find(|(_, _, id, _)| *id == cmd as u32) {
            push_action(Action::Shortcut(action.to_string()));
        }
    }
}

fn toast_rect(w: i32, scale: f64, toast: &str) -> RECT {
    let tw = hampa::logic::toast_width(toast.chars().count(), scale, w);
    let lines = if toast.chars().count() > 72 { 2 } else { 1 };
    RECT {
        left: (w - tw) / 2,
        top: s(scale, 8),
        right: (w - tw) / 2 + tw,
        bottom: s(scale, 8 + 30 * lines),
    }
}

unsafe fn on_click(hwnd: HWND, x: i32, y: i32) {
    let (snap, edit) = SHARED.with(|cell| {
        let borrow = cell.borrow();
        let sh = borrow.as_ref().expect("shared");
        (sh.snap.clone(), sh.edit)
    });
    let scale = snap.scale;
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut client);
    let (w, h) = (client.right, client.bottom);
    // Klik di atas toast ditelan toast, tidak tembus
    // ke tab di bawahnya.
    let toast_hit = SHARED.with(|cell| {
        cell.borrow().as_ref().and_then(|sh| sh.toast.as_ref().map(|t| toast_rect(w, scale, t)))
    });
    if let Some(tr) = toast_hit {
        if in_rect(&tr, x, y) { return; }
    }

    if y < s(scale, 40) {
        let strip = tab_strip(w, snap.tabs.len(), snap.active, scale, caption_reserve(hwnd, scale));
        for (i, r) in strip.rects.iter().enumerate() {
            if in_rect(r, x, y) {
                // Snap hanya tab terlihat; aksi memakai indeks
                // tab asli. Label grup terlipat tidak punya x,
                // kliknya membuka lipatan lewat Activate. Tab
                // sempit tidak menggambar ×, jadi seluruh
                // tabnya zona aktifkan, bukan zona tutup.
                let tab = &snap.tabs[strip.start + i];
                let real = tab.real_index;
                if r.right - r.left >= s(scale, TAB_NARROW_W)
                    && x >= r.right - s(scale, 26)
                    && !tab.pinned
                    && tab.collapsed_count.is_none()
                {
                    push_action(Action::Close(real));
                } else {
                    push_action(Action::Activate(real));
                }
                return;
            }
        }
        // Overflow membuka panel cari tab yang sudah ada:
        // daftar semua tab sejenis tab aktif, klik baris
        // mengaktifkan tab tersembunyi itu.
        if let Some(ov) = strip.overflow {
            if in_rect(&ov, x, y) {
                push_action(Action::Shortcut("tabSearch".into()));
                return;
            }
        }
        if !snap.tabs.is_empty() && in_rect(&strip.new_tab, x, y) {
            push_action(Action::NewTab);
        }
        return;
    }
    if y < s(scale, CHROME_H) {
        // Klik ikon keamanan membuka Info situs yang sama
        // dengan menu tiga titik; tanpa ikon tidak ada
        // target klik tersembunyi di bilah alamat.
        if security_icon_width(scale, &snap.security) > 0
            && in_rect(&security_icon_rect(w, scale, &snap.security), x, y)
        {
            push_action(Action::Shortcut("siteInfo".into()));
            return;
        }
        let layout = toolbar_layout(w, scale);
        let rects = layout.rects;
        for (i, r) in rects.iter().enumerate() {
            // Tombol terlipat tidak punya target klik
            // tersembunyi di bawah kolom alamat.
            if let Some(r) = r {
            if in_rect(r, x, y) {
                match i {
                    0 => push_action(Action::Back),
                    1 => push_action(Action::Forward),
                    2 => push_action(Action::Reload),
                    3 => push_action(Action::Home),
                    4 => push_action(Action::Star),
                    5 => push_action(Action::SleepOthers),
                    6 => push_action(Action::Downloads),
                    7 => {
                        // Jumlah target tutup massal persis aturan
                        // close_tab_targets: sejenis tab aktif,
                        // tersemat tidak ikut.
                        let anchor_kind = snap.tabs.get(snap.active).map(|t| t.kind.as_str());
                        let count = |right_only: bool| {
                            snap.tabs
                                .iter()
                                .enumerate()
                                .filter(|(i, t)| {
                                    *i != snap.active
                                        && (!right_only || *i > snap.active)
                                        && Some(t.kind.as_str()) == anchor_kind
                                        && !t.pinned
                                })
                                .count()
                        };
                        {
                            let active_tab = snap.tabs.get(snap.active);
                            let mut group_items: Vec<(String, String)> = Vec::new();
                            if let Some(at) = active_tab {
                                if at.groupable {
                                    group_items.push((
                                        if snap.lang_en { "New tab group\tCtrl+Shift+G".into() } else { "Buat grup tab\tCtrl+Shift+G".into() },
                                        "newGroup".into(),
                                    ));
                                    let mut seen: Vec<&str> = Vec::new();
                                    for t in snap.tabs.iter() {
                                        if let Some(g) = &t.group {
                                            if !seen.contains(&g.as_str())
                                                && at.group.as_deref() != Some(g.as_str())
                                            {
                                                seen.push(g.as_str());
                                                group_items.push((
                                                    if snap.lang_en {
                                                        format!("Move tab to {g}")
                                                    } else {
                                                        format!("Masukkan tab ke {g}")
                                                    },
                                                    format!("joinGroup:{g}"),
                                                ));
                                            }
                                        }
                                    }
                                }
                                if let Some(g) = &at.group {
                                    group_items.push((
                                        if at.collapsed_count.is_some() {
                                            if snap.lang_en {
                                                format!("Expand {g}\tCtrl+Shift+L")
                                            } else {
                                                format!("Buka lipatan {g}\tCtrl+Shift+L")
                                            }
                                        } else if snap.lang_en {
                                            format!("Collapse {g}\tCtrl+Shift+L")
                                        } else {
                                            format!("Lipat {g}\tCtrl+Shift+L")
                                        },
                                        "toggleCollapse".into(),
                                    ));
                                    group_items.push((
                                        if snap.lang_en {
                                            format!("Rename {g}")
                                        } else {
                                            format!("Ganti nama {g}")
                                        },
                                        format!("renameGroup:{g}"),
                                    ));
                                    group_items.push((
                                        if snap.lang_en {
                                            format!("Remove tab from {g}")
                                        } else {
                                            format!("Keluarkan tab dari {g}")
                                        },
                                        "leaveGroup".into(),
                                    ));
                                    group_items.push((
                                        if snap.lang_en {
                                            format!("Close all tabs in {g}")
                                        } else {
                                            format!("Tutup semua tab {g}")
                                        },
                                        "closeGroup".into(),
                                    ));
                                    group_items.push((
                                        if snap.lang_en {
                                            format!("Dissolve {g}")
                                        } else {
                                            format!("Bubarkan {g}")
                                        },
                                        "dissolveGroup".into(),
                                    ));
                                }
                            }
                            show_menu(hwnd, r.left, r.bottom, snap.lang_en, count(false), count(true), group_items, &snap.reading_add, &snap.pdf_save, &snap.screenshot_save, &snap.open_private, &snap.open_disposable, &snap.closed_group, &snap.copy_title_address, &snap.copy_clean_address, &snap.reader_menu, &snap.pip_menu, &snap.site_info_menu, &snap.qr_menu, &snap.copy_markdown_link, &snap.copy_all_markdown_links, layout.fold, snap.bookmarked, snap.downloads_active)
                        }
                    }
                    _ => {}
                }
                return;
            }
            }
        }
        return;
    }
    if snap.panel != Panel::None {
        // Tombol Tutup mode baca area kliknya 88x44 sesuai
        // lukisannya; panel lain tetap tombol × lama.
        let close_r = if snap.panel == Panel::Reader {
            reader_header_rects(w, scale, snap.reader_text_actions).3
        } else {
            RECT { left: w - s(scale, 64), top: s(scale, CHROME_H) + s(scale, 12), right: w - s(scale, 24), bottom: s(scale, CHROME_H) + s(scale, 48) }
        };
        if in_rect(&close_r, x, y) {
            push_action(Action::PanelClose);
            return;
        }
        if matches!(
            snap.panel,
            Panel::Bookmarks | Panel::Extensions | Panel::History
        ) {
            let mid = w / 2;
            let r = RECT { left: s(scale, 24), top: s(scale, CHROME_H) + s(scale, 56), right: w - s(scale, 24), bottom: s(scale, CHROME_H) + s(scale, 96) };
            if in_rect(&r, x, y) {
                match (snap.panel, x < mid) {
                    (Panel::Extensions, true) => push_action(Action::InstallExtension),
                    (Panel::Extensions, false) => push_action(Action::OpenExtensionsFolder),
                    // Tombol ekspor riwayat selebar panel:
                    // separuh mana pun klik yang sama.
                    (Panel::History, _) => push_action(Action::ExportHistory),
                    (_, true) => push_action(Action::ImportBookmarks),
                    (_, false) => push_action(Action::ExportBookmarks),
                }
                return;
            }
        }
        if snap.panel == Panel::Reader {
            // Kepala panel rect-nya sama persis dengan
            // lukisannya: tombol Salin dan Simpan teks
            // (hanya saat artikelnya ada) bekerja di main,
            // judul kiri atas balik ke atas/daftar isi.
            // Klik tombol lukisan ini tidak memindahkan
            // fokus ke mana pun, jadi sesudah menyalin
            // fokus tetap di panel yang sama (Idun).
            let (title_r, copy_r, save_r, _) =
                reader_header_rects(w, scale, snap.reader_text_actions);
            if let Some(copy_r) = copy_r {
                if in_rect(&copy_r, x, y) {
                    push_action(Action::ReaderCopyText);
                    return;
                }
            }
            if let Some(save_r) = save_r {
                if in_rect(&save_r, x, y) {
                    push_action(Action::ReaderSaveText);
                    return;
                }
            }
            if in_rect(&title_r, x, y) {
                push_action(Action::ReaderScrollTop);
                return;
            }
            // Hanya baris tautan dan daftar isi yang bisa
            // diklik, pada rect persis lukisan terakhir;
            // klik teks biasa tidak melakukan apa-apa. Main
            // yang menilai nomor barisnya: tautan navigasi
            // di tab sama, daftar isi hanya menggulir
            // panel ini.
            let row = SHARED.with(|cell| {
                cell.borrow().as_ref().and_then(|sh| {
                    sh.reader_click_rects
                        .borrow()
                        .iter()
                        .find(|(_, r)| in_rect(r, x, y))
                        .map(|(i, _)| *i)
                })
            });
            if let Some(i) = row {
                push_action(Action::PanelRow(i));
            }
            return;
        }
        if snap.panel == Panel::QrAddress {
            // Klik isi panel QR tidak navigasi dan tidak
            // melakukan apa-apa; hanya tombol tutup/Esc.
            return;
        }
        let scroll = SHARED.with(|cell| cell.borrow().as_ref().map(|sh| sh.panel_scroll).unwrap_or(0));
        let rects = panel_row_rects(w, h, snap.panel_rows.len(), scale, matches!(snap.panel, Panel::Bookmarks | Panel::Extensions | Panel::History));
        for (i, r0) in rects.iter().enumerate() {
            let r = &RECT { top: r0.top - scroll, bottom: r0.bottom - scroll, ..*r0 };
            if in_rect(r, x, y) {
                push_action(Action::PanelRow(i));
                return;
            }
        }
        return;
    }
    if snap.home_active {
        if in_rect(&search_rect(w, h, scale), x, y) {
            begin_home_search(hwnd);
            return;
        }
        let rects = shortcut_rects(w, h, scale);
        for ((_, url, _, _), r) in SHORTCUTS.iter().zip(rects.iter()) {
            if in_rect(r, x, y) {
                push_action(Action::Navigate(url.to_string()));
                return;
            }
        }
        end_home_search(hwnd);
        SetFocus(edit);
    }
}

fn ctrl_down() -> bool {
    unsafe { GetKeyState(VK_CONTROL as i32) < 0 }
}
fn shift_down() -> bool {
    unsafe { GetKeyState(VK_SHIFT as i32) < 0 }
}
fn alt_down() -> bool {
    unsafe { GetKeyState(VK_MENU as i32) < 0 }
}
fn meta_down() -> bool {
    unsafe { GetKeyState(VK_LWIN as i32) < 0 || GetKeyState(VK_RWIN as i32) < 0 }
}

fn shortcut_for(vk: u32, lparam: LPARAM) -> Option<&'static str> {
    let (ctrl, shift) = (ctrl_down(), shift_down());
    // Bit 30 lParam WM_KEYDOWN/WM_SYSKEYDOWN: keadaan
    // tombol sebelumnya, alias repeat karena tombol ditahan.
    let repeat = (lparam >> 30) & 1 == 1;
    // Alt+Left/Alt+Right mundur/maju riwayat tab aktif,
    // modifier persis Alt (Ctrl+Alt/AltGr dan Alt+Shift
    // tidak). Dipanggil dari chrome native saja; editor teks
    // menangani Alt+panah sendiri sebagai lompat kata.
    let key = match vk {
        0x25 => "arrowleft",  // VK_LEFT
        0x27 => "arrowright", // VK_RIGHT
        _ => "",
    };
    if let Some(action) = hampa::logic::history_nav_shortcut(
        key,
        alt_down(),
        ctrl,
        shift,
        meta_down(),
        false,
    ) {
        return Some(action);
    }
    if !ctrl {
        return match vk {
            0x7A => Some("fullscreen"), // F11
            0x74 => Some("reload"),     // F5
            _ => None,
        };
    }
    // Ctrl+Alt/Meta+PageUp/PageDown tidak ikut pindah tab
    // (Athena 27 Des 16.01), kombinasi itu punya sistem.
    // Ctrl+Alt/Meta+U juga bukan lihat sumber, persis Ctrl+U.
    if (vk == 0x21 || vk == 0x22 || vk == 0x55) && (alt_down() || meta_down()) {
        return None;
    }
    // Ctrl+T/W/L polos persis tanpa Alt/Meta dan tanpa
    // repeat, sama seperti shortcut JS halaman: AltGr
    // terbaca Ctrl+Alt (karakter khusus), menahan tombol
    // tidak membuka/menutup tab beruntun. Ctrl+Shift+T/L
    // (buka lagi/lipat grup) tidak berubah.
    if matches!(vk, 0x54 | 0x57 | 0x4C) && !shift && (alt_down() || meta_down() || repeat) {
        return None;
    }
    // Ctrl+Shift+A cari tab: tanpa Alt/Meta/repeat, tahan
    // tombol tidak mengosongkan kueri beruntun.
    if vk == 0x41 && shift && (alt_down() || meta_down() || repeat) {
        return None;
    }
    match (vk, shift) {
        (0x21, false) => Some("cyclePrev"), // Ctrl+PageUp
        (0x22, false) => Some("cycle"),     // Ctrl+PageDown
        (0x41, true) => Some("tabSearch"), // Ctrl+Shift+A
        (0x45, true) => Some("newSekaliPakai"),
        (0x4E, true) => Some("newPriv"),
        (0x54, true) => Some("reopen"),
        (0x4F, true) => Some("bookmarks"),
        (0x43, true) => Some("copyAddress"), // Ctrl+Shift+C
        (0x56, true) => Some("pasteGo"),     // Ctrl+Shift+V
        (0x55, false) => Some("viewSource"), // Ctrl+U
        (0x4B, true) => Some("duplicate"),
        (0x50, true) => Some("pin"),
        (0x47, true) => Some("newGroup"),
        (0x4C, true) => Some("toggleCollapse"),
        (0x21, true) => Some("moveLeft"), // VK_PRIOR PageUp
        (0x22, true) => Some("moveRight"), // VK_NEXT PageDown
        (0x54, false) => Some("new"),
        (0x57, false) => Some("close"),
        (0x09, false) => Some("cycle"),
        (0x09, true) => Some("cyclePrev"),
        (0x4C, false) => Some("addr"),
        (0x44, true) => Some("bookmarkAll"),
        (0x44, false) => Some("bookmark"),
        (0x48, false) => Some("history"),
        (0x4A, false) => Some("downloads"),
        (0x46, false) => Some("find"),
        (0x50, false) => Some("print"),
        (0x4D, false) => Some("mute"),
        (0x52, false) => Some("reload"),     // Ctrl+R
        (0x52, true) => Some("hardReload"),  // Ctrl+Shift+R
        (0x74, false) => Some("hardReload"), // Ctrl+F5
        // Ctrl+1..9 lompat tab (VK '1'..'9'), tanpa Shift supaya
        // Ctrl+Shift+angka layout keyboard tidak ikut lompat.
        (0x31, false) => Some("jump1"),
        (0x32, false) => Some("jump2"),
        (0x33, false) => Some("jump3"),
        (0x34, false) => Some("jump4"),
        (0x35, false) => Some("jump5"),
        (0x36, false) => Some("jump6"),
        (0x37, false) => Some("jump7"),
        (0x38, false) => Some("jump8"),
        (0x39, false) => Some("jump9"),
        // Numpad Ctrl+Num1..9 sama dengan baris atas (Freya).
        (0x61, false) => Some("jump1"),
        (0x62, false) => Some("jump2"),
        (0x63, false) => Some("jump3"),
        (0x64, false) => Some("jump4"),
        (0x65, false) => Some("jump5"),
        (0x66, false) => Some("jump6"),
        (0x67, false) => Some("jump7"),
        (0x68, false) => Some("jump8"),
        (0x69, false) => Some("jump9"),
        _ => None,
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let old = SHARED.with(|cell| cell.borrow().as_ref().map(|sh| sh.old_proc).unwrap_or(0));
    match msg {
        WM_DRAWITEM => {
            // Baris daftar saran owner-draw; helper hanya
            // menggambar bila hwndItem memang daftar saran.
            draw_suggestion_item(lparam as *const DRAWITEMSTRUCT);
            1
        }
        WM_NCCALCSIZE => {
            // Client area naik menutupi caption: strip tab
            // jadi baris teratas jendela, tombol window
            // digambar di baris yang sama. Sisi dan bawah
            // tetap inset frame bawaan (bayangan/resize
            // DWM utuh). Maksimal: atas diturunkan setebal
            // frame supaya strip tidak keluar layar.
            if old == 0 || !has_caption(hwnd) {
                return CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam);
            }
            let scale = SHARED.with(|cell| {
                cell.borrow().as_ref().map(|sh| sh.snap.scale).unwrap_or(1.0)
            });
            if wparam != 0 {
                let params = &mut *(lparam as *mut NCCALCSIZE_PARAMS);
                let win_top = params.rgrc[0].top;
                let ret = CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam);
                let params = &mut *(lparam as *mut NCCALCSIZE_PARAMS);
                params.rgrc[0].top = if IsZoomed(hwnd) != 0 {
                    win_top + s(scale, 8)
                } else {
                    win_top
                };
                ret
            } else {
                let rect = &mut *(lparam as *mut RECT);
                let win_top = rect.top;
                let ret = CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam);
                let rect = &mut *(lparam as *mut RECT);
                rect.top = if IsZoomed(hwnd) != 0 {
                    win_top + s(scale, 8)
                } else {
                    win_top
                };
                ret
            }
        }
        WM_NCHITTEST => {
            // Baris caption/tab: tombol window, tab, dan
            // area seret. Di bawah baris itu urusan proc
            // lama (frame resize sisi/bawah tetap bawaan).
            let mut pt = POINT {
                x: (lparam & 0xffff) as i16 as i32,
                y: ((lparam >> 16) & 0xffff) as i16 as i32,
            };
            if !has_caption(hwnd) || ScreenToClient(hwnd, &mut pt) == 0 {
                return CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam);
            }
            let (scale, n_tabs, active) = SHARED.with(|cell| {
                cell.borrow().as_ref()
                    .map(|sh| (sh.snap.scale, sh.snap.tabs.len(), sh.snap.active))
                    .unwrap_or((1.0, 0, 0))
            });
            if pt.y < 0 || pt.y >= s(scale, CAPTION_H) {
                return CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam);
            }
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut client);
            let w = client.right;
            // Tepi atas tipis tetap buat resize vertikal.
            if IsZoomed(hwnd) == 0 && pt.y < s(scale, 4) {
                if pt.x < s(scale, 8) {
                    return HTTOPLEFT as LRESULT;
                }
                if pt.x >= w - s(scale, 8) {
                    return HTTOPRIGHT as LRESULT;
                }
                return HTTOP as LRESULT;
            }
            let hits = [HTMINBUTTON, HTMAXBUTTON, HTCLOSE];
            for (i, r) in caption_btn_rects(w, scale).iter().enumerate() {
                if in_rect(r, pt.x, pt.y) {
                    return hits[i] as LRESULT;
                }
            }
            let strip = tab_strip(w, n_tabs, active, scale, caption_reserve(hwnd, scale));
            let on_tab = strip.rects.iter().any(|r| in_rect(r, pt.x, pt.y))
                || strip.overflow.map(|r| in_rect(&r, pt.x, pt.y)).unwrap_or(false)
                || (n_tabs > 0 && in_rect(&strip.new_tab, pt.x, pt.y));
            if on_tab {
                HTCLIENT as LRESULT
            } else {
                // Ruang kosong baris tab = caption: seret
                // jendela, klik ganda maksimal/pulih.
                HTCAPTION as LRESULT
            }
        }
        WM_NCMOUSEMOVE => {
            // Hover tombol window; diteruskan ke proc lama
            // supaya snap layout Windows 11 di tombol
            // maximize tetap muncul.
            let mut pt = POINT {
                x: (lparam & 0xffff) as i16 as i32,
                y: ((lparam >> 16) & 0xffff) as i16 as i32,
            };
            ScreenToClient(hwnd, &mut pt);
            let changed = SHARED.with(|cell| {
                cell.borrow_mut().as_mut().map(|sh| {
                    let changed = sh.hover_nc != wparam as u32;
                    sh.hover_nc = wparam as u32;
                    sh.hover = (pt.x, pt.y);
                    changed
                }).unwrap_or(false)
            });
            let mut tme: TRACKMOUSEEVENT = std::mem::zeroed();
            tme.cbSize = std::mem::size_of::<TRACKMOUSEEVENT>() as u32;
            tme.dwFlags = TME_LEAVE | 0x10; // TME_NONCLIENT
            tme.hwndTrack = hwnd;
            TrackMouseEvent(&mut tme);
            if changed {
                let mut client: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut client);
                let scale = SHARED.with(|cell| {
                    cell.borrow().as_ref().map(|sh| sh.snap.scale).unwrap_or(1.0)
                });
                let strip = RECT { left: 0, top: 0, right: client.right, bottom: s(scale, CAPTION_H) };
                InvalidateRect(hwnd, &strip, 0);
            }
            CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam)
        }
        WM_NCMOUSELEAVE => {
            SHARED.with(|cell| {
                if let Some(sh) = cell.borrow_mut().as_mut() {
                    sh.hover_nc = 0;
                    sh.hover = (-1, -1);
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam)
        }
        WM_PAINT => {
            SHARED.with(|cell| {
                if let Some(sh) = cell.borrow().as_ref() {
                    paint(hwnd, sh);
                }
            });
            0
        }
        WM_TIMER => {
            if wparam == TOAST_TIMER_ID {
                SHARED.with(|cell| {
                    if let Some(sh) = cell.borrow_mut().as_mut() {
                        sh.toast = None;
                    }
                });
                KillTimer(hwnd, TOAST_TIMER_ID);
                InvalidateRect(hwnd, std::ptr::null(), 0);
                return 0;
            }
            CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam)
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEMOVE => {
            let x = (lparam & 0xffff) as i16 as i32;
            let y = ((lparam >> 16) & 0xffff) as i16 as i32;
            // Minta WM_MOUSELEAVE supaya hover tidak tertinggal
            // menyala sesudah kursor keluar jendela.
            let mut tme: TRACKMOUSEEVENT = std::mem::zeroed();
            tme.cbSize = std::mem::size_of::<TRACKMOUSEEVENT>() as u32;
            tme.dwFlags = TME_LEAVE;
            tme.hwndTrack = hwnd;
            TrackMouseEvent(&mut tme);
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut client);
            let (chrome_changed, shortcut_changed, scale) = SHARED.with(|cell| {
                cell.borrow_mut().as_mut().map(|sh| {
                    sh.hover_nc = 0;
                    let scale = sh.snap.scale;
                    let chrome = sh.hover != (x, y)
                        && (y < s(scale, CHROME_H) || sh.hover.1 < s(scale, CHROME_H));
                    // Hover shortcut beranda: repaint hanya saat
                    // kartu di bawah kursor berganti, bukan tiap
                    // piksel gerak.
                    let shortcut = if sh.snap.home_active && sh.snap.panel == Panel::None {
                        shortcut_index_at(client.right, client.bottom, scale, sh.hover.0, sh.hover.1)
                            != shortcut_index_at(client.right, client.bottom, scale, x, y)
                            || in_rect(&search_rect(client.right, client.bottom, scale), sh.hover.0, sh.hover.1)
                                != in_rect(&search_rect(client.right, client.bottom, scale), x, y)
                    } else {
                        false
                    };
                    sh.hover = (x, y);
                    (chrome, shortcut, scale)
                }).unwrap_or((false, false, 1.0))
            });
            if chrome_changed {
                // Hover hanya mengubah strip chrome; invalidate
                // penuh menimpa area WebView2 dan kursor link
                // berkedip.
                let strip = RECT {
                    left: 0,
                    top: 0,
                    right: client.right,
                    bottom: s(scale, CHROME_H),
                };
                InvalidateRect(hwnd, &strip, 0);
            }
            // Kursor tangan juga dipasang di jalur gerak ini,
            // tidak hanya menunggu WM_SETCURSOR dari sistem.
            let over_shortcut = SHARED.with(|cell| {
                cell.borrow().as_ref().map(|sh| {
                    sh.snap.home_active
                        && sh.snap.panel == Panel::None
                        && (shortcut_index_at(client.right, client.bottom, scale, x, y).is_some()
                            || in_rect(&search_rect(client.right, client.bottom, scale), x, y))
                }).unwrap_or(false)
            });
            if over_shortcut {
                SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_HAND));
            }
            if shortcut_changed {
                // Beranda native tidak ditimpa WebView2, jadi
                // invalidate area shortcut aman dan perlu:
                // sebelumnya hover di bawah chrome tidak pernah
                // repaint, kartu tidak pernah menyala.
                for r in shortcut_rects(client.right, client.bottom, scale) {
                    InvalidateRect(hwnd, &r, 0);
                }
                InvalidateRect(hwnd, &search_rect(client.right, client.bottom, scale), 0);
            }
            0
        }
        WM_MOUSELEAVE => {
            // Leave bisa datang palsu saat pesan mouse sintetis
            // masuk sementara kursor fisik di sesi lain; kalau
            // kursor masih di dalam client, hover jangan mati.
            let mut pt: POINT = std::mem::zeroed();
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut client);
            if GetCursorPos(&mut pt) != 0
                && ScreenToClient(hwnd, &mut pt) != 0
                && pt.x >= 0
                && pt.y >= 0
                && pt.x < client.right
                && pt.y < client.bottom
            {
                return 0;
            }
            SHARED.with(|cell| {
                if let Some(sh) = cell.borrow_mut().as_mut() {
                    sh.hover = (-1, -1);
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_SETCURSOR => {
            // Kursor tangan di atas shortcut beranda, panah di
            // tempat lain. Area web tidak lewat sini karena
            // WebView2 anak yang memegang kursornya sendiri.
            if (lparam & 0xffff) as u32 == HTCLIENT {
                let mut pt: POINT = std::mem::zeroed();
                if GetCursorPos(&mut pt) != 0 && ScreenToClient(hwnd, &mut pt) != 0 {
                    let mut client: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut client);
                    let over_shortcut = SHARED.with(|cell| {
                        cell.borrow().as_ref().map(|sh| {
                            sh.snap.home_active
                                && sh.snap.panel == Panel::None
                                && (shortcut_index_at(
                                    client.right,
                                    client.bottom,
                                    sh.snap.scale,
                                    pt.x,
                                    pt.y,
                                )
                                .is_some()
                                    || in_rect(
                                        &search_rect(client.right, client.bottom, sh.snap.scale),
                                        pt.x,
                                        pt.y,
                                    ))
                        }).unwrap_or(false)
                    });
                    if over_shortcut {
                        SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_HAND));
                        return 1;
                    }
                }
            }
            CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) & 0xffff) as i16 as i32;
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut client);
            SHARED.with(|cell| {
                if let Some(sh) = cell.borrow_mut().as_mut() {
                    if sh.snap.panel != Panel::None {
                        // Mode baca: gulir maksimum hasil ukur
                        // lukisan terakhir; panel daftar tetap
                        // perkiraan tinggi baris tetapnya.
                        let max = if sh.snap.panel == Panel::Reader {
                            sh.reader_scroll_max.get()
                        } else {
                            (sh.snap.panel_rows.len() as i32 * s(sh.snap.scale, 40) - (client.bottom - s(sh.snap.scale, CHROME_H + 64))).max(0)
                        };
                        sh.panel_scroll = (sh.panel_scroll - delta / 3).clamp(0, max);
                    }
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_LBUTTONDOWN => {
            // Klik di chrome/jendela utama = klik di luar
            // daftar saran: tutup dulu, baru kliknya jalan.
            hide_suggestions(true);
            let x = (lparam & 0xffff) as i16 as i32;
            let y = ((lparam >> 16) & 0xffff) as i16 as i32;
            on_click(hwnd, x, y);
            0
        }
        WM_ACTIVATE => {
            let active = (wparam & 0xffff) as u32 != WA_INACTIVE;
            SHARED.with(|cell| {
                if let Some(sh) = cell.borrow_mut().as_mut() {
                    sh.window_active = active;
                    if !active {
                        sh.hover_nc = 0;
                    }
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            if !active {
                hide_suggestions(true);
            }
            CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam)
        }
        WM_COMMAND => {
            // EN_CHANGE dari EDIT: teks berubah. Ketikan,
            // hapus, tempel, potong, dan undo semua lewat
            // sini; perubahan programatis ditekan flag, mode
            // cari/ganti nama tidak pernah menyarankan.
            let edit = SHARED.with(|cell| cell.borrow().as_ref().map(|sh| sh.edit));
            if edit == Some(lparam as HWND)
                && ((wparam >> 16) & 0xffff) as u32 == EN_CHANGE
            {
                let state = SHARED.with(|cell| {
                    cell.borrow().as_ref().map(|sh| {
                        (
                            sh.suppress_edit_change,
                            sh.find_mode || sh.rename_mode.is_some() || sh.bookmark_edit,
                            sh.list,
                            sh.snap.panel == Panel::Tabs || sh.bookmark_search || sh.history_search || sh.reading_search,
                        )
                    })
                });
                if let Some((suppress, editor_mode, list, tab_search)) = state {
                    if suppress {
                        return 0;
                    }
                    if editor_mode {
                        hide_suggestions(true);
                        return 0;
                    }
                    let text = edit_text(lparam as HWND);
                    SHARED.with(|cell| {
                        if let Some(sh) = cell.borrow_mut().as_mut() {
                            sh.edit_empty = text.is_empty();
                        }
                    });
                    if tab_search {
                        // Panel cari tab/bookmark/riwayat/daftar bacaan: ketikan
                        // menyaring daftar di main, bukan saran
                        // alamat. Daftar saran tidak pernah
                        // di-arm, kueri tidak disimpan di
                        // suggest_query, gulir panel kembali
                        // ke atas supaya hasil pertama terlihat.
                        SHARED.with(|cell| {
                            if let Some(sh) = cell.borrow_mut().as_mut() {
                                sh.suggest_query.clear();
                                sh.suggest_sel = None;
                                sh.suggest_armed = false;
                                sh.panel_scroll = 0;
                            }
                        });
                        hide_suggestions(true);
                        push_action(Action::AddressEdited(text));
                        return 0;
                    }
                    SHARED.with(|cell| {
                        if let Some(sh) = cell.borrow_mut().as_mut() {
                            sh.suggest_query = text.clone();
                            sh.suggest_sel = None;
                            sh.suggest_armed = true;
                        }
                    });
                    if !list.is_null() {
                        SendMessageW(list, LB_SETCURSEL, usize::MAX, 0);
                    }
                    push_action(Action::AddressEdited(text));
                }
                return 0;
            }
            CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam)
        }
        WM_SYSKEYDOWN => {
            // Kombinasi Alt datang sebagai WM_SYSKEYDOWN, bukan
            // WM_KEYDOWN. Hanya Alt+Left/Alt+Right yang diambil
            // (riwayat); Alt lain (Alt+F4, Alt+Space, dst)
            // diteruskan apa adanya ke proc lama.
            if let Some(action @ ("back" | "forward")) = shortcut_for(wparam as u32, lparam) {
                push_action(Action::Shortcut(action.to_string()));
                return 0;
            }
            CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam)
        }
        WM_KEYDOWN => {
            if wparam as u32 == 0x1B {
                // Esc: panel dulu, baru hentikan muatan
                // (prioritas Athena/Hoenir, diputuskan main).
                push_action(Action::Shortcut("stop".to_string()));
                return 0;
            }
            // Gulir mode baca dari keyboard saat fokus di
            // jendela utama: PageUp/PageDown, panah, Home,
            // End tanpa modifier. Ctrl+PageUp/PageDown tetap
            // pindah tab lewat shortcut_for di bawah.
            if !ctrl_down() && !alt_down() && !meta_down() {
                let langkah = match wparam as u32 {
                    0x22 => Some(400),  // PageDown
                    0x21 => Some(-400), // PageUp
                    0x28 => Some(60),   // Down
                    0x26 => Some(-60),  // Up
                    0x24 => Some(i32::MIN / 2), // Home
                    0x23 => Some(i32::MAX / 2), // End
                    _ => None,
                };
                if let Some(langkah) = langkah {
                    let digulir = SHARED.with(|cell| {
                        cell.borrow_mut().as_mut().map(|sh| {
                            if sh.snap.panel != Panel::Reader {
                                return false;
                            }
                            let max = sh.reader_scroll_max.get();
                            sh.panel_scroll = sh
                                .panel_scroll
                                .saturating_add(s(sh.snap.scale, langkah))
                                .clamp(0, max);
                            true
                        }).unwrap_or(false)
                    });
                    if digulir {
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                        return 0;
                    }
                }
            }
            if let Some(action) = shortcut_for(wparam as u32, lparam) {
                push_action(Action::Shortcut(action.to_string()));
                return 0;
            }
            CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam)
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            // Kolom alamat dan daftar saran sewarna palette;
            // baris terpilih daftar memakai warna sorot sistem.
            SHARED.with(|cell| {
                if let Some(sh) = cell.borrow().as_ref() {
                    let p = palette_theme(&sh.snap.theme);
                    SetTextColor(wparam as HDC, if sh.edit_placeholder && msg == WM_CTLCOLOREDIT { p.muted } else { p.fg });
                    SetBkColor(wparam as HDC, p.field);
                    return sh.brush_field as LRESULT;
                }
                0
            })
        }
        WM_SIZE => {
            layout_edit(hwnd);
            InvalidateRect(hwnd, std::ptr::null(), 0);
            CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam)
        }
        WM_MOVE => {
            // Jendela digeser: daftar popup ikut kolom
            // alamat, tidak tertinggal di posisi lama.
            layout_suggestions(hwnd, false);
            CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam)
        }
        _ => CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam),
    }
}

/// Seleksi EDIT dalam satuan UTF-16 (EM_GETSEL).
unsafe fn edit_selection(hwnd: HWND) -> (u32, u32) {
    let (mut sel_start, mut sel_end) = (0u32, 0u32);
    SendMessageW(
        hwnd,
        0x00B0,
        &mut sel_start as *mut u32 as WPARAM,
        &mut sel_end as *mut u32 as LPARAM,
    );
    (sel_start, sel_end)
}

unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let old = SHARED.with(|cell| cell.borrow().as_ref().map(|sh| sh.old_edit_proc).unwrap_or(0));
    // Placeholder semu: ketikan pertama menggantinya,
    // Backspace/Delete/pilih-semua/salin/potong tidak
    // pernah menyentuh teks placeholder, tempel
    // menggantinya utuh.
    let placeholder = SHARED.with(|cell| {
        cell.borrow().as_ref().map(|sh| sh.edit_placeholder).unwrap_or(false)
    });
    if placeholder {
        if msg == WM_CHAR {
            let ch = wparam as u32;
            if ch == 0x08 {
                return 0;
            }
            if ch >= 0x20 {
                clear_placeholder(hwnd);
            }
        } else if msg == WM_KEYDOWN {
            match wparam as u32 {
                0x2E => return 0, // Delete
                0x41 | 0x43 | 0x58 if ctrl_down() => return 0, // Ctrl+A/C/X
                0x56 if ctrl_down() => {
                    clear_placeholder(hwnd);
                }
                _ => {}
            }
        } else if msg == WM_PASTE {
            clear_placeholder(hwnd);
        }
    }
    if msg == WM_SYSKEYDOWN && matches!(wparam as u32, 0x25 | 0x27) {
        // Di editor teks (kolom alamat, ganti nama grup, kolom
        // cari — satu kontrol EDIT yang sama) Alt+Left/
        // Alt+Right tetap gerakan kursor per kata, bukan
        // navigasi riwayat. Modifier persis Alt; Ctrl+Alt dan
        // Alt+Shift diteruskan ke proc lama apa adanya.
        if alt_down() && !ctrl_down() && !shift_down() && !meta_down() {
            let forward = wparam as u32 == 0x27;
            let text = edit_text(hwnd);
            let chars: Vec<char> = text.chars().collect();
            let (sel_start, sel_end) = edit_selection(hwnd);
            let caret_utf16 = if forward { sel_end } else { sel_start } as usize;
            let caret = hampa::logic::char_index_for_utf16(&chars, caret_utf16);
            let target = hampa::logic::word_jump_target(&chars, caret, forward);
            let target_utf16 = hampa::logic::utf16_offset_for_char(&chars, target) as isize;
            // EM_SETSEL: seleksi diciutkan ke kursor tujuan.
            SendMessageW(hwnd, 0x00B1, target_utf16 as WPARAM, target_utf16 as LPARAM);
            return 0;
        }
    }
    if msg == WM_KILLFOCUS {
        // Fokus pindah (klik halaman/chrome, ganti tab):
        // daftar saran tutup dan tidak muncul lagi sendiri.
        // Klik saran tidak memicu ini: daftar NOACTIVATE.
        hide_suggestions(true);
        // Mode cari ikut keluar dan kolom alamat pulih ke
        // URL: klik kolom lagi lalu Enter harus navigasi,
        // bukan pencarian halaman yang menjebak.
        let restore = SHARED.with(|cell| {
            cell.borrow_mut().as_mut().and_then(|sh| {
                if sh.find_mode {
                    sh.find_mode = false;
                    sh.find_query = edit_text(hwnd);
                    Some(sh.snap.url.clone())
                } else {
                    None
                }
            })
        });
        if let Some(url) = restore {
            clear_find_cue(hwnd);
            set_edit_text(hwnd, &url);
        }
        // Fokus pindah dari form pill: EDIT pulang ke
        // kolom alamat atas, ketikan tetap di kolom itu.
        let parent = GetParent(hwnd);
        if !parent.is_null() {
            end_home_search(parent);
        }
    }
    if msg == WM_KEYDOWN && matches!(wparam as u32, 0x26 | 0x28)
        && !ctrl_down() && !alt_down() && !shift_down() && !meta_down()
    {
        // Panel cari tab: panah hanya memindah sorotan
        // hasil, fokus dan teks kueri tetap di kolom ini,
        // tab yang disorot tidak dibangunkan (Hathor/Frigg).
        let tab_search = SHARED.with(|cell| {
            cell.borrow().as_ref().map(|sh| {
                sh.snap.panel == Panel::Tabs
                    && !sh.find_mode
                    && sh.rename_mode.is_none()
                    && !sh.bookmark_edit
                    && !sh.bookmark_search
                    && !sh.history_search
                    && !sh.reading_search
            }).unwrap_or(false)
        });
        if tab_search {
            push_action(Action::TabSearchMove(wparam as u32 == 0x28));
            return 0;
        }
        // Panah atas/bawah memilih saran, memutar konsisten:
        // teks ketikan asli -> saran 1..n -> kembali ke teks
        // asli. Pratinjau URL pilihan di kolom alamat tanpa
        // memicu saran baru. Daftar tidak tampil (termasuk
        // mode cari/ganti nama): panah jatuh ke proc lama.
        let list = SHARED.with(|cell| cell.borrow().as_ref().map(|sh| sh.list));
        if let Some(list) = list {
            if !list.is_null() && IsWindowVisible(list) != 0 {
                let down = wparam as u32 == 0x28;
                let got = SHARED.with(|cell| {
                    cell.borrow_mut().as_mut().and_then(|sh| {
                        if sh.find_mode || sh.rename_mode.is_some() || sh.bookmark_edit
                            || sh.bookmark_search || sh.history_search || sh.reading_search
                            || sh.snap.suggestions.is_empty()
                        {
                            return None;
                        }
                        let n = sh.snap.suggestions.len();
                        let sel = match (sh.suggest_sel, down) {
                            (None, true) => Some(0),
                            (None, false) => Some(n - 1),
                            (Some(i), true) if i + 1 < n => Some(i + 1),
                            (Some(_), true) => None,
                            (Some(0), false) => None,
                            (Some(i), false) => Some(i - 1),
                        };
                        sh.suggest_sel = sel;
                        let preview = match sel {
                            Some(i) => sh.snap.suggestions[i].url.clone(),
                            None => sh.suggest_query.clone(),
                        };
                        Some((sel, preview))
                    })
                });
                if let Some((sel, preview)) = got {
                    SendMessageW(
                        list,
                        LB_SETCURSEL,
                        sel.map(|i| i as WPARAM).unwrap_or(usize::MAX),
                        0,
                    );
                    set_edit_text(hwnd, &preview);
                    let end = preview.encode_utf16().count() as isize;
                    SendMessageW(hwnd, 0x00B1, end as WPARAM, end as LPARAM);
                    return 0;
                }
            }
        }
    }
    if msg == WM_KEYDOWN {
        match wparam as u32 {
            0x0D => {
                // Enter di kolom cari bookmark selesai
                // mengetik: saringan tetap berlaku, panel
                // tetap terbuka, kueri tidak menavigasi.
                let bookmark_search = SHARED.with(|cell| {
                    cell.borrow().as_ref().map(|sh| sh.bookmark_search).unwrap_or(false)
                });
                if bookmark_search {
                    hide_suggestions(true);
                    push_action(Action::BookmarkSearchApply);
                    return 0;
                }
                // Enter di kolom cari riwayat selesai
                // mengetik: saringan tetap berlaku, panel
                // tetap terbuka, kueri tidak menavigasi.
                let history_search = SHARED.with(|cell| {
                    cell.borrow().as_ref().map(|sh| sh.history_search).unwrap_or(false)
                });
                if history_search {
                    hide_suggestions(true);
                    push_action(Action::HistorySearchApply);
                    return 0;
                }
                // Enter di kolom cari daftar bacaan selesai
                // mengetik: saringan kata kunci + status
                // tetap berlaku, panel tetap terbuka,
                // kueri tidak menavigasi.
                let reading_search = SHARED.with(|cell| {
                    cell.borrow().as_ref().map(|sh| sh.reading_search).unwrap_or(false)
                });
                if reading_search {
                    hide_suggestions(true);
                    push_action(Action::ReadingSearchApply);
                    return 0;
                }
                // Enter di panel cari tab lompat ke tab
                // yang disorot (awal: hasil pertama) menurut
                // id-nya dan panel tutup, tidak pernah
                // menavigasi ke teks kueri. Hasil kosong:
                // main mengabaikannya, panel tetap terbuka.
                let tab_search = SHARED.with(|cell| {
                    cell.borrow().as_ref().map(|sh| {
                        sh.snap.panel == Panel::Tabs
                            && !sh.find_mode
                            && sh.rename_mode.is_none()
                            && !sh.bookmark_edit
                            && !sh.bookmark_search
                            && !sh.history_search
                            && !sh.reading_search
                    }).unwrap_or(false)
                });
                if tab_search {
                    hide_suggestions(true);
                    push_action(Action::TabSearchEnter);
                    return 0;
                }
                // Enter dengan saran terpilih membuka saran
                // itu di tab aktif yang sama, tidak pernah
                // tab baru diam-diam. Tanpa pilihan: teks
                // ketikan seperti biasa.
                let chosen = SHARED.with(|cell| {
                    cell.borrow().as_ref().and_then(|sh| {
                        if sh.find_mode || sh.rename_mode.is_some() || sh.bookmark_edit
                            || sh.bookmark_search || sh.history_search || sh.reading_search
                        {
                            return None;
                        }
                        sh.suggest_sel
                            .and_then(|i| sh.snap.suggestions.get(i))
                            .map(|s| (sh.list, s.url.clone()))
                    })
                });
                if let Some((list, url)) = chosen {
                    if !list.is_null() && IsWindowVisible(list) != 0 {
                        hide_suggestions(true);
                        let parent = GetParent(hwnd);
                        if !parent.is_null() {
                            end_home_search(parent);
                        }
                        push_action(Action::Navigate(url));
                        return 0;
                    }
                }
                hide_suggestions(true);
                // Enter: navigasi / cari / langkah edit bookmark
                let text = if placeholder { String::new() } else { edit_text(hwnd) };
                let edit_bookmark = SHARED.with(|cell| {
                    cell.borrow().as_ref().map(|sh| sh.bookmark_edit).unwrap_or(false)
                });
                if edit_bookmark {
                    // Bendera tidak dimatikan di sini: main
                    // memuat tahap berikutnya atau menutup
                    // editor sesudah simpan/batal diputuskan.
                    push_action(Action::BookmarkEditStep(text));
                    return 0;
                }
                let (find, rename) = SHARED.with(|cell| {
                    cell.borrow_mut().as_mut().map(|sh| {
                        // Mode cari tetap hidup sesudah Enter:
                        // Enter berikutnya hasil berikut,
                        // Shift+Enter hasil sebelum, Esc keluar.
                        let f = sh.find_mode;
                        if f {
                            sh.find_query = text.clone();
                        }
                        (f, sh.rename_mode.take())
                    }).unwrap_or((false, None))
                });
                if let Some(old) = rename {
                    push_action(Action::RenameGroup(old, text));
                    // Kolom alamat kembali ke URL tab aktif.
                    let url = SHARED.with(|cell| {
                        cell.borrow().as_ref().map(|sh| sh.snap.url.clone()).unwrap_or_default()
                    });
                    set_edit_text(hwnd, &url);
                } else if find {
                    if shift_down() {
                        push_action(Action::Shortcut(format!("findprev:{text}")));
                    } else {
                        push_action(Action::Shortcut(format!("findq:{text}")));
                    }
                } else {
                    let parent = GetParent(hwnd);
                    if !parent.is_null() {
                        end_home_search(parent);
                    }
                    push_action(Action::Navigate(text));
                }
                return 0;
            }
            0x1B => {
                // Esc saat daftar saran tampil: tutup daftar
                // dan pulihkan teks ketikan asli apa adanya,
                // bukan menghentikan muatan halaman.
                let saran = SHARED.with(|cell| {
                    cell.borrow().as_ref().and_then(|sh| {
                        if sh.find_mode || sh.rename_mode.is_some() || sh.bookmark_edit
                            || sh.bookmark_search || sh.history_search || sh.reading_search
                        {
                            return None;
                        }
                        Some((sh.list, sh.suggest_query.clone()))
                    })
                });
                if let Some((list, query)) = saran {
                    if !list.is_null() && IsWindowVisible(list) != 0 {
                        hide_suggestions(true);
                        clear_find_cue(hwnd);
                        set_edit_text(hwnd, &query);
                        let end = query.encode_utf16().count() as isize;
                        SendMessageW(hwnd, 0x00B1, end as WPARAM, end as LPARAM);
                        return 0;
                    }
                }
                // Esc di form pill beranda: batal, EDIT
                // pulang ke kolom alamat atas kosong
                // ber-placeholder, fokus tetap di situ.
                let home_search = SHARED.with(|cell| {
                    cell.borrow().as_ref().map(|sh| sh.home_search).unwrap_or(false)
                });
                if home_search {
                    let parent = GetParent(hwnd);
                    if !parent.is_null() {
                        end_home_search(parent);
                    }
                    clear_placeholder(hwnd);
                    set_edit_text(hwnd, "");
                    return 0;
                }
                // Esc saat cari bookmark: keluar saringan,
                // main membersihkan kueri dan panel kembali
                // penuh; tidak ada navigasi/perubahan.
                let bookmark_search = SHARED.with(|cell| {
                    cell.borrow().as_ref().map(|sh| sh.bookmark_search).unwrap_or(false)
                });
                if bookmark_search {
                    push_action(Action::BookmarkSearchCancel);
                    return 0;
                }
                // Esc saat cari riwayat: keluar saringan,
                // main membersihkan kueri dan panel kembali
                // penuh; tidak ada navigasi/perubahan.
                let history_search = SHARED.with(|cell| {
                    cell.borrow().as_ref().map(|sh| sh.history_search).unwrap_or(false)
                });
                if history_search {
                    push_action(Action::HistorySearchCancel);
                    return 0;
                }
                // Esc saat cari daftar bacaan: keluar
                // saringan, main membersihkan kata kunci
                // dan status dan panel kembali penuh;
                // tidak ada navigasi/perubahan.
                let reading_search = SHARED.with(|cell| {
                    cell.borrow().as_ref().map(|sh| sh.reading_search).unwrap_or(false)
                });
                if reading_search {
                    push_action(Action::ReadingSearchCancel);
                    return 0;
                }
                // Esc saat edit bookmark: batal eksplisit,
                // main menutup editor dan memulihkan kolom
                // alamat; bookmark tidak diubah apa pun.
                let edit_bookmark = SHARED.with(|cell| {
                    cell.borrow().as_ref().map(|sh| sh.bookmark_edit).unwrap_or(false)
                });
                if edit_bookmark {
                    push_action(Action::BookmarkEditCancel);
                    return 0;
                }
                // Esc saat edit nama grup: batal, nama lama
                // tetap, kolom alamat kembali ke URL.
                let batal = SHARED.with(|cell| {
                    cell.borrow_mut().as_mut().map(|sh| {
                        let ada = sh.rename_mode.take().is_some() || sh.find_mode;
                        sh.find_mode = false;
                        (ada, sh.snap.url.clone())
                    }).unwrap_or((false, String::new()))
                });
                if batal.0 {
                    clear_find_cue(hwnd);
                    set_edit_text(hwnd, &batal.1);
                } else {
                    push_action(Action::Shortcut("stop".to_string()));
                }
                return 0;
            }
            _ => {
                if ctrl_down() {
                    match wparam as u32 {
                        0x41 if !shift_down() => {
                            // Ctrl+A polos; Ctrl+Shift+A jatuh
                            // ke shortcut_for (cari tab).
                            SendMessageW(hwnd, 0x00B1, 0, -1);
                            return 0;
                        }
                        _ => {
                            if let Some(action) = shortcut_for(wparam as u32, lparam) {
                                if action == "pasteGo" {
                                    // Editor fokus (kolom alamat,
                                    // ganti nama grup, kolom
                                    // cari — satu EDIT yang sama):
                                    // Ctrl+Shift+V tetap tempel
                                    // biasa (WM_PASTE), tidak
                                    // dibajak jadi tempel-dan-
                                    // jalan. Menu tetap jalan.
                                    SendMessageW(hwnd, 0x0302, 0, 0);
                                    return 0;
                                }
                                if action == "copyAddress" {
                                    // Editor fokus dengan teks
                                    // terpilih: Ctrl+Shift+C tetap
                                    // menyalin teks terpilih
                                    // (WM_COPY), tidak merebutnya
                                    // jadi salin alamat. Menu tetap
                                    // menyalin alamat.
                                    let (sel_start, sel_end) = edit_selection(hwnd);
                                    if sel_start != sel_end {
                                        SendMessageW(hwnd, 0x0301, 0, 0);
                                        return 0;
                                    }
                                }
                                // Mode editor khusus (ganti nama
                                // grup, edit bookmark, kolom cari,
                                // cari di halaman): shortcut browser
                                // ditelan supaya tidak membuang teks
                                // editor yang belum disimpan, mis.
                                // Ctrl+F saat ganti nama grup.
                                let (editor_khusus, in_find) = SHARED.with(|cell| {
                                    cell.borrow().as_ref().map(|sh| {
                                        (sh.rename_mode.is_some() || sh.bookmark_edit
                                            || sh.bookmark_search || sh.history_search
                                            || sh.reading_search, sh.find_mode)
                                    }).unwrap_or((false, false))
                                });
                                if editor_khusus && action != "addr" {
                                    return 0;
                                }
                                if in_find && action != "find" {
                                    // Shortcut browser keluar dari
                                    // mode cari persisten (Ctrl+T/W,
                                    // Ctrl+Shift+A, Ctrl+Tab...):
                                    // kueri disimpan, kolom pulih.
                                    let text = edit_text(hwnd);
                                    let url = SHARED.with(|cell| {
                                        cell.borrow_mut().as_mut().map(|sh| {
                                            sh.find_mode = false;
                                            sh.find_query = text;
                                            sh.snap.url.clone()
                                        }).unwrap_or_default()
                                    });
                                    clear_find_cue(hwnd);
                                    set_edit_text(hwnd, &url);
                                }
                                // Editor fokus (kolom alamat,
                                // ganti nama grup, kolom cari):
                                // Ctrl+U tidak direbut jadi lihat
                                // sumber, jatuh ke proc lama apa
                                // adanya. Menu tetap jalan.
                                if action != "addr" && action != "viewSource" {
                                    push_action(Action::Shortcut(action.to_string()));
                                    return 0;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam)
}

/// Indeks saran di bawah titik mouse daftar, None bila di
/// luar item. LB_ITEMFROMPOINT: kata tinggi bukan nol
/// berarti titik di luar area item.
unsafe fn suggestion_at(list: HWND, lparam: LPARAM) -> Option<usize> {
    let r = SendMessageW(list, LB_ITEMFROMPOINT, 0, lparam) as u32;
    if (r >> 16) != 0 {
        return None;
    }
    let i = (r & 0xffff) as usize;
    SHARED.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|sh| (i < sh.snap.suggestions.len()).then_some(i))
    })
}

unsafe extern "system" fn list_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let old = SHARED.with(|cell| cell.borrow().as_ref().map(|sh| sh.old_list_proc).unwrap_or(0));
    match msg {
        WM_MOUSEMOVE | WM_LBUTTONDOWN => {
            // Sorot baris di bawah mouse tanpa mengambil
            // fokus dari EDIT dan tanpa mengubah teks
            // ketikan; Enter sesudahnya membuka baris ini.
            if let Some(i) = suggestion_at(hwnd, lparam) {
                let changed = SHARED.with(|cell| {
                    cell.borrow_mut().as_mut().map(|sh| {
                        let c = sh.suggest_sel != Some(i);
                        sh.suggest_sel = Some(i);
                        c
                    }).unwrap_or(false)
                });
                if changed {
                    SendMessageW(hwnd, LB_SETCURSEL, i as WPARAM, 0);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            // Klik saran membuka di tab aktif yang sama.
            // Tekan lalu geser keluar daftar: tidak membuka.
            if let Some(i) = suggestion_at(hwnd, lparam) {
                let url = SHARED.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .and_then(|sh| sh.snap.suggestions.get(i).map(|s| s.url.clone()))
                });
                if let Some(url) = url {
                    hide_suggestions(true);
                    push_action(Action::Navigate(url));
                }
            }
            0
        }
        WM_MOUSEWHEEL => 0,
        _ => CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam),
    }
}

unsafe fn layout_edit(hwnd: HWND) {
    // Ambil nilai dulu, lepas borrow: MoveWindow memicu pesan
    // reentrant ke edit_proc/wnd_proc yang ikut meminjam SHARED.
    let got = SHARED.with(|cell| {
        cell.borrow().as_ref().map(|sh| {
            (
                sh.edit,
                sh.snap.scale,
                sh.snap.address_warning.clone(),
                sh.snap.security.clone(),
                sh.home_search && sh.snap.home_active && sh.snap.panel == Panel::None,
            )
        })
    });
    if let Some((edit, scale, warning, security, home_search)) = got {
        let mut client: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut client);
        let r = if home_search {
            // EDIT tinggal di dalam pill, sesudah ikon
            // kaca pembesar lukisan, tinggi teks di tengah.
            let sr = search_rect(client.right, client.bottom, scale);
            let eh = s(scale, 24);
            RECT {
                left: sr.left + s(scale, 48),
                top: (sr.top + sr.bottom - eh) / 2,
                right: sr.right - s(scale, 16),
                bottom: (sr.top + sr.bottom + eh) / 2,
            }
        } else {
            edit_rect(client.right, scale, &warning, &security)
        };
        // Lebar persis rect-nya: lantai 40px lama membuat
        // kolom alamat menimpa tombol menu di jendela
        // sangat sempit, padahal rect sudah dijamin tidak
        // tumpang tindih oleh lipatan toolbar.
        MoveWindow(edit, r.left, r.top, (r.right - r.left).max(1), r.bottom - r.top, 1);
        // Daftar saran yang lagi tampil ikut kolom alamat
        // saat jendela berubah ukuran.
        layout_suggestions(hwnd, false);
    }
}

/// Pasang ikon Hampa ke jendela (taskbar, Alt-Tab, caption).
/// Ikon diambil dari resource exe sendiri (ditanam build.rs
/// dari assets/hampa.ico), jadi satu sumber buat Explorer,
/// shortcut, dan jendela. Gagal diam: jendela tetap jalan,
/// Windows jatuh ke ikon exe.
pub fn set_window_icon(hwnd_isize: isize) {
    use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
    use windows_sys::Win32::UI::Shell::ExtractIconExW;
    unsafe {
        let hwnd = hwnd_isize as HWND;
        let mut path = [0u16; 1024];
        let len = GetModuleFileNameW(std::ptr::null_mut(), path.as_mut_ptr(), path.len() as u32);
        if len == 0 || len as usize >= path.len() {
            return;
        }
        let mut big: HICON = std::ptr::null_mut();
        let mut small: HICON = std::ptr::null_mut();
        let got = ExtractIconExW(path.as_ptr(), 0, &mut big, &mut small, 1);
        if got == 0 {
            return;
        }
        // WM_SETICON: kepemilikan ikon pindah ke jendela,
        // jangan DestroyIcon sesudahnya.
        if !big.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, big as LPARAM);
        }
        if !small.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, small as LPARAM);
        }
    }
}

/// Pasang UI native ke jendela tao. wake dipanggil tiap aksi masuk.
pub fn install(hwnd_isize: isize, scale: f64, wake: Box<dyn Fn()>) {
    unsafe {
        let hwnd = hwnd_isize as HWND;
        let font = CreateFontW(
            -s(scale, 14), 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 5, 0,
            wide("Segoe UI").as_ptr(),
        );
        let font_logo = CreateFontW(
            -s(scale, 54), 0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 5, 0,
            wide("Segoe UI").as_ptr(),
        );
        let font_reader = CreateFontW(
            -s(scale, 18), 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 5, 0,
            wide("Segoe UI").as_ptr(),
        );
        let font_reader_title = CreateFontW(
            -s(scale, 30), 0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 5, 0,
            wide("Segoe UI").as_ptr(),
        );
        // CreateFontW: parameter sesudah italic adalah
        // underline; tautan mode baca 18px bergaris bawah.
        let font_reader_link = CreateFontW(
            -s(scale, 18), 0, 0, 0, 400, 0, 1, 0, 0, 0, 0, 5, 0,
            wide("Segoe UI").as_ptr(),
        );
        // Istilah daftar definisi 18px tebal (700).
        let font_reader_bold = CreateFontW(
            -s(scale, 18), 0, 0, 0, 700, 0, 0, 0, 0, 0, 0, 5, 0,
            wide("Segoe UI").as_ptr(),
        );
        let mut client: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut client);
        let r = edit_rect(client.right, scale, "", "none");
        let edit = CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            wide("").as_ptr(),
            WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32,
            r.left,
            r.top,
            (r.right - r.left).max(40),
            r.bottom - r.top,
            hwnd,
            0 as _,
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        SendMessageW(edit, WM_SETFONT, font as WPARAM, 1);
        let old_edit_proc = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize);
        // Daftar saran alamat: LISTBOX popup dibuat sekali,
        // tersembunyi, tanpa aktivasi supaya fokus tetap di
        // EDIT saat daftar tampil/diklik. Bukan proses atau
        // renderer baru, cuma satu kontrol native.
        let list = CreateWindowExW(
            WS_EX_NOACTIVATE,
            wide("LISTBOX").as_ptr(),
            wide("").as_ptr(),
            WS_POPUP | WS_BORDER | LBS_NOTIFY as u32 | LBS_NOINTEGRALHEIGHT as u32
                | LBS_OWNERDRAWFIXED as u32 | LBS_HASSTRINGS as u32,
            0,
            0,
            10,
            10,
            hwnd,
            0 as _,
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        SendMessageW(list, WM_SETFONT, font as WPARAM, 1);
        SendMessageW(list, LB_SETITEMHEIGHT, 0, s(scale, 28) as LPARAM);
        let old_list_proc = SetWindowLongPtrW(list, GWLP_WNDPROC, list_proc as *const () as isize);
        let old_proc = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, wnd_proc as *const () as isize);
        SHARED.with(|cell| {
            *cell.borrow_mut() = Some(Shared {
                snap: Snap { scale, ..Default::default() },
                actions: Vec::new(),
                wake: Some(wake),
                edit,
                old_proc,
                old_edit_proc,
                list,
                old_list_proc,
                suggest_sel: None,
                suggest_query: String::new(),
                suggest_armed: false,
                suppress_edit_change: false,
                font,
                font_logo,
                font_reader,
                font_reader_title,
                brush_field: CreateSolidBrush(palette_theme("malam").field),
                find_mode: false,
                home_search: false,
                edit_placeholder: false,
                edit_empty: true,
                find_query: String::new(),
                reader_scroll_max: std::cell::Cell::new(0),
                reader_click_rects: RefCell::new(Vec::new()),
                reader_row_tops: RefCell::new(Vec::new()),
                font_reader_link,
                font_reader_bold,
                rename_mode: None,
                bookmark_edit: false,
                bookmark_search: false,
                history_search: false,
                reading_search: false,
                panel_scroll: 0,
                hover: (-1, -1),
                hover_nc: 0,
                window_active: true,
                toast: None,
                paint_cache: std::cell::Cell::new((0, 0, 0, 0)),
                wallpaper_cache: RefCell::new(None),
                shortcut_icon_cache: RefCell::new(None),
            });
        });
        // Terapkan perluasan client ke caption sekarang;
        // tanpa ini WM_NCCALCSIZE baru jalan saat resize.
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );
        SetFocus(edit);
    }
}


fn instance_slug(profile: &str) -> String {
    profile.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect()
}

thread_local! {
    static INSTANCE_MUTEX: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

/// Single-instance per profil: true = instans pertama
/// (mutex dipegang sampai proses berakhir, OS melepas
/// saat crash). Profil lain tetap boleh jalan.
pub fn acquire_single_instance(profile: &str) -> bool {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::Threading::CreateMutexW;
    unsafe {
        let name = wide(&format!("Local\\Hampa-{}", instance_slug(profile)));
        let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if handle.is_null() {
            return true; // gagal buat mutex jangan blokir launch
        }
        INSTANCE_MUTEX.with(|c| c.set(handle as isize));
        GetLastError() != 183 // ERROR_ALREADY_EXISTS
    }
}

const COPYDATA_MAGIC: usize = 0x4841_4D50;

unsafe extern "system" fn single_instance_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_COPYDATA {
        let cds = &*(lparam as *const COPYDATASTRUCT);
        if cds.dwData == COPYDATA_MAGIC && cds.cbData <= 8192 && !cds.lpData.is_null() {
            let bytes = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
            if let Ok(url) = std::str::from_utf8(bytes) {
                push_action(Action::OpenExternal(url.to_string()));
                return 1;
            }
        }
        return 0;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Jendela pesan tersembunyi penerima URL instans kedua.
pub fn install_single_instance_window(profile: &str) {
    unsafe {
        let class = wide(&format!("HampaSingle-{}", instance_slug(profile)));
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(single_instance_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: GetModuleHandleW(std::ptr::null()),
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        CreateWindowExW(
            0, class.as_ptr(), wide("Hampa").as_ptr(), 0, 0, 0, 0, 0,
            HWND_MESSAGE, std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()), std::ptr::null(),
        );
    }
}

/// Teruskan URL (atau kosong = fokus saja) ke instans
/// pertama; retry sebentar buat jendela mutex-sudah-
/// diambil tapi jendela pesan belum dibuat.
pub fn forward_to_existing(profile: &str, url: &str) -> bool {
    unsafe {
        let class = wide(&format!("HampaSingle-{}", instance_slug(profile)));
        for _ in 0..20 {
            let hwnd = FindWindowW(class.as_ptr(), std::ptr::null());
            if !hwnd.is_null() {
                let cds = COPYDATASTRUCT {
                    dwData: COPYDATA_MAGIC,
                    cbData: url.len() as u32,
                    lpData: url.as_ptr() as *mut core::ffi::c_void,
                };
                return SendMessageW(hwnd, WM_COPYDATA, 0, &cds as *const _ as LPARAM) == 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        false
    }
}

pub fn bring_to_front(hwnd_isize: isize) {
    unsafe {
        let hwnd = hwnd_isize as HWND;
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
}

pub fn take_actions() -> Vec<Action> {
    SHARED.with(|cell| {
        cell.borrow_mut()
            .as_mut()
            .map(|sh| std::mem::take(&mut sh.actions))
            .unwrap_or_default()
    })
}

/// Perbarui snapshot + gambar ulang. Teks alamat tidak ditimpa
/// selama pengguna sedang mengetik di kolom alamat.
pub fn sync(hwnd_isize: isize, snap: Snap) {
    unsafe {
        // Transisi panel/beranda ke halaman tetap invalidate
        // penuh sekali supaya lukisan panel lama terhapus.
        let was_full = SHARED.with(|cell| {
            cell.borrow()
                .as_ref()
                .map(|sh| sh.snap.panel != Panel::None || sh.snap.home_active)
                .unwrap_or(true)
        });
        let chrome_only = !was_full
            && hampa::logic::chrome_only_invalidate(
                snap.panel != Panel::None,
                snap.home_active,
            );
        let snap_scale = snap.scale;
        let hwnd = hwnd_isize as HWND;
        let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetClientRect(hwnd, &mut client);
        let client_h = client.bottom - client.top;
        // Borrow dilepas sebelum panggilan Win32 apa pun:
        // SetWindowText memicu edit_proc secara reentrant.
        let got = SHARED.with(|cell| {
            let mut borrow = cell.borrow_mut();
            borrow.as_mut().map(|sh| {
                let dark_changed = sh.snap.dark != snap.dark || sh.snap.theme != snap.theme;
                let editing_rename = sh.rename_mode.is_some()
                    || sh.bookmark_edit
                    || sh.bookmark_search
                    || sh.history_search
                    || sh.reading_search;
                // Ganti panel: gulir kembali ke atas, baris
                // pertama panel baru tidak tersembunyi sisa
                // gulir panel lama. Keluar dari panel cari
                // tab: kolom alamat dipulihkan ke URL tab
                // aktif walau fokus masih di kolom itu,
                // kueri saring tidak tertinggal sebagai
                // alamat; mode cari/ganti nama yang baru
                // dimulai dari panel itu tidak ditimpa.
                let panel_changed = sh.snap.panel != snap.panel;
                let leaving_bookmark_search = sh.bookmark_search
                    && sh.snap.panel == Panel::Bookmarks
                    && snap.panel != Panel::Bookmarks;
                if leaving_bookmark_search {
                    sh.bookmark_search = false;
                }
                let leaving_history_search = sh.history_search
                    && sh.snap.panel == Panel::History
                    && snap.panel != Panel::History;
                if leaving_history_search {
                    sh.history_search = false;
                }
                let leaving_reading_search = sh.reading_search
                    && sh.snap.panel == Panel::ReadingList
                    && snap.panel != Panel::ReadingList;
                if leaving_reading_search {
                    sh.reading_search = false;
                }
                let restore_addr = ((sh.snap.panel == Panel::Tabs
                    && snap.panel != Panel::Tabs)
                    || leaving_bookmark_search
                    || leaving_history_search
                    || leaving_reading_search)
                    && !sh.find_mode
                    && sh.rename_mode.is_none()
                    && !sh.bookmark_edit;
                if panel_changed {
                    sh.panel_scroll = 0;
                }
                // Sorotan panah panel cari tab selalu
                // terlihat: gulir seperlunya saja mengikuti
                // baris tersorot (geometri panel_row_rects
                // tanpa baris tombol: atas CHROME_H+64,
                // tinggi baris 40, semua diskalakan). Hanya
                // saat baris sorotan berubah, supaya gulir
                // roda mouse tidak dilawan sync berikutnya.
                if snap.panel == Panel::Tabs
                    && (panel_changed
                        || sh.snap.panel_highlight != snap.panel_highlight)
                {
                    if let Some(row) = snap.panel_highlight {
                        let scale = snap.scale;
                        let top = s(scale, CHROME_H) + s(scale, 64) + row as i32 * s(scale, 40);
                        let bottom = top + s(scale, 40);
                        let view_top = s(scale, CHROME_H) + s(scale, 64);
                        if top - sh.panel_scroll < view_top {
                            sh.panel_scroll = top - view_top;
                        } else if bottom - sh.panel_scroll > client_h {
                            sh.panel_scroll = bottom - client_h;
                        }
                        sh.panel_scroll = sh.panel_scroll.max(0);
                    }
                }
                // Panel terbuka juga menutup daftar dan
                // mematikannya, tidak muncul lagi saat panel
                // ditutup tanpa mengetik ulang.
                let editor_mode =
                    editing_rename || sh.find_mode || snap.panel != Panel::None;
                // editing_rename di atas sudah mencakup editor
                // bookmark: teksnya tidak ditimpa URL tab dan
                // saran tidak pernah tampil selama edit.
                // Ganti tab aktif: teks bilah alamat wajib
                // mengikuti tab baru. Tab baru/beranda
                // memfokuskan kolom alamat sebelum sync ini,
                // jadi fokus bukan bukti mengetik; tanpa ini
                // URL tab sebelumnya tertinggal di beranda.
                // Mode cari halaman tab lama ikut batal.
                let tab_changed = sh.snap.active_id != snap.active_id
                    || (sh.snap.url != snap.url && !sh.suggest_armed);
                if !snap.home_active || snap.panel != Panel::None || tab_changed {
                    sh.home_search = false;
                }
                if tab_changed && !editing_rename {
                    sh.find_mode = false;
                    sh.suggest_armed = false;
                    sh.suggest_sel = None;
                    sh.suggest_query.clear();
                }
                let suggestions_changed = sh.snap.suggestions != snap.suggestions;
                if suggestions_changed {
                    // Hasil ketikan baru: pilihan lama batal,
                    // teks ketikan asli tetap suggest_query.
                    sh.suggest_sel = None;
                }
                sh.snap = snap;
                if dark_changed {
                    DeleteObject(sh.brush_field as _);
                    sh.brush_field = CreateSolidBrush(palette_theme(&sh.snap.theme).field);
                }
                (
                    sh.edit,
                    sh.list,
                    sh.snap.url.clone(),
                    editing_rename,
                    editor_mode,
                    suggestions_changed,
                    sh.snap.suggestions.clone(),
                    sh.suggest_armed,
                    dark_changed,
                    restore_addr,
                    sh.snap.lang_en,
                    tab_changed,
                    sh.home_search,
                    sh.snap.home_active,
                    sh.find_mode,
                    sh.edit_placeholder,
                )
            })
        });
        if let Some((edit, list, url, editing_rename, editor_mode, changed, suggestions, armed, dark_changed, restore_addr, en, tab_changed, home_search, home_active, find_mode, was_placeholder)) = got {
            if dark_changed && !list.is_null() && IsWindowVisible(list) != 0 {
                InvalidateRect(list, std::ptr::null(), 1);
            }
            if (!editing_rename || restore_addr)
                && !home_search
                && !(was_placeholder && home_active && !editor_mode)
                && hampa::logic::sync_address_text(
                    tab_changed,
                    GetFocus() == edit,
                    restore_addr,
                )
                && edit_text(edit) != url
            {
                clear_find_cue(edit);
                set_edit_text(edit, &url);
            }
            // Placeholder semu: pill aktif kosong atau
            // kolom alamat tab beranda kosong, seperti
            // tab baru browser lain. Mode cari/editor
            // tidak pernah ditimpa placeholder.
            let placeholder_text = if home_search {
                Some(if en { "Search the web" } else { "Cari di web" })
            } else if home_active && !editor_mode {
                Some(if en { "Search the web or type an address" } else { "Cari di web atau ketik alamat" })
            } else {
                None
            };
            let (is_placeholder, is_empty) = SHARED.with(|cell| {
                cell.borrow().as_ref().map(|sh| (sh.edit_placeholder, sh.edit_empty)).unwrap_or((false, true))
            });
            match placeholder_text {
                Some(ph) if is_placeholder || is_empty => {
                    if edit_text(edit) != ph {
                        set_edit_text(edit, ph);
                        SendMessageW(edit, 0x00B1, 0, 0);
                    }
                    SHARED.with(|cell| {
                        if let Some(sh) = cell.borrow_mut().as_mut() {
                            sh.edit_placeholder = true;
                        }
                    });
                }
                Some(_) => {}
                None => {
                    if is_placeholder {
                        SHARED.with(|cell| {
                            if let Some(sh) = cell.borrow_mut().as_mut() {
                                sh.edit_placeholder = false;
                            }
                        });
                        if edit_text(edit) != url && !editor_mode && !find_mode {
                            set_edit_text(edit, &url);
                        }
                    }
                    if !find_mode && !editor_mode {
                        clear_find_cue(edit);
                    }
                }
            }
            if changed && !list.is_null() {
                SendMessageW(list, LB_RESETCONTENT, 0, 0);
                for suggestion in &suggestions {
                    let label = suggestion_label(
                        &suggestion.title,
                        &suggestion.display_url,
                        suggestion.bookmarked,
                        suggestion.real_host.as_deref(),
                        en,
                    );
                    SendMessageW(list, LB_ADDSTRING, 0, wide(&label).as_ptr() as LPARAM);
                }
                SendMessageW(list, LB_SETCURSEL, usize::MAX, 0);
            }
            layout_edit(hwnd);
            // Daftar hanya tampil sesudah pengguna mengetik,
            // selama fokus di kolom alamat, dan tidak pernah
            // di mode cari/ganti nama. Main sudah mengosongkan
            // saran di tab privat/sekali pakai.
            let focused = GetFocus() == edit;
            if armed && focused && !editor_mode && !suggestions.is_empty() {
                layout_suggestions(hwnd, true);
            } else {
                hide_suggestions(editor_mode || !focused);
            }
        } else {
            layout_edit(hwnd);
        }
        if chrome_only {
            // Halaman WebView2 tampil: tick 1 detik hanya
            // melukis ulang strip chrome (tab bar, bilah
            // alamat, meter RAM, toast). Invalidate penuh
            // menimpa area konten dan kursor tangan di atas
            // link berkedip jadi panah tiap tick.
            let strip = RECT {
                left: 0,
                top: 0,
                right: client.right,
                bottom: s(snap_scale, CHROME_H),
            };
            InvalidateRect(hwnd, &strip, 0);
        } else {
            InvalidateRect(hwnd, std::ptr::null(), 0);
        }
    }
}

/// Fokus ke jendela utama (panel mode baca): tombol gulir
/// dan Esc ditangani wnd_proc, bukan menggulir halaman
/// yang sedang tertutup panel. Nol proses/renderer baru.
pub fn focus_main(hwnd_isize: isize) {
    unsafe {
        SetFocus(hwnd_isize as HWND);
    }
}

/// Gulir panel mode baca ke baris `row` (klik daftar isi):
/// panel_scroll diubah ke posisi y baris itu hasil ukur
/// lukisan terakhir, heading berhenti sedikit di bawah
/// tepi atas isi (Uzume) dan tidak pernah melewati gulir
/// maksimum, jadi heading terakhir berhenti di gulir
/// maksimum tanpa overscroll paksa (Hodr). Hanya gulir
/// panel native yang sama: tanpa navigasi, URL/fragment,
/// riwayat, atau proses/renderer baru. Baris di luar peta
/// lukisan terakhir atau panel bukan mode baca: diam,
/// mengembalikan false.
pub fn scroll_reader_to_row(hwnd_isize: isize, row: usize) -> bool {
    let digulir = SHARED.with(|cell| {
        cell.borrow_mut().as_mut().is_some_and(|sh| {
            if sh.snap.panel != Panel::Reader {
                return false;
            }
            let Some(top) = sh.reader_row_tops.borrow().get(row).copied() else {
                return false;
            };
            let max = sh.reader_scroll_max.get();
            sh.panel_scroll = (top - s(sh.snap.scale, 12)).clamp(0, max);
            true
        })
    });
    if digulir {
        unsafe {
            InvalidateRect(hwnd_isize as HWND, std::ptr::null(), 0);
        }
    }
    digulir
}

unsafe fn clear_find_cue(edit: HWND) {
    SendMessageW(edit, 0x1501, 1, wide("").as_ptr() as LPARAM);
}

/// Buang placeholder semu sebelum ketikan/tempelan
/// masuk; true bila placeholder memang lagi tampil.
unsafe fn clear_placeholder(edit: HWND) -> bool {
    let was = SHARED.with(|cell| {
        cell.borrow_mut().as_mut().map(|sh| {
            let was = sh.edit_placeholder;
            sh.edit_placeholder = false;
            was
        }).unwrap_or(false)
    });
    if was {
        set_edit_text(edit, "");
    }
    was
}


/// Buka form pill beranda: EDIT asli pindah masuk pill,
/// teks dikosongkan, cue "Cari di web". Sudah aktif:
/// klik ikon kaca pembesar hanya memfokuskan lagi,
/// ketikan yang sudah ada tidak dibuang.
unsafe fn begin_home_search(hwnd: HWND) {
    let got = SHARED.with(|cell| {
        cell.borrow_mut().as_mut().map(|sh| {
            let already = sh.home_search;
            sh.home_search = true;
            sh.find_mode = false;
            (sh.edit, already, sh.snap.lang_en)
        })
    });
    if let Some((edit, already, en)) = got {
        if !already {
            SHARED.with(|cell| {
                if let Some(sh) = cell.borrow_mut().as_mut() {
                    sh.edit_placeholder = true;
                }
            });
            set_edit_text(edit, if en { "Search the web" } else { "Cari di web" });
            SendMessageW(edit, 0x00B1, 0, 0);
        }
        layout_edit(hwnd);
        SetFocus(edit);
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

/// Tutup form pill: EDIT kembali ke kolom alamat atas.
/// Teks tidak disentuh di sini; pemanggil yang membatalkan
/// (Esc/klik luar) mengosongkannya, Enter membiarkan
/// navigasi yang menggantinya lewat sync.
unsafe fn end_home_search(hwnd: HWND) {
    let was = SHARED.with(|cell| {
        cell.borrow_mut().as_mut().map(|sh| {
            let was = sh.home_search;
            sh.home_search = false;
            was
        }).unwrap_or(false)
    });
    if was {
        layout_edit(hwnd);
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

pub fn focus_addr(select: bool) {
    unsafe {
        // Ctrl+L/fokus alamat selalu kolom atas, bukan pill.
        let parent = SHARED.with(|cell| {
            cell.borrow().as_ref().map(|sh| GetParent(sh.edit))
        });
        if let Some(parent) = parent {
            if !parent.is_null() {
                end_home_search(parent);
            }
        }
        // Ctrl+L keluar dari mode cari dulu: ketikan alamat
        // tidak boleh terbajak jadi pencarian.
        let (edit, restore) = SHARED.with(|cell| {
            cell.borrow_mut().as_mut().map(|sh| {
                let restore = if sh.find_mode {
                    sh.find_mode = false;
                    Some(sh.snap.url.clone())
                } else {
                    None
                };
                (Some(sh.edit), restore)
            }).unwrap_or((None, None))
        });
        if let Some(edit) = edit {
            if let Some(url) = restore {
                clear_find_cue(edit);
                set_edit_text(edit, &url);
            }
            SetFocus(edit);
            let placeholder = SHARED.with(|cell| {
                cell.borrow().as_ref().map(|sh| sh.edit_placeholder).unwrap_or(false)
            });
            if select && !placeholder {
                SendMessageW(edit, 0x00B1, 0, -1);
            } else if placeholder {
                SendMessageW(edit, 0x00B1, 0, 0);
            }
        }
    }
}

/// Buka panel cari tab: bilah alamat dikosongkan jadi kolom
/// saring dan difokuskan, saran alamat dimatikan, mode cari
/// halaman/ganti nama yang lagi jalan dibatalkan supaya
/// ketikan benar-benar menyaring tab. Kueri lama tidak
/// pernah dibawa masuk. Nol proses/renderer baru.
pub fn begin_tab_search() {
    let edit = SHARED.with(|cell| {
        let mut borrow = cell.borrow_mut();
        borrow.as_mut().map(|sh| {
            sh.find_mode = false;
            sh.home_search = false;
            sh.rename_mode = None;
            sh.bookmark_edit = false;
            sh.bookmark_search = false;
            sh.history_search = false;
            sh.reading_search = false;
            sh.suggest_query.clear();
            sh.suggest_sel = None;
            sh.suggest_armed = false;
            sh.panel_scroll = 0;
            sh.edit
        })
    });
    if let Some(edit) = edit {
        unsafe {
            hide_suggestions(true);
            clear_find_cue(edit);
            set_edit_text(edit, "");
            SetFocus(edit);
        }
    }
}

pub fn set_find_mode() {
    let (edit, query, lang_en) = SHARED.with(|cell| {
        let mut borrow = cell.borrow_mut();
        borrow.as_mut().map(|sh| {
            sh.find_mode = true;
            sh.home_search = false;
            sh.rename_mode = None;
            sh.bookmark_edit = false;
            sh.bookmark_search = false;
            sh.history_search = false;
            sh.reading_search = false;
            (sh.edit, sh.find_query.clone(), sh.snap.lang_en)
        }).unwrap_or((std::ptr::null_mut(), String::new(), false))
    });
    if !edit.is_null() {
        unsafe {
            // Mode cari: saran alamat tidak tampil. Kueri
            // terakhir diisi lagi dan terseleksi, cue banner
            // menandai mode ini bukan kolom alamat.
            hide_suggestions(true);
            let cue = if lang_en { "Find in page\u{2026}" } else { "Cari di halaman\u{2026}" };
            SendMessageW(edit, 0x1501, 1, wide(cue).as_ptr() as LPARAM);
            set_edit_text(edit, &query);
            SetFocus(edit);
            SendMessageW(edit, 0x00B1, 0, -1);
        }
    }
}


/// Mulai edit nama grup di kolom alamat: nama lama terisi dan
/// terseleksi, Enter menerapkan lewat Action::RenameGroup,
/// Esc membatalkan. Nol proses/renderer baru.
pub fn set_rename_mode(old: &str) {
    let edit = SHARED.with(|cell| {
        let mut borrow = cell.borrow_mut();
        borrow.as_mut().map(|sh| {
            sh.rename_mode = Some(old.to_string());
            sh.find_mode = false;
            sh.home_search = false;
            sh.bookmark_edit = false;
            sh.bookmark_search = false;
            sh.history_search = false;
            sh.reading_search = false;
            sh.edit
        })
    });
    if let Some(edit) = edit {
        unsafe {
            // Mode ganti nama grup: saran alamat tidak tampil.
            hide_suggestions(true);
            clear_find_cue(edit);
            set_edit_text(edit, old);
            SetFocus(edit);
            SendMessageW(edit, 0x00B1, 0, -1);
        }
    }
}

/// Muat satu tahap editor bookmark ke kolom alamat yang
/// sama (judul dulu, lalu alamat): teks terisi dan
/// terseleksi, Enter meneruskan BookmarkEditStep, Esc
/// BookmarkEditCancel. Dipakai juga sesudah penolakan
/// supaya teks ketikan tidak hilang. Nol proses/renderer
/// baru, tanpa jaringan.
pub fn set_bookmark_edit_mode(text: &str) {
    let edit = SHARED.with(|cell| {
        let mut borrow = cell.borrow_mut();
        borrow.as_mut().map(|sh| {
            sh.bookmark_edit = true;
            sh.find_mode = false;
            sh.rename_mode = None;
            sh.bookmark_search = false;
            sh.history_search = false;
            sh.reading_search = false;
            sh.suggest_query.clear();
            sh.suggest_sel = None;
            sh.suggest_armed = false;
            sh.edit
        })
    });
    if let Some(edit) = edit {
        unsafe {
            hide_suggestions(true);
            clear_find_cue(edit);
            set_edit_text(edit, text);
            SetFocus(edit);
            SendMessageW(edit, 0x00B1, 0, -1);
        }
    }
}

/// Tutup editor bookmark: kolom alamat kembali ke URL tab
/// aktif. Panel bookmark tidak ditutup dari sini; sesudah
/// simpan panel tetap terbuka, sesudah batal juga.
pub fn clear_bookmark_edit_mode() {
    let got = SHARED.with(|cell| {
        let mut borrow = cell.borrow_mut();
        borrow.as_mut().map(|sh| {
            sh.bookmark_edit = false;
            (sh.edit, sh.snap.url.clone())
        })
    });
    if let Some((edit, url)) = got {
        unsafe {
            hide_suggestions(true);
            clear_find_cue(edit);
            set_edit_text(edit, &url);
        }
    }
}

/// Mulai menyaring bookmark di kolom alamat yang sama:
/// kueri yang sedang berlaku terisi dan terseleksi,
/// ketikan menyaring daftar langsung lewat
/// Action::AddressEdited, Enter selesai
/// (BookmarkSearchApply), Esc keluar saringan
/// (BookmarkSearchCancel). Saran alamat tidak pernah
/// tampil. Nol proses/renderer baru, tanpa jaringan.
pub fn begin_bookmark_search(query: &str) {
    let edit = SHARED.with(|cell| {
        let mut borrow = cell.borrow_mut();
        borrow.as_mut().map(|sh| {
            sh.bookmark_search = true;
            sh.history_search = false;
            sh.reading_search = false;
            sh.bookmark_edit = false;
            sh.find_mode = false;
            sh.rename_mode = None;
            sh.suggest_query.clear();
            sh.suggest_sel = None;
            sh.suggest_armed = false;
            sh.panel_scroll = 0;
            sh.edit
        })
    });
    if let Some(edit) = edit {
        unsafe {
            hide_suggestions(true);
            clear_find_cue(edit);
            set_edit_text(edit, query);
            SetFocus(edit);
            SendMessageW(edit, 0x00B1, 0, -1);
        }
    }
}

/// Selesai/keluar menyaring bookmark: kolom alamat
/// kembali ke URL tab aktif, tapi hanya bila mode cari
/// memang sedang memegang kolom itu, jadi draf alamat
/// yang diketik sesudah Enter tidak ditimpa. Panel dan
/// saringan yang masih berlaku urusan main.
pub fn end_bookmark_search() {
    let got = SHARED.with(|cell| {
        let mut borrow = cell.borrow_mut();
        borrow.as_mut().and_then(|sh| {
            if !sh.bookmark_search {
                return None;
            }
            sh.bookmark_search = false;
            Some((sh.edit, sh.snap.url.clone()))
        })
    });
    if let Some((edit, url)) = got {
        unsafe {
            hide_suggestions(true);
            clear_find_cue(edit);
            set_edit_text(edit, &url);
        }
    }
}

/// Mulai menyaring riwayat di kolom alamat yang sama:
/// kueri yang sedang berlaku terisi dan terseleksi,
/// ketikan menyaring daftar langsung lewat
/// Action::AddressEdited, Enter selesai
/// (HistorySearchApply), Esc keluar saringan
/// (HistorySearchCancel). Saran alamat tidak pernah
/// tampil. Nol proses/renderer baru, tanpa jaringan.
pub fn begin_history_search(query: &str) {
    let edit = SHARED.with(|cell| {
        let mut borrow = cell.borrow_mut();
        borrow.as_mut().map(|sh| {
            sh.history_search = true;
            sh.bookmark_search = false;
            sh.reading_search = false;
            sh.bookmark_edit = false;
            sh.find_mode = false;
            sh.rename_mode = None;
            sh.suggest_query.clear();
            sh.suggest_sel = None;
            sh.suggest_armed = false;
            sh.panel_scroll = 0;
            sh.edit
        })
    });
    if let Some(edit) = edit {
        unsafe {
            hide_suggestions(true);
            clear_find_cue(edit);
            set_edit_text(edit, query);
            SetFocus(edit);
            SendMessageW(edit, 0x00B1, 0, -1);
        }
    }
}

/// Selesai/keluar menyaring riwayat: kolom alamat
/// kembali ke URL tab aktif, tapi hanya bila mode cari
/// memang sedang memegang kolom itu, jadi draf alamat
/// yang diketik sesudah Enter tidak ditimpa. Panel dan
/// saringan yang masih berlaku urusan main.
pub fn end_history_search() {
    let got = SHARED.with(|cell| {
        let mut borrow = cell.borrow_mut();
        borrow.as_mut().and_then(|sh| {
            if !sh.history_search {
                return None;
            }
            sh.history_search = false;
            Some((sh.edit, sh.snap.url.clone()))
        })
    });
    if let Some((edit, url)) = got {
        unsafe {
            hide_suggestions(true);
            clear_find_cue(edit);
            set_edit_text(edit, &url);
        }
    }
}

/// Mulai menyaring daftar bacaan di kolom alamat yang
/// sama: kueri yang sedang berlaku terisi dan
/// terseleksi, ketikan menyaring daftar langsung lewat
/// Action::AddressEdited, Enter selesai
/// (ReadingSearchApply), Esc keluar saringan
/// (ReadingSearchCancel). Saran alamat tidak pernah
/// tampil. Nol proses/renderer baru, tanpa jaringan.
pub fn begin_reading_search(query: &str) {
    let edit = SHARED.with(|cell| {
        let mut borrow = cell.borrow_mut();
        borrow.as_mut().map(|sh| {
            sh.reading_search = true;
            sh.bookmark_search = false;
            sh.history_search = false;
            sh.bookmark_edit = false;
            sh.find_mode = false;
            sh.rename_mode = None;
            sh.suggest_query.clear();
            sh.suggest_sel = None;
            sh.suggest_armed = false;
            sh.panel_scroll = 0;
            sh.edit
        })
    });
    if let Some(edit) = edit {
        unsafe {
            hide_suggestions(true);
            clear_find_cue(edit);
            set_edit_text(edit, query);
            SetFocus(edit);
            SendMessageW(edit, 0x00B1, 0, -1);
        }
    }
}

/// Kembalikan fokus ke kolom cari daftar bacaan sesudah
/// klik baris panel yang mengubah saringan (pilihan
/// status, tandai, hapus hasil) selama kolom itu masih
/// memegang kolom alamat: teks kueri tidak diubah dan
/// tidak terseleksi, kursor di ujung, jadi ketikan
/// berikutnya melanjutkan kata kunci yang sama
/// (masukan Hathor). Di luar mode cari tidak
/// melakukan apa-apa.
pub fn focus_reading_search() {
    let edit = SHARED.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|sh| sh.reading_search.then_some(sh.edit))
    });
    if let Some(edit) = edit {
        unsafe {
            hide_suggestions(true);
            SetFocus(edit);
            let end = edit_text(edit).encode_utf16().count() as isize;
            SendMessageW(edit, 0x00B1, end as WPARAM, end as LPARAM);
        }
    }
}

/// Selesai/keluar menyaring daftar bacaan: kolom alamat
/// kembali ke URL tab aktif, tapi hanya bila mode cari
/// memang sedang memegang kolom itu, jadi draf alamat
/// yang diketik sesudah Enter tidak ditimpa. Panel dan
/// saringan yang masih berlaku urusan main.
pub fn end_reading_search() {
    let got = SHARED.with(|cell| {
        let mut borrow = cell.borrow_mut();
        borrow.as_mut().and_then(|sh| {
            if !sh.reading_search {
                return None;
            }
            sh.reading_search = false;
            Some((sh.edit, sh.snap.url.clone()))
        })
    });
    if let Some((edit, url)) = got {
        unsafe {
            hide_suggestions(true);
            clear_find_cue(edit);
            set_edit_text(edit, &url);
        }
    }
}

/// Salin teks persis ke clipboard Windows (CF_UNICODETEXT).
/// Blok memori disiapkan dan diisi sebelum clipboard dibuka,
/// jadi kegagalan alokasi tidak mengosongkan clipboard lama.
/// Sesudah SetClipboardData berhasil kepemilikan blok pindah
/// ke sistem dan tidak boleh dibebaskan di sini.
/// private=true: tambahkan format penanda Windows supaya
/// isi tidak masuk riwayat clipboard (Win+V) dan tidak
/// diunggah ke cloud clipboard. Teks tetap bisa ditempel
/// biasa; yang dicegah hanya pencatatannya.
pub fn copy_to_clipboard(hwnd_isize: isize, text: &str, private: bool) -> bool {
    unsafe {
        let wide_text = wide(text);
        let bytes = wide_text.len() * 2;
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if hmem.is_null() {
            return false;
        }
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            GlobalFree(hmem);
            return false;
        }
        std::ptr::copy_nonoverlapping(wide_text.as_ptr(), ptr, wide_text.len());
        GlobalUnlock(hmem);
        if OpenClipboard(hwnd_isize as HWND) == 0 {
            GlobalFree(hmem);
            return false;
        }
        if EmptyClipboard() == 0
            || SetClipboardData(CF_UNICODETEXT as u32, hmem as HANDLE).is_null()
        {
            GlobalFree(hmem);
            CloseClipboard();
            return false;
        }
        if private {
            // Format terdaftar penanda privat Windows:
            // ExcludeClipboardContentFromMonitorProcessing
            // (kehadiran saja cukup) dan DWORD 0 buat
            // CanIncludeInClipboardHistory +
            // CanUploadToCloudClipboard.
            for name in [
                "ExcludeClipboardContentFromMonitorProcessing",
                "CanIncludeInClipboardHistory",
                "CanUploadToCloudClipboard",
            ] {
                let fmt = RegisterClipboardFormatW(wide(name).as_ptr());
                if fmt == 0 {
                    continue;
                }
                let block = GlobalAlloc(GMEM_MOVEABLE, 4);
                if block.is_null() {
                    continue;
                }
                let ptr = GlobalLock(block) as *mut u32;
                if ptr.is_null() {
                    GlobalFree(block);
                    continue;
                }
                *ptr = 0;
                GlobalUnlock(block);
                if SetClipboardData(fmt, block as HANDLE).is_null() {
                    GlobalFree(block);
                }
            }
        }
        CloseClipboard();
        true
    }
}

/// Baca teks clipboard Windows (CF_UNICODETEXT) di proses
/// sendiri, nol proses baru. Clipboard tidak diubah sama
/// sekali saat membaca: tidak ada EmptyClipboard/
/// SetClipboardData di jalur ini. Kosong, bukan teks, tidak
/// terbaca, atau lebih dari 256 KiB (dicek GlobalSize sebelum
/// menyalin) semuanya None dan pemanggil diam. Clipboard
/// ditutup segera sesudah salin, apa pun hasilnya.
pub fn read_clipboard_text(hwnd_isize: isize) -> Option<String> {
    unsafe {
        if OpenClipboard(hwnd_isize as HWND) == 0 {
            return None;
        }
        let text = (|| {
            if IsClipboardFormatAvailable(CF_UNICODETEXT as u32) == 0 {
                return None;
            }
            let hmem = GetClipboardData(CF_UNICODETEXT as u32);
            if hmem.is_null() {
                return None;
            }
            // Batas 256 KiB teks; +2 buat terminator NUL UTF-16
            // supaya teks tepat 256 KiB tetap diterima.
            let bytes = GlobalSize(hmem);
            if bytes == 0 || bytes > 256 * 1024 + 2 {
                return None;
            }
            let ptr = GlobalLock(hmem) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let units = bytes / 2;
            let slice = std::slice::from_raw_parts(ptr, units);
            let end = slice.iter().position(|u| *u == 0).unwrap_or(units);
            let text = String::from_utf16_lossy(&slice[..end]);
            GlobalUnlock(hmem);
            Some(text)
        })();
        CloseClipboard();
        text
    }
}

/// Tampilkan umpan balik singkat di chrome native; hilang
/// sendiri sesudah 1,6 detik lewat WM_TIMER, tanpa dialog
/// dan tanpa WebView2 baru.
pub fn show_toast(hwnd_isize: isize, text: &str) {
    let hwnd = hwnd_isize as HWND;
    SHARED.with(|cell| {
        if let Some(sh) = cell.borrow_mut().as_mut() {
            sh.toast = Some(text.to_string());
        }
    });
    unsafe {
        SetTimer(hwnd, TOAST_TIMER_ID, hampa::logic::toast_duration_ms(text.chars().count()), None);
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}
